//! One stats cycle starts with PeerStats and ends at the next poll timeout.
//! RTP payload rates exclude signaling, IP headers and encryption overhead.
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};
use str0m::{
    media::{Mid, Rid},
    net::Protocol,
    stats::{MediaEgressStats, MediaIngressStats, PeerStats},
};

/// Latest connection-to-SFU measurements. Zero bars means still measuring or
/// disconnected. Loss is expressed in percent, and defaults to zero if absent.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NetworkQualitySnapshot {
    pub bars: u8,
    pub rtt_ms: Option<u32>,
    pub jitter_ms: Option<u32>,
    pub loss_up_pct: f32,
    pub loss_down_pct: f32,
    pub bitrate_up_kbps: u32,
    pub bitrate_down_kbps: u32,
    pub transport: String,
}

/// Publish both metrics together, without changing the public snapshot layout.
#[derive(Default)]
pub(super) struct QualityReport {
    pub network: NetworkQualitySnapshot,
    pub estimated_uplink_bps: Option<u64>,
}

#[derive(Default)]
struct Direction {
    packets: HashMap<(Mid, Option<Rid>), u64>,
    total: u64,
    lost: f64,
}

impl Direction {
    fn observe(&mut self, mid: Mid, rid: Option<Rid>, packets: u64, loss: Option<f32>) -> bool {
        let last = self.packets.insert((mid, rid), packets).unwrap_or(0);
        let delta = packets.saturating_sub(last);
        if let Some(fraction) = loss.filter(|v| v.is_finite()) {
            self.total += delta;
            self.lost += f64::from(fraction.clamp(0., 1.)) * delta as f64;
        }
        delta != 0
    }
    fn finish(&mut self, twcc: Option<f32>) -> Option<f32> {
        let fraction = twcc
            .filter(|v| v.is_finite())
            .or_else(|| (self.total > 0).then(|| (self.lost / self.total as f64) as f32));
        self.total = 0;
        self.lost = 0.;
        fraction.map(|v| v.clamp(0., 1.) * 100.)
    }
}

#[derive(Default)]
pub(super) struct Quality {
    peer: Option<PeerStats>,
    previous: Option<(Instant, u64, u64)>,
    up: Direction,
    down: Direction,
    rtcp: Option<Duration>,
    jitter: Option<u32>,
    remote_jitter: Option<u32>,
    last_rr: HashMap<(Mid, Option<Rid>), u64>,
    smoothed: [Option<f32>; 3],
}

fn rate(bytes: u64, previous: u64, elapsed: Duration) -> u32 {
    if elapsed.is_zero() {
        return 0;
    }
    (bytes.saturating_sub(previous) as f64 * 0.008 / elapsed.as_secs_f64()).round() as u32
}

fn jitter_ms(ticks: u32, clock: u32) -> u32 {
    (ticks as f64 * 1000. / clock as f64).round() as u32
}

fn grade([rtt, jitter, loss]: [Option<f32>; 3]) -> u8 {
    if rtt.is_none() && jitter.is_none() && loss.is_none() {
        return 0;
    }
    for (bars, r, j, l) in [(4, 80., 15., 1.), (3, 150., 30., 3.), (2, 300., 60., 8.)] {
        if rtt.unwrap_or_default() <= r
            && jitter.unwrap_or_default() <= j
            && loss.unwrap_or_default() <= l
        {
            return bars;
        }
    }
    1
}

