//! H.264 level policy is per encoding: simulcast RIDs can have different SPSs.
use super::{Layer, Rid, TrackInfo};
use std::collections::HashMap;

#[derive(Default)]
pub(super) struct Levels(HashMap<Option<Rid>, Encoding>);

#[derive(Default)]
struct Encoding {
    ssrc: u32,
    h264_level_idc: Option<u8>,
    // Old RTX or reordered packets must not cross a level transition.
    since: Option<u64>,
    last_sps: Option<u64>,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Observation {
    Forward,
    Reconcile,
    Drop,
    Invalidate,
}

// Packetization-mode 1. A STAP-A can carry more than one SPS, in any
// position. The whole aggregate must be safe to forward, not just its first NAL.
fn sps_level(payload: &[u8]) -> Result<Option<u8>, ()> {
    let (&header, mut rest) = payload.split_first().ok_or(())?;
    match header & 31 {
        7 => payload.get(3).copied().map(Some).ok_or(()),
        24 => {
            let mut highest = None;
            while !rest.is_empty() {
                let (size, data) = rest.split_at_checked(2).ok_or(())?;
                let len = u16::from_be_bytes([size[0], size[1]]) as usize;
                let (nal, next) = data.split_at_checked(len).ok_or(())?;
                match nal.first().ok_or(())? & 31 {
                    7 => highest = highest.max(Some(*nal.get(3).ok_or(())?)),
                    1..=23 => {}
                    _ => return Err(()),
                }
                rest = next;
            }
            Ok(highest)
        }
        28 => {
            let (&fu, data) = rest.split_first().ok_or(())?;
            if fu & 0x9f == 0x87 {
                // FU-A start omits the NAL header. Fail closed when even
                // the three-byte SPS prefix is split across fragments.
                return data.get(2).copied().map(Some).ok_or(());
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
            *state = Encoding {
                ssrc,
                ..Default::default()
            };
        }
        if state.since.is_some_and(|start| seq < start) {
            return Observation::Drop;
        }
        let level = sps_level(payload);
        if level != Ok(None) {
            if state.last_sps.is_some_and(|last| seq <= last) {
                return Observation::Drop;
            }
            state.last_sps = Some(seq);
            let Ok(Some(level)) = level else {
                state.since = Some(seq);
                return if state.h264_level_idc.take().is_some() || reset {
                    Observation::Invalidate
                } else {
                    Observation::Drop
                };
            };
            if state.h264_level_idc != Some(level) {
                state.h264_level_idc = Some(level);
                state.since = Some(seq);
                return Observation::Reconcile;
            }
        }
        if reset {
            Observation::Reconcile
        } else {
            Observation::Forward
        }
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
        let layers: &[Layer] = match requested {
            Layer::High => &[Layer::High, Layer::Medium, Layer::Low],
            Layer::Medium => &[Layer::Medium, Layer::Low],
            Layer::Low => &[Layer::Low],
        };
        for &layer in layers {
            let level = self.0.get(&info.rid(layer)).and_then(|e| e.h264_level_idc);
            if level.is_some_and(|v| v <= max_level.unwrap_or(0x1f)) {
                return Some(layer);
            }
        }
        asymmetric.then_some(requested)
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
        assert_eq!(levels.select(&info, Layer::High, Some(0x15), false), None);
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
            Observation::Reconcile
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
    }
}
