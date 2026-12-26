//! RFC 6184 non-interleaved mode. One packetizer call per access unit,
//! one reassembler per SSRC. RTP omits Annex-B prefixes, so output uses
//! canonical four-byte start codes regardless of the source prefix length.
pub const MTU: usize = 1200;
const PREFIX: &[u8] = &[0, 0, 0, 1];
const MAX_FRAME: usize = 16 * 1024 * 1024;

pub fn split_annex_b(data: &[u8]) -> Vec<&[u8]> {
    let mut out = Vec::new();
    let mut start = None;
    let mut zeros = 0;
    for (i, &b) in data.iter().enumerate() {
        if b == 0 {
            zeros += 1;
            continue;
        }
        if b == 1 && zeros >= 2 {
            if let Some(s) = start {
                if i - zeros > s {
                    out.push(&data[s..i - zeros]);
                }
            }
            start = Some(i + 1);
        }
        zeros = 0;
    }
    if let Some(s) = start {
        if s < data.len() {
            out.push(&data[s..]);
        }
    }
    out
}

fn valid(h: u8) -> bool {
    h & 0x80 == 0 && (1..=23).contains(&(h & 31))
}

/// Returns ordered RTP payloads. Set marker only on the last payload.
pub fn packetize(frame: &[u8]) -> Result<Vec<Vec<u8>>, &'static str> {
    if frame.len() > MAX_FRAME {
        return Err("H264 frame too large");
    }
    let units = split_annex_b(frame);
    if units.is_empty() || units.iter().any(|u| !valid(u[0])) {
        return Err("invalid Annex-B");
    }
    let mut units = units.into_iter().peekable();
    let mut packets = Vec::new();
    while let Some(nal) = units.next() {
        let ty = nal[0] & 31;
        if ty == 7 {
            if let Some(&pps) = units.peek() {
                if pps[0] & 31 == 8 && 5 + nal.len() + pps.len() <= MTU {
                    let mut stap = vec![24 | (nal[0] & 0x60).max(pps[0] & 0x60)];
                    for n in [nal, pps] {
                        stap.extend((n.len() as u16).to_be_bytes());
                        stap.extend(n);
                    }
                    packets.push(stap);
                    units.next();
                    continue;
                }
            }
        }
        if nal.len() <= MTU {
            packets.push(nal.to_vec());
            continue;
        }
        let chunks = nal[1..].chunks(MTU - 2);
        let last = chunks.len() - 1;
        for (i, part) in chunks.enumerate() {
            let mut fu = Vec::with_capacity(part.len() + 2);
            fu.push(28 | (nal[0] & 0x60));
            fu.push(
                ty | if i == 0 {
                    128
                } else if i == last {
                    64
                } else {
                    0
                },
            );
            fu.extend(part);
            packets.push(fu);
        }
    }
    Ok(packets)
}

#[derive(Default)]
pub struct Depacketizer {
    next: Option<u16>,
    timestamp: Option<u32>,
    fu: Option<u8>,
    frame: Vec<u8>,
    damaged: bool,
    pli: bool,
}
impl Depacketizer {
    pub fn take_pli(&mut self) -> bool {
        std::mem::take(&mut self.pli)
    }
    fn reset(&mut self) {
        self.frame.clear();
        self.fu = None;
        self.damaged = false;
        self.timestamp = None;
    }

    pub fn push(&mut self, seq: u16, ts: u32, marker: bool, data: &[u8]) -> Option<Vec<u8>> {
        let gap = seq.wrapping_sub(self.next.unwrap_or(seq));
        if gap >= 32768 {
            return None;
        } // retransmission or duplicate
        self.next = Some(seq.wrapping_add(1));
        if self.timestamp.is_some_and(|old| old != ts) {
            self.pli = true;
            self.reset();
        }
        self.timestamp = Some(ts);
        if !self.damaged && (gap != 0 || !self.append(data) || (marker && self.fu.is_some())) {
            self.damaged = true;
            self.pli = true;
        }
        if !marker {
            return None;
        }
        let out = (!self.damaged).then(|| std::mem::take(&mut self.frame));
        self.reset();
        out
    }

    fn append(&mut self, data: &[u8]) -> bool {
        let Some((&h, mut body)) = data.split_first() else {
            return false;
        };
        if h & 128 != 0 || self.frame.len() + data.len() + 4 > MAX_FRAME {
            return false;
        }
        if h & 31 == 28 {
            let Some((&f, frag)) = body.split_first() else {
                return false;
            };
            let header = (h & 0x60) | (f & 31);
            if !valid(header) || f & 192 == 192 {
                return false;
            }
            if f & 128 != 0 {
                if self.fu.is_some() {
                    return false;
                }
                self.frame.extend(PREFIX);
                self.frame.push(header);
                self.fu = Some(header);
            } else if self.fu != Some(header) {
                return false;
            }
            self.frame.extend(frag);
            if f & 64 != 0 {
                self.fu = None
            }
            return true;
        }
        if self.fu.is_some() {
            return false;
        }
        if valid(h) {
            self.frame.extend(PREFIX);
            self.frame.extend(data);
            return true;
        }
        if h & 31 != 24 || body.is_empty() {
            return false;
        }
        while !body.is_empty() {
            if body.len() < 3 {
                return false;
            }
            let n = u16::from_be_bytes([body[0], body[1]]) as usize;
            body = &body[2..];
            if n == 0 || n > body.len() || !valid(body[0]) || self.frame.len() + 4 + n > MAX_FRAME {
                return false;
            }
            self.frame.extend(PREFIX);
            self.frame.extend(&body[..n]);
            body = &body[n..];
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample() -> Vec<u8> {
        let mut b = vec![0, 0, 0, 1, 0x67, 42, 0, 0, 0, 1, 0x48, 9, 0, 0, 0, 1, 0x65];
        b.extend([12; 4100]);
        b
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
    fn gap_discards_unit_and_requests_pli() {
        let p = packetize(&sample()).unwrap();
        let mut d = Depacketizer::default();
        for i in [0, 1, 3, 4] {
            assert!(d.push(i, 1, i == 4, &p[i as usize]).is_none())
        }
        assert!(d.take_pli());
        assert!(!d.take_pli());
        assert_eq!(d.push(5, 2, true, &[5]), Some(vec![0, 0, 0, 1, 5]));
    }
    #[test]
    fn lost_marker_discards_old_unit() {
        let mut d = Depacketizer::default();
        d.push(0, 0, false, &[1]);
        assert_eq!(d.push(1, 1, true, &[5]), Some(vec![0, 0, 0, 1, 5]));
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