impl Quality {
    pub fn begin(&mut self, peer: PeerStats) {
        self.peer = Some(peer);
    }
    pub fn ingress(&mut self, s: MediaIngressStats, clock: Option<u32>) {
        if self.down.observe(s.mid, s.rid, s.packets, s.loss) {
            self.rtcp = self.rtcp.max(s.rtt);
            // Until a receiver report exists the zero jitter field is only
            // a placeholder. Use the worst active track, not an idle SSRC.
            if let (Some(_), Some(rate)) = (s.loss, clock) {
                self.jitter = self.jitter.max(Some(jitter_ms(s.jitter, rate)));
            }
        }
    }
    pub fn egress(&mut self, s: MediaEgressStats, clock: Option<u32>) {
        self.up.observe(s.mid, s.rid, s.packets, s.loss);
        if let Some(rr) = s.remote {
            // str0m retains the most recent RR even across idle snapshots.
            let seq = *rr.maximum_sequence_number;
            if self.last_rr.insert((s.mid, s.rid), seq) != Some(seq) {
                self.rtcp = self.rtcp.max(s.rtt);
                if let Some(rate) = clock {
                    self.remote_jitter = self.remote_jitter.max(Some(jitter_ms(rr.jitter, rate)));
                }
            }
        }
    }
    pub fn finish(&mut self) -> Option<QualityReport> {
        let s = self.peer.take()?;
        let mut out = NetworkQualitySnapshot::default();
        if let Some((then, tx, rx)) = self.previous.replace((s.timestamp, s.bytes_tx, s.bytes_rx)) {
            let dt = s.timestamp.saturating_duration_since(then);
            out.bitrate_up_kbps = rate(s.bytes_tx, tx, dt);
            out.bitrate_down_kbps = rate(s.bytes_rx, rx, dt);
        }
        let stun = s.selected_candidate_pair.and_then(|pair| {
            out.transport = match pair.protocol {
                Protocol::Udp => "UDP",
                _ => "TCP",
            }
            .into();
            pair.current_round_trip_time
                .filter(|_| pair.responses_received > 0)
        });
        out.rtt_ms = stun
            .or(self.rtcp.take())
            .or(s.rtt.filter(|_| s.egress_loss_fraction.is_some()))
            .map(|d| (d.as_secs_f64() * 1000.).round() as u32);
        out.jitter_ms = self.jitter.take().or(self.remote_jitter.take());
        let up = self.up.finish(s.egress_loss_fraction);
        let down = self.down.finish(s.ingress_loss_fraction);
        out.loss_up_pct = up.unwrap_or_default();
        out.loss_down_pct = down.unwrap_or_default();
        // Smooth the rating, leaving raw numbers visible for diagnostics.
        let metrics = [
            out.rtt_ms.map(|v| v as f32),
            out.jitter_ms.map(|v| v as f32),
            up.into_iter().chain(down).reduce(f32::max),
        ];
        for (previous, sample) in self.smoothed.iter_mut().zip(metrics) {
            *previous =
                sample.map(|value| previous.map_or(value, |last| 0.65 * last + 0.35 * value));
        }
        out.bars = grade(self.smoothed);
        Some(QualityReport {
            network: out,
            estimated_uplink_bps: s.bwe_tx.map(|rate| rate.as_u64()),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use str0m::stats::{CandidatePairStats, CandidateStats};
    fn peer(now: Instant) -> PeerStats {
        let addr = "127.0.0.1:5000".parse().unwrap();
        PeerStats {
            peer_bytes_rx: 0,
            peer_bytes_tx: 0,
            bytes_rx: 2000,
            bytes_tx: 1000,
            timestamp: now,
            bwe_tx: None,
            egress_loss_fraction: None,
            ingress_loss_fraction: None,
            rtt: None,
            selected_candidate_pair: Some(CandidatePairStats {
                protocol: Protocol::Udp,
                local: CandidateStats { addr },
                remote: CandidateStats { addr },
                current_round_trip_time: Some(Duration::from_millis(32)),
                total_round_trip_time: Duration::ZERO,
                responses_received: 1,
            }),
        }
    }
    #[test]
    fn estimated_uplink_is_distinct_from_actual_payload_rate() {
        let mut q = Quality::default();
        let now = Instant::now();
        let mut stats = peer(now);
        stats.bwe_tx = Some(str0m::bwe::Bitrate::kbps(6500));
        q.begin(stats);
        let report = q.finish().unwrap();
        assert_eq!(report.estimated_uplink_bps, Some(6_500_000));
        assert_eq!(report.network.bitrate_up_kbps, 0);
        q.begin(peer(now + Duration::from_secs(1)));
        assert_eq!(q.finish().unwrap().estimated_uplink_bps, None);
    }

    #[test]
    fn network_quality_rates_stun_and_smoothing() {
        let mut q = Quality::default();
        let now = Instant::now();
        q.begin(peer(now));
        let first = q.finish().unwrap().network;
        assert_eq!(
            (first.rtt_ms, first.bars, first.bitrate_up_kbps),
            (Some(32), 4, 0)
        );
        assert_eq!(first.transport, "UDP");
        let mut next = peer(now + Duration::from_secs(2));
        next.bytes_tx += 250000;
        next.bytes_rx += 500000;
        next.egress_loss_fraction = Some(0.02);
        next.ingress_loss_fraction = Some(0.01);
        next.selected_candidate_pair
            .as_mut()
            .unwrap()
            .current_round_trip_time = Some(Duration::from_millis(310));
        q.begin(next);
        let sample = q.finish().unwrap().network;
        assert_eq!(
            (sample.bitrate_up_kbps, sample.bitrate_down_kbps),
            (1000, 2000)
        );
        assert_eq!((sample.loss_up_pct, sample.loss_down_pct), (2., 1.));
        assert_eq!(sample.bars, 3);
        assert!(q.finish().is_none());
    }
    #[test]
    fn network_quality_rtcp_fallback_and_jitter() {
        let now = Instant::now();
        let mut q = Quality::default();
        let mut s = peer(now);
        let pair = s.selected_candidate_pair.as_mut().unwrap();
        pair.responses_received = 0;
        pair.protocol = Protocol::Tcp;
        q.begin(s);
        q.ingress(
            MediaIngressStats {
                mid: Mid::new(),
                rid: None,
                bytes: 200,
                packets: 20,
                firs: 0,
                plis: 0,
                nacks: 0,
                jitter: 80,
                rtt: Some(Duration::from_millis(130)),
                loss: Some(0.05),
                timestamp: now,
                remote: None,
            },
            Some(8000),
        );
        let out = q.finish().unwrap().network;
        assert_eq!(out.transport, "TCP");
        assert_eq!(
            (out.rtt_ms, out.jitter_ms, out.loss_down_pct, out.bars),
            (Some(130), Some(10), 5., 2)
        );
        for clock in [8000, 16000, 48000, 90000] {
            assert_eq!(jitter_ms(clock / 100, clock), 10);
        }
    }
    #[test]
    fn network_quality_ignores_repeated_remote_reports() {
        let mut q = Quality::default();
        let mid = Mid::new();
        let start = Instant::now();
        for i in 0..2 {
            let now = start + Duration::from_secs(i);
            let mut stats = peer(now);
            stats
                .selected_candidate_pair
                .as_mut()
                .unwrap()
                .responses_received = 0;
            q.begin(stats);
            q.egress(
                MediaEgressStats {
                    mid,
                    rid: None,
                    bytes: 500,
                    packets: 10,
                    firs: 0,
                    plis: 0,
                    nacks: 0,
                    rtt: Some(Duration::from_millis(100)),
                    loss: (i == 0).then_some(0.05),
                    timestamp: now,
                    remote: Some(str0m::stats::RemoteIngressStats {
                        jitter: 900,
                        maximum_sequence_number: 10.into(),
                        packets_lost: 1,
                    }),
                },
                Some(90000),
            );
            let out = q.finish().unwrap().network;
            if i == 0 {
                assert_eq!(
                    (out.jitter_ms, out.rtt_ms, out.loss_up_pct),
                    (Some(10), Some(100), 5.)
                );
            } else {
                assert_eq!((out.jitter_ms, out.rtt_ms, out.bars), (None, None, 0));
            }
        }
    }
    #[test]
    fn network_quality_worst_metric_and_reset() {
        assert_eq!(grade([None; 3]), 0);
        for (r, j, l, b) in [
            (80., 15., 1., 4),
            (81., 0., 0., 3),
            (10., 31., 0., 2),
            (30., 0., 8.1, 1),
        ] {
            assert_eq!(grade([Some(r), Some(j), Some(l)]), b);
        }
        assert_eq!(rate(0, 100, Duration::from_secs(1)), 0);
    }
}
