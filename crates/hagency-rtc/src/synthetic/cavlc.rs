use super::{prefix, slice, Bits};

/// Encode a raster of flat 16×16 tiles in 8-bit [Y, Cb, Cr] order.
/// Dimensions are in macroblocks. Each frame is independently decodable
/// (SPS, PPS, IDR). Increment idr_pic_id between consecutive frames.
/// The size limits are for constrained baseline level 3.1 at up to 12 fps.
pub fn encode_cavlc_i16x16_annex_b(
    width_mbs: usize,
    height_mbs: usize,
    tiles: &[[u8; 3]],
    idr_pic_id: u16,
) -> Option<Vec<u8>> {
    if !(1..=169).contains(&width_mbs)
        || !(1..=169).contains(&height_mbs)
        || width_mbs * height_mbs > 3600
        || width_mbs * height_mbs != tiles.len()
    {
        return None;
    }

    Some(encode_tiles(width_mbs, height_mbs, tiles, idr_pic_id, 31))
}

// Exercise the actual encoder at Level 5.1 without widening the public
// simulator's Level 3.1 limits. Alternating dark/light tiles force a large IDR.
#[cfg(test)]
pub(crate) fn screen_2k_idr(height: usize) -> Vec<u8> {
    assert!(matches!(height, 1440 | 1600));
    let tiles = [[16, 128, 128], [235, 128, 128]].repeat(160 * (height / 16) / 2);
    encode_tiles(160, height / 16, &tiles, 0, 51)
}

fn encode_tiles(
    width_mbs: usize,
    height_mbs: usize,
    tiles: &[[u8; 3]],
    idr_pic_id: u16,
    level: u8,
) -> Vec<u8> {
    // QPy=28 and QPc=22 make inverse DC scaling exact: LevelScale=16
    // times 2^4 / 4 (luma) or 2^3 / 2 (chroma), then divide by 64.
    let mut out = prefix(width_mbs, height_mbs, -6, level);
    let mut s = slice(idr_pic_id, 2);
    for (i, tile) in tiles.iter().enumerate() {
        // With deblocking disabled, the entire left/top edge is constant.
        // Horizontal and vertical use different mode numbers for chroma.
        let (luma, chroma, pred) = if i % width_mbs != 0 {
            (1, 1, tiles[i - 1])
        } else if i != 0 {
            (0, 2, tiles[i - width_mbs])
        } else {
            (2, 0, [128; 3])
        };
        let delta = |c: usize| i32::from(tile[c]) - i32::from(pred[c]);
        let has_chroma = tile[1..] != pred[1..];
        // I_16x16, no luma AC, chroma DC only when needed.
        s.ue(1 + luma + 4 * u32::from(has_chroma));
        s.ue(chroma);
        s.se(0); // mb_qp_delta
        dc(&mut s, delta(0), false);
        if has_chroma {
            dc(&mut s, delta(1), true);
            dc(&mut s, delta(2), true);
        }
    }
    s.finish(&mut out, 0x65);
    out
}

// CAVLC for a single possible nonzero at scan index 0. All neighboring
// luma AC blocks are empty, so nC=0 for luma DC and -1 for 4:2:0 chroma DC.
fn dc(s: &mut Bits, value: i32, chroma: bool) {
    match value.unsigned_abs() {
        0 => {
            if chroma {
                s.bit(false);
            }
            s.bit(true);
            return;
        }
        1 => {
            if !chroma {
                s.bit(false);
            }
            s.bit(true);
            s.bit(value < 0);
        }
        magnitude => {
            // coeff_token(1,0) = 000101 for luma, 000111 for chroma.
            for b in [false, false, false, true, chroma, true] {
                s.bit(b);
            }
            // First non-trailing level has suffixLength=0 and skips ±1.
            let code = 2 * (magnitude - 2) + u32::from(value < 0);
            let (prefix, bits, suffix) = match code {
                0..=13 => (code, 0, 0),
                14..=29 => (14, 4, code - 14),
                _ => (15, 12, code - 30),
            };
            for _ in 0..prefix {
                s.bit(false);
            }
            s.bit(true);
            for i in (0..bits).rev() {
                s.bit(suffix & (1 << i) != 0);
            }
        }
    }
    s.bit(true); // total_zeros=0 for both DC block sizes
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rtp_h264::{packetize, split_annex_b, Depacketizer};

    #[test]
    fn rejects_invalid_grids() {
        for (w, h) in [(0, 0), (1, 2), (usize::MAX, 2), (170, 1), (80, 46)] {
            assert!(encode_cavlc_i16x16_annex_b(w, h, &[[128; 3]], 0).is_none());
        }
    }

    #[test]
    fn constrained_baseline_idrs_survive_fragmentation() {
        let mut dep = Depacketizer::default();
        let mut seq = u16::MAX;
        for id in 0..5 {
            let tiles: Vec<_> = (0..220)
                .map(|i| {
                    let x = i as u8;
                    [x.wrapping_mul(97), x.wrapping_add(id as u8), 255 - x]
                })
                .collect();
            let au = encode_cavlc_i16x16_annex_b(20, 11, &tiles, id).unwrap();
            let units = split_annex_b(&au);
            assert_eq!(units.len(), 3);
            assert_eq!(&units[0][..4], &[0x67, 66, 0xe0, 31]);
            assert_eq!((units[1][0], units[2][0]), (0x68, 0x65));
            let packets = packetize(&au).unwrap();
            assert_eq!(packets[0][0] & 31, 24);
            assert_eq!(packets[1][0] & 31, 28);
            for (i, p) in packets.iter().enumerate() {
                let last = i + 1 == packets.len();
                assert_eq!(
                    dep.push(seq, u32::from(id) * 7500, last, p).as_ref(),
                    last.then_some(&au)
                );
                seq = seq.wrapping_add(1);
            }
            assert!(!dep.take_pli());
        }
    }
}
