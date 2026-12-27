//! RFC 6184 compatibility surface. Convert the RTC thread's monotonic
//! Instants to FluxRTC ticks relative to the first packet of each SSRC.
use fluxrtc_client::video_reassembly;
use fluxrtc_proto::Tick;
use std::time::{Duration, Instant};
pub(crate) use video_reassembly::is_refresh;
pub use video_reassembly::{packetize, packetize_into, split_annex_b, MAX_PAYLOAD, MTU};
pub use video_reassembly::{parse_idr_pps_id, parse_pps_ids, parse_sps_id};

// str0m 0.26 paces in bursts of up to 63 kB, spaced by up to 40 ms.
// Allow one pacing interval during a sustained, contiguous FU-A run only.
// Gaps, lone FU starts and ordinary packets retain FluxRTC's 15 ms deadline.
const MIN_BURST_FRAGMENTS: u8 = 8;
const PACING: Duration = Duration::from_millis(40);
const HOLD: Duration = Duration::from_millis(15);

#[derive(Default)]
pub struct Depacketizer {
    origin: Option<Instant>,
    next_fu: Option<(u16, u32)>,
    run: u8,
    paced_at: Option<Instant>,
    inner: video_reassembly::Depacketizer,
}

impl Depacketizer {
    fn tick(&mut self, now: Instant) -> Tick {
        // Once the pause expires, settle it into the origin. This keeps
        // subsequent PLI retries on wall time even if no more packets arrive.
        if self
            .paced_at
            .is_some_and(|start| now >= start + PACING + HOLD)
        {
            self.finish_pause(now);
        }
        let now = now - self.pause(now);
        Tick(
            now.saturating_duration_since(*self.origin.get_or_insert(now))
                .as_micros() as u64,
        )
    }
    fn pause(&self, now: Instant) -> Duration {
        // Keep the normal clock for short gaps within a burst.
        self.paced_at.map_or(Duration::ZERO, |start| {
            now.saturating_duration_since(start)
                .saturating_sub(HOLD / 2)
                .min(PACING)
        })
    }
    fn finish_pause(&mut self, now: Instant) {
        let pause = self.pause(now);
        self.origin = self.origin.map(|t| t + pause);
        self.paced_at = None;
    }
    pub fn take_pli(&mut self) -> bool {
        self.take_pli_at(Instant::now())
    }
    pub(crate) fn take_pli_at(&mut self, now: Instant) -> bool {
        let at = self.tick(now);
        self.inner.poll(at)
    }
    pub(crate) fn request_recovery(&mut self) {
        self.paced_at = None;
        self.next_fu = None;
        self.inner.request_recovery();
    }
    pub(crate) fn deadline(&self) -> Option<Instant> {
        let due = self
            .origin?
            .checked_add(Duration::from_micros(self.inner.deadline()?.0))?;
        if self.paced_at.is_some() {
            due.checked_add(PACING)
        } else {
            Some(due)
        }
    }
    pub(crate) fn expire(&mut self, now: Instant) {
        let at = self.tick(now);
        self.inner.expire(at);
    }
    pub fn push(&mut self, seq: u16, ts: u32, marker: bool, data: &[u8]) -> Option<Vec<u8>> {
        self.push_at(Instant::now(), seq, ts, marker, data);
        self.pop_ready().map(|(_, data)| data)
    }
    pub fn pop_ready(&mut self) -> Option<(u32, Vec<u8>)> {
        self.inner.pop_ready()
    }
    pub(crate) fn push_at(&mut self, now: Instant, seq: u16, ts: u32, marker: bool, data: &[u8]) {
        if self
            .next_fu
            .is_some_and(|(next, _)| seq.wrapping_sub(next) >= 32768)
        {
            // A duplicate must not renew the pause.
            let at = self.tick(now);
            self.inner.push_at(at, seq, ts, marker, data);
            return;
        }
        let consecutive = self.next_fu == Some((seq, ts));
        if self.paced_at.is_some() {
            if consecutive {
                self.finish_pause(now);
            } else {
                self.paced_at = None;
            }
        }
        let at = self.tick(now);
        self.inner.push_at(at, seq, ts, marker, data);
        // Count only a run starting at an FU start. In particular, a batch
        // of fragments held behind a sequence hole is not forward progress.
        let fu = !marker && data.len() >= 1000 && data[0] & 31 == 28 && data[1] & 0x40 == 0;
        self.run = if fu && data[1] & 0x80 != 0 {
            1
        } else if fu && consecutive {
            self.run.saturating_add(1)
        } else {
            0
        };
        self.next_fu = (self.run > 0).then_some((seq.wrapping_add(1), ts));
        if self.run >= MIN_BURST_FRAGMENTS
            && self.inner.deadline() == Some(at.saturating_add_us(HOLD.as_micros() as u64))
        {
            self.paced_at = Some(now);
        }
    }
}

