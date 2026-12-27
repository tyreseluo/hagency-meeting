//! H.264 level policy is per encoding: simulcast RIDs can have different SPSs.
use super::{Layer, Rid, TrackInfo};
use std::collections::{HashMap, VecDeque};

const RETIRED_SSRCS: usize = 16;

#[derive(Default)]
pub(super) struct Levels(HashMap<Option<Rid>, Encoding>);

#[derive(Default)]
struct Encoding {
    ssrc: u32,
    h264_level_idc: Option<u8>,
    last_seq: Option<u64>,
    retired: VecDeque<u32>,
    // Initial out-of-band configuration differs from a broken in-band stream.
    invalidated: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Observation {
    Forward,
    Reconcile,
    Drop,
    Invalidate,
}

// Validate the SPS prefix used for admission without attempting to decode
// the parameter set. Reserved level values cannot authorize a grant.
fn level_idc(header: u8, data: &[u8]) -> Result<u8, ()> {
    if header & 0x60 == 0 {
        return Err(());
    }
    match data.get(2).copied() {
        Some(level @ (9..=13 | 20..=22 | 30..=32 | 40..=42 | 50..=52 | 60..=62)) => Ok(level),
        _ => Err(()),
    }
}

// Packetization-mode 1. A STAP-A can carry more than one SPS, in any
// position. The whole aggregate must be safe to forward, not just its first NAL.
fn sps_level(payload: &[u8]) -> Result<Option<u8>, ()> {
    let (&header, mut rest) = payload.split_first().ok_or(())?;
    if header & 0x80 != 0 {
        return Err(());
    }
    match header & 31 {
        7 => level_idc(header, rest).map(Some),
        24 => {
            let mut highest = None;
            while !rest.is_empty() {
                let (size, data) = rest.split_at_checked(2).ok_or(())?;
                let len = u16::from_be_bytes([size[0], size[1]]) as usize;
                let (nal, next) = data.split_at_checked(len).ok_or(())?;
                let (&inner, data) = nal.split_first().ok_or(())?;
                if inner & 0x80 != 0 {
                    return Err(());
                }
                match inner & 31 {
                    7 => highest = highest.max(Some(level_idc(inner, data)?)),
                    1..=23 => {}
                    _ => return Err(()),
                }
                rest = next;
            }
            Ok(highest)
        }
        28 => {
            let (&fu, data) = rest.split_first().ok_or(())?;
            if fu & 0xc0 == 0xc0 || !(1..=23).contains(&(fu & 31)) {
                return Err(());
            }
            if fu & 0x9f == 0x87 {
                // FU-A start omits the NAL header. Fail closed when even
                // the three-byte SPS prefix is split across fragments.
                return level_idc(header, data).map(Some);
            }
            Ok(None)
        }
        1..=23 => Ok(None),
        _ => Err(()),
    }
}

impl Levels {
    pub(super) fn observe(
        &mut self,
        rid: Option<Rid>,
        ssrc: u32,
        seq: u64,
        payload: &[u8],
    ) -> Observation {
        let state = self.0.entry(rid).or_insert(Encoding {
            ssrc,
            ..Default::default()
        });
        let reset = state.ssrc != ssrc;
        if reset {
            if state.retired.contains(&ssrc) {
                return Observation::Drop;
            }
            if state.retired.len() == RETIRED_SSRCS {
                state.retired.pop_front();
            }
            state.retired.push_back(state.ssrc);
            state.ssrc = ssrc;
            state.last_seq = None;
        }

        // Strict contiguous admission, using str0m's extended sequence. A
        // missing packet could be an SPS. Never admit the next slice using
        // the previous level, even when a late RTX would explain the gap.
        if state.last_seq.is_some_and(|last| seq <= last) {
            return Observation::Drop;
        }
        let gap = state
            .last_seq
            .replace(seq)
            .is_some_and(|last| seq != last + 1);
        match sps_level(payload) {
            Ok(Some(level)) => {
                let changed = state.h264_level_idc.replace(level) != Some(level);
                state.invalidated = false;
                // A fresh SPS is itself a safe anchor, even after a gap.
                if changed || reset || gap {
                    Observation::Reconcile
                } else {
                    Observation::Forward
                }
            }
            Ok(None) if state.invalidated => Observation::Drop,
            Ok(None) if !reset && !gap => Observation::Forward,
            _ => {
                state.h264_level_idc = None;
                if std::mem::replace(&mut state.invalidated, true) {
                    Observation::Drop
                } else {
                    Observation::Invalidate
                }
            }
        }
    }

