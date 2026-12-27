//! RFC 6184 compatibility surface. Convert the RTC thread's monotonic
//! Instants to FluxRTC ticks relative to the first packet of each SSRC.
use fluxrtc_client::video_reassembly;
use fluxrtc_proto::Tick;
use std::time::{Duration, Instant};
pub(crate) use video_reassembly::is_refresh;
pub use video_reassembly::{packetize, packetize_into, split_annex_b, MAX_PAYLOAD, MTU};
pub use video_reassembly::{parse_idr_pps_id, parse_pps_ids, parse_sps_id};

#[derive(Default)]
pub struct Depacketizer {
    origin: Option<Instant>,
    inner: video_reassembly::Depacketizer,
}

impl Depacketizer {
    fn tick(&mut self, now: Instant) -> Tick {
        Tick(
            now.saturating_duration_since(*self.origin.get_or_insert(now))
                .as_micros() as u64,
        )
    }
    pub fn take_pli(&mut self) -> bool {
        self.take_pli_at(Instant::now())
    }
    pub(crate) fn take_pli_at(&mut self, now: Instant) -> bool {
        let at = self.tick(now);
        self.inner.poll(at)
    }
    pub(crate) fn request_recovery(&mut self) {
        self.inner.request_recovery();
    }
    pub(crate) fn deadline(&self) -> Option<Instant> {
        self.origin?
            .checked_add(Duration::from_micros(self.inner.deadline()?.0))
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
        let at = self.tick(now);
        self.inner.push_at(at, seq, ts, marker, data);
    }
}

#[cfg(test)]
const HOLD: Duration = Duration::from_millis(15);
#[cfg(test)]
const PACING: Duration = Duration::from_millis(40);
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
    fn paced_2k_idr_survives_reordered_resume_and_sequence_wrap() {
        for height in [1440, 1600] {
            let au = crate::synthetic::screen_2k_idr(height);
            assert!(split_annex_b(&au)[2].len() > 64 * 1024);
            let packets = packetize(&au).unwrap();
            let mut dep = Depacketizer::default();
            let start = Instant::now();
            let resume = start + PACING;
            let repaired = resume + Duration::from_millis(1);
            let last = repaired + PACING;
            // The first burst crosses u16::MAX. The next burst begins
            // with fragment 25, then the missing fragment 24 one ms later.
            let order = (0..24).chain([25, 24]).chain(26..packets.len());
            for i in order {
                let now = match i {
                    0..=23 => start,
                    25 => resume,
                    24..=47 => repaired,
                    _ => last,
                };
                dep.push_at(
                    now,
                    65520u16.wrapping_add(i as u16),
                    90_000,
                    i + 1 == packets.len(),
                    &packets[i],
                );
                assert!(
                    !dep.take_pli_at(now),
                    "unexpected PLI at fragment {i}, height {height}"
                );
                if i == 25 {
                    assert_eq!(dep.deadline(), Some(resume + HOLD));
                }
            }
            let (ts, got) = dep.pop_ready().unwrap();
            assert_eq!(ts, 90_000);
            assert!(got == au, "reassembled IDR changed at height {height}");
            assert!(dep.deadline().is_none());
            assert!(!dep.take_pli_at(last + PLI_INTERVAL));
        }
    }

    #[test]
    fn held_fu_start_and_seven_fragments_do_not_extend_gap_deadline() {
        let mut dep = Depacketizer::default();
        let start = Instant::now();
        dep.push_at(start, 99, 1, true, &[1]);
        assert!(dep.pop_ready().is_some());
        // Sequence 100 is absent. None of 101..=108 is ordered yet.
        let mut fu = [1; MTU];
        fu[..2].copy_from_slice(&[0x7c, 0x85]);
        for seq in 101..=108 {
            dep.push_at(start, seq, 2, false, &fu);
            fu[1] = 0x05;
        }
        let due = start + HOLD;
        assert_eq!(dep.deadline(), Some(due));
        assert!(!dep.take_pli_at(due - Duration::from_micros(1)));
        assert!(dep.take_pli_at(due));
    }

    #[test]
    fn stalled_paced_au_preserves_wall_clock_pli_retry() {
        let mut dep = Depacketizer::default();
        let start = Instant::now();
        dep.request_recovery();
        assert!(dep.take_pli_at(start));
        let retry = start + PLI_INTERVAL;
        assert_eq!(dep.deadline(), Some(retry));

        let packets = packetize(&crate::synthetic::screen_2k_idr(1440)).unwrap();
        let burst = start + Duration::from_millis(100);
        for (i, packet) in packets.iter().take(24).enumerate() {
            dep.push_at(burst, i as u16, 1, false, packet);
        }
        dep.push_at(burst + PACING, 24, 1, false, &packets[24]);
        let expired = burst + PACING + PACING + HOLD;
        assert_eq!(dep.deadline(), Some(expired));
        assert!(!dep.take_pli_at(expired));
        assert_eq!(dep.deadline(), Some(retry));
        assert!(!dep.take_pli_at(retry - Duration::from_micros(1)));
        assert!(dep.take_pli_at(retry));
    }

    #[test]
    fn paced_progress_cannot_extend_an_au_beyond_120_ms() {
        let mut dep = Depacketizer::default();
        let start = Instant::now();
        let packets = packetize(&crate::synthetic::screen_2k_idr(1440)).unwrap();
        for (i, packet) in packets.iter().take(48).enumerate() {
            let now = start + PACING * (i / 16) as u32;
            dep.push_at(now, i as u16, 1, false, packet);
        }
        let cap = start + Duration::from_millis(120);
        assert_eq!(dep.deadline(), Some(cap));
        assert!(!dep.take_pli_at(cap - Duration::from_micros(1)));
        assert!(dep.take_pli_at(cap));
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