#[cfg(test)]
const PLI_INTERVAL: Duration = Duration::from_millis(250);
#[cfg(test)]
const PREFIX: &[u8] = &[0, 0, 0, 1];

#[cfg(test)]
mod tests {
    use super::*;
    fn sample() -> Vec<u8> {
        let mut b = vec![
            0, 0, 0, 1, 0x67, 0x42, 0xe0, 0x33, 0xda, 0x79, 0, 0, 0, 1, 0x68, 0xce, 0x3c, 0x80, 0,
            0, 0, 1, 0x65, 0x88, 0x84, 0x21,
        ];
        b.extend([12; 4097]);
        b
    }
    #[test]
    fn shared_parsers_validate_refresh_and_reject_truncated_headers() {
        let frame = sample();
        let units = split_annex_b(&frame);
        assert_eq!(parse_sps_id(units[0]), Some(0));
        assert_eq!(parse_pps_ids(units[1]), Some((0, 0)));
        assert_eq!(parse_idr_pps_id(units[2]), Some(0));
        assert!(is_refresh(&frame));
        assert_eq!(packetize(&frame).unwrap().len(), 5);
        assert_eq!(parse_sps_id(&[0x67, 42]), None);
        assert_eq!(parse_pps_ids(&[0x48, 9]), None);
        assert_eq!(parse_idr_pps_id(&[0x65, 12]), None);
    }
    #[test]
    fn both_prefixes() {
        assert_eq!(
            split_annex_b(&[0, 0, 1, 7, 0, 0, 0, 1, 8]),
            vec![&[7], &[8]]
        )
    }
    #[test]
    fn roundtrip_wraps_sequence() {
        let p = packetize(&sample()).unwrap();
        assert_eq!(p[0][0], 0x78);
        assert_eq!(p[1][1], 0x85);
        assert_eq!(p[4][1], 0x45);
        let mut d = Depacketizer::default();
        for (i, payload) in p.iter().enumerate() {
            assert!(payload.len() <= MTU);
            let f = d.push(65534u16.wrapping_add(i as u16), 1, i == 4, payload);
            assert_eq!(f, (i == 4).then(sample));
        }
        assert!(!d.take_pli())
    }
    #[test]
    fn paced_2560x1600_idr_survives_bursts_and_sequence_wrap() {
        let au = crate::synthetic::screen_2k_idr(1600);
        let packets = packetize(&au).unwrap();
        let mut dep = Depacketizer::default();
        let mut now = Instant::now();
        for (i, packet) in packets.iter().enumerate() {
            if i > 0 && i % 24 == 0 {
                now += PACING;
                dep.expire(now);
                assert!(!dep.take_pli_at(now));
            }
            dep.push_at(
                now,
                65520u16.wrapping_add(i as u16),
                90000,
                i + 1 == packets.len(),
                packet,
            );
        }
        let (ts, got) = dep.pop_ready().unwrap();
        assert_eq!(ts, 90000);
        assert!(got == au);
        assert!(dep.deadline().is_none());
    }

    #[test]
    fn large_fu_pause_is_bounded_and_does_not_extend_a_sequence_gap() {
        let p = packetize(&crate::synthetic::screen_2k_idr(1440)).unwrap();
        let now = Instant::now();
        for gap in [true, false] {
            let mut dep = Depacketizer::default();
            for (i, frag) in p.iter().take(24).enumerate() {
                dep.push_at(now, i as u16, 1, false, frag);
            }
            let due = if gap {
                for (i, frag) in p.iter().enumerate().take(40).skip(25) {
                    dep.push_at(now, i as u16, 1, false, frag);
                }
                now + HOLD
            } else {
                dep.push_at(now + PACING, 23, 1, false, &p[23]);
                now + HOLD + PACING
            };
            assert_eq!(dep.deadline(), Some(due));
            assert!(dep.take_pli_at(due));
            // A skipped gap can leave the held tail itself incomplete.
            assert!(!dep.take_pli_at(due + HOLD));
            assert_eq!(dep.deadline(), Some(due + PLI_INTERVAL));
            assert!(!dep.take_pli_at(due + PLI_INTERVAL - Duration::from_millis(1)));
        }
    }

    #[test]
    fn in_order_marker_never_waits() {
        let mut d = Depacketizer::default();
        assert_eq!(d.push(10, 1, true, &[1]), Some(vec![0, 0, 0, 1, 1]));
        assert!(d.deadline().is_none());
    }