    fn candidates(requested: Layer) -> &'static [Layer] {
        match requested {
            Layer::High => &[Layer::High, Layer::Medium, Layer::Low],
            Layer::Medium => &[Layer::Medium, Layer::Low],
            Layer::Low => &[Layer::Low],
        }
    }

    // Wake the highest unmeasured encoding within the subscription budget.
    // If all layers are too high, keep demand on the lowest for a downshift.
    pub(super) fn probe(&self, info: &TrackInfo, requested: Layer) -> Layer {
        if !info.simulcast() {
            return requested;
        }
        Self::candidates(requested)
            .iter()
            .copied()
            .find(|&layer| {
                self.0
                    .get(&info.rid(layer))
                    .is_none_or(|e| e.h264_level_idc.is_none())
            })
            .unwrap_or(Layer::Low)
    }

    pub(super) fn select(
        &self,
        info: &TrackInfo,
        requested: Layer,
        max_level: Option<u8>,
        asymmetric: bool,
    ) -> Option<Layer> {
        // libwebrtc commonly signals the RFC 7742 §6.2 baseline tag
        // 42e01f with asymmetry even on 1080p60/1440p60 hardware. For
        // these receivers use it as a simulcast preference, not a hard
        // single-stream cutoff. Never infer this exception for symmetric SDP.
        if asymmetric && !info.simulcast() {
            let encoding = self.0.get(&info.rid(requested));
            // Preserve ordinary out-of-band single-stream startup. Once an
            // SPS is malformed or lost, require a new valid one even here.
            return encoding.is_none_or(|e| !e.invalidated).then_some(requested);
        }
        Self::candidates(requested).iter().copied().find(|&layer| {
            self.0
                .get(&info.rid(layer))
                .and_then(|e| e.h264_level_idc)
                .is_some_and(|v| v <= max_level.unwrap_or(0x1f))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sdp::publications;

    fn video(attrs: &str) -> TrackInfo {
        let sdp = format!("v=0\nm=video 9 RTP/AVP 96\na=mid:0\na=rtpmap:96 H264/90000\n{attrs}");
        publications(&sdp, &sdp, &Default::default()).remove(0)
    }

    #[test]
    fn highest_compatible_rid_respects_requested_quality() {
        let info = video("a=simulcast:send q;h;f\n");
        let mut levels = Levels::default();
        for (rid, level) in [("f", 0x33), ("h", 0x1f), ("q", 0x16)] {
            levels.observe(Some(rid.into()), 1, 1, &[0x67, 0x42, 0xe0, level]);
        }
        for asymmetric in [true, false] {
            for (cap, expected) in [
                (None, Layer::Medium),
                (Some(0x16), Layer::Low),
                (Some(0x2a), Layer::Medium),
                (Some(0x33), Layer::High),
            ] {
                assert_eq!(
                    levels.select(&info, Layer::High, cap, asymmetric),
                    Some(expected)
                );
            }
            assert_eq!(
                levels.select(&info, Layer::Low, Some(0x33), asymmetric),
                Some(Layer::Low)
            );
        }
        for asymmetric in [true, false] {
            assert_eq!(
                levels.select(&info, Layer::High, Some(0x15), asymmetric),
                None
            );
        }
    }

    #[test]
    fn strict_level_resets_on_ssrc_change_and_rejects_late_packets() {
        let info = video("");
        let mut levels = Levels::default();
        let strict = |levels: &Levels| levels.select(&info, Layer::High, None, false);
        let low = [0x67, 0x42, 0xe0, 0x1f];
        let high = [0x67, 0x42, 0xe0, 0x33];
        assert_eq!(strict(&levels), None);
        levels.observe(None, 1, 1, &high);
        assert_eq!(strict(&levels), None);
        assert_eq!(
            levels.select(&info, Layer::High, Some(0x1f), true),
            Some(Layer::High)
        );
        levels.observe(None, 1, 5, &low);
        assert_eq!(levels.observe(None, 1, 4, &[0x65, 0]), Observation::Drop);
        assert_eq!(levels.observe(None, 1, 2, &high), Observation::Drop);
        assert_eq!(strict(&levels), Some(Layer::High));
        assert_eq!(levels.observe(None, 1, 6, &low), Observation::Forward);
        assert_eq!(
            levels.observe(None, 2, 1, &[0x65, 1]),
            Observation::Invalidate
        );
        assert_eq!(strict(&levels), None);
        levels.observe(None, 2, 2, &low);
        assert_eq!(
            levels.observe(None, 2, 3, &[0x78, 0, 4, 0x67]),
            Observation::Invalidate
        );
        assert_eq!(strict(&levels), None);
    }

    #[test]
    fn gap_or_malformed_sps_requires_a_fresh_anchor() {
        let info = video("a=simulcast:send main\n");
        let rid = info.rid(Layer::High);
        let mut levels = Levels::default();
        let allowed = |levels: &Levels| levels.select(&info, Layer::High, None, true);
        let high = [0x67, 0x42, 0xe0, 0x33];
        levels.observe(rid, 1, 10, &high);
        assert_eq!(allowed(&levels), Some(Layer::High));
        assert_eq!(
            levels.observe(rid, 1, 12, &[0x65, 12]),
            Observation::Invalidate
        );
        assert_eq!(levels.observe(rid, 1, 11, &high), Observation::Drop);
        assert_eq!(levels.observe(rid, 1, 13, &[0x65, 13]), Observation::Drop);
        assert_eq!(allowed(&levels), None);
        levels.observe(rid, 1, 14, &high);
        assert_eq!(allowed(&levels), Some(Layer::High));
        assert_eq!(
            levels.observe(rid, 1, 15, &[0x67, 0x42]),
            Observation::Invalidate
        );
        assert_eq!(allowed(&levels), None);
    }

    #[test]
    fn retired_ssrc_history_is_bounded_and_scoped_to_rid() {
        let mut levels = Levels::default();
        let rid = Some("q".into());
        for ssrc in 1..=32 {
            levels.observe(rid, ssrc, 10, &[0x67, 0x42, 0xe0, 0x33]);
        }
        assert_eq!(levels.0[&rid].retired.len(), RETIRED_SSRCS);
        let low = [0x67, 0x42, 0xe0, 0x1f];
        for ssrc in 16..32 {
            assert_eq!(levels.observe(rid, ssrc, 11, &low), Observation::Drop);
        }
        assert_eq!(levels.0[&rid].ssrc, 32);
        assert_eq!(levels.0[&rid].h264_level_idc, Some(0x33));
        assert_eq!(
            levels.observe(Some("h".into()), 16, 11, &low),
            Observation::Reconcile
        );
    }

    #[test]
    fn maximum_sps_in_aggregate_and_fragmented_sps_prefix() {
        assert_eq!(
            sps_level(&[0x78, 0, 4, 0x67, 0x42, 0xe0, 0x33, 0, 4, 0x67, 0x42, 0xe0, 0x1f]),
            Ok(Some(0x33))
        );
        assert_eq!(sps_level(&[0x7c, 0x87, 0x42, 0xe0, 0x2a]), Ok(Some(0x2a)));
        assert_eq!(sps_level(&[0x7c, 0x85, 0x42, 0xe0, 0x2a]), Ok(None));
        assert!(sps_level(&[0x7c, 0x87, 0x42]).is_err());
        assert!(sps_level(&[0x67, 0x42, 0xe0]).is_err());
        assert!(sps_level(&[0x78, 0, 0]).is_err());
        assert!(sps_level(&[0x67, 0x42, 0xe0, 0xff]).is_err());
        assert!(sps_level(&[0xe7, 0x42, 0xe0, 0x1f]).is_err());
    }
}