    #[test]
    fn repair_swapped_fragments_and_release_following_marker() {
        let now = Instant::now();
        let packets = packetize(&sample()).unwrap();
        let mut d = Depacketizer::default();
        for i in [0, 1, 3, 4, 3] {
            d.push_at(
                now,
                65534u16.wrapping_add(i),
                1,
                i == 4,
                &packets[i as usize],
            );
        }
        d.push_at(now, 3, 2, true, &[1]);
        assert!(d.pop_ready().is_none());
        let later = now + Duration::from_millis(14);
        d.push_at(later, 0, 1, false, &packets[2]);
        assert_eq!(d.pop_ready(), Some((1, sample())));
        assert_eq!(d.pop_ready(), Some((2, vec![0, 0, 0, 1, 1])));
        assert!(d.deadline().is_none());
        assert!(!d.take_pli_at(later));
    }

    #[test]
    fn gap_expires_without_more_rtp_and_blocks_broken_chain() {
        let p = packetize(&sample()).unwrap();
        let mut d = Depacketizer::default();
        let now = Instant::now();
        for i in [0, 1, 3, 4] {
            d.push_at(now, i, 1, i == 4, &p[i as usize]);
        }
        assert_eq!(d.deadline(), Some(now + HOLD));
        assert!(!d.take_pli_at(now));
        let expired = now + HOLD;
        d.expire(expired);
        assert!(d.take_pli_at(expired));
        d.push_at(expired, 2, 1, false, &p[2]);
        d.push_at(expired, 5, 2, true, &[1]);
        assert!(d.pop_ready().is_none());
        assert_eq!(d.deadline(), Some(expired + PLI_INTERVAL));
        assert!(!d.take_pli_at(expired + Duration::from_millis(249)));
        assert!(d.take_pli_at(expired + PLI_INTERVAL));
        for (i, payload) in p.iter().enumerate() {
            d.push_at(expired + PLI_INTERVAL, 6 + i as u16, 3, i == 4, payload);
        }
        assert_eq!(d.pop_ready(), Some((3, sample())));
    }

    #[test]
    fn silent_screen_missing_fu_tail_retries_until_refresh() {
        let mut d = Depacketizer::default();
        let start = Instant::now();
        d.push_at(start, 1, 1, false, &[0x7c, 0x85, 1]);
        let expired = start + HOLD;
        assert_eq!(d.deadline(), Some(expired));
        assert!(d.take_pli_at(expired));
        let retry = expired + PLI_INTERVAL;
        assert_eq!(d.deadline(), Some(retry));
        assert!(d.take_pli_at(retry));
        for (i, packet) in packetize(&sample()).unwrap().iter().enumerate() {
            d.push_at(retry, 2 + i as u16, 2, i == 4, packet);
        }
        assert_eq!(d.pop_ready(), Some((2, sample())));
        assert!(d.deadline().is_none());
    }

    #[test]
    fn reorder_window_is_bounded() {
        let mut d = Depacketizer::default();
        let now = Instant::now();
        d.push_at(now, 0, 0, false, &[1]);
        for seq in 2..=25 {
            d.push_at(now, seq, 0, false, &[1]);
        }
        assert!(!d.take_pli_at(now));
        d.push_at(now, 26, 0, true, &[1]);
        assert!(d.take_pli_at(now));
        assert_eq!(d.deadline(), Some(now + PLI_INTERVAL));
    }

    #[test]
    fn lost_marker_requires_refresh() {
        let mut d = Depacketizer::default();
        d.push(0, 0, false, &[1]);
        assert_eq!(d.push(1, 1, true, &[1]), None);
        assert!(d.take_pli());
    }
    #[test]
    fn malformed_payloads() {
        for p in [
            &[][..],
            &[24],
            &[24, 0, 1, 24],
            &[24, 0, 3, 1],
            &[28, 193],
            &[28, 65, 9],
            &[128],
            &[28, 129, 1],
        ] {
            let mut d = Depacketizer::default();
            assert!(d.push(0, 1, true, p).is_none());
            assert!(d.take_pli())
        }
    }
    #[test]
    fn exact_mtu_single() {
        let mut f = PREFIX.to_vec();
        f.extend([1; MTU]);
        assert_eq!(packetize(&f).unwrap(), vec![vec![1; MTU]]);
    }
    #[test]
    fn duplicate_fragment_ignored() {
        let mut d = Depacketizer::default();
        for _ in 0..2 {
            d.push(5, 1, false, &[28, 129, 2]);
        }
        assert_eq!(
            d.push(6, 1, true, &[28, 65, 3]),
            Some(vec![0, 0, 0, 1, 1, 2, 3])
        );
    }
}
