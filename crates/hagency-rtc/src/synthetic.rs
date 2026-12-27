//! Headless NV12 loopback and constrained baseline H.264 synthetic video.
//! PatternCodec only decodes its own lossless 64x48 I_PCM test stream.
mod cavlc;
use crate::{
    media::{HardwareVideoCodec, VideoAccessUnit},
    rtp_h264::split_annex_b,
    DecodedVideoFrame,
};
pub use cavlc::encode_cavlc_i16x16_annex_b;
#[cfg(test)]
pub(crate) use cavlc::screen_2k_idr;

const W: usize = 64;
const H: usize = 48;
pub fn pattern(pts_us: u64) -> DecodedVideoFrame {
    let shift = (pts_us / 33000) as usize % W;
    DecodedVideoFrame {
        peer_id: "local".into(),
        is_screen_share: false,
        width: W as u32,
        height: H as u32,
        y_plane: (0..W * H)
            .map(|i| 16 + (((i + shift) % W) * 3 + i / W / 2) as u8)
            .collect(),
        uv_plane: (0..W * H / 2)
            .map(|i| if i % 2 == 0 { 96 } else { 160 })
            .collect(),
        rotation_deg: 0,
        pts_us,
    }
}

#[derive(Default)]
struct Bits {
    v: Vec<u8>,
    used: u8,
}
impl Bits {
    fn bit(&mut self, b: bool) {
        if self.used == 0 {
            self.v.push(0)
        }
        if b {
            *self.v.last_mut().unwrap() |= 128 >> self.used;
        }
        self.used = (self.used + 1) % 8;
    }
    fn ue(&mut self, v: u32) {
        let n = 31 - (v + 1).leading_zeros();
        for _ in 0..n {
            self.bit(false)
        }
        for i in (0..=n).rev() {
            self.bit((v + 1) & (1 << i) != 0)
        }
    }
    fn se(&mut self, value: i32) {
        self.ue(value.unsigned_abs() * 2 - u32::from(value > 0))
    }
    fn finish(mut self, out: &mut Vec<u8>, ty: u8) {
        self.bit(true);
        out.extend([0, 0, 0, 1, ty]);
        let mut zeros = 0;
        for b in self.v {
            if zeros == 2 && b <= 3 {
                out.push(3);
                zeros = 0;
            }
            out.push(b);
            if b == 0 {
                zeros += 1
            } else {
                zeros = 0
            }
        }
    }
}
fn prefix(width_mbs: usize, height_mbs: usize, chroma_offset: i32, level: u8) -> Vec<u8> {
    let mut out = Vec::new();
    let mut s = Bits::default();
    s.v.extend([66, 0xe0, level]);
    for v in [0, 0, 2, 1] {
        s.ue(v)
    }
    s.bit(false);
    s.ue((width_mbs - 1) as u32);
    s.ue((height_mbs - 1) as u32);
    for b in [true, true, false, false] {
        s.bit(b)
    }
    s.finish(&mut out, 0x67);
    let mut p = Bits::default();
    p.ue(0);
    p.ue(0);
    p.bit(false);
    p.bit(false);
    for _ in 0..3 {
        p.ue(0)
    }
    for _ in 0..3 {
        p.bit(false)
    }
    p.se(0);
    p.se(0);
    p.se(chroma_offset);
    for b in [true, false, false] {
        p.bit(b)
    }
    p.finish(&mut out, 0x68);
    out
}
fn slice(idr_pic_id: u16, qp_delta: i32) -> Bits {
    let mut s = Bits::default();
    s.ue(0);
    s.ue(2);
    s.ue(0);
    for _ in 0..4 {
        s.bit(false)
    }
    s.ue(idr_pic_id.into());
    s.bit(false);
    s.bit(false);
    s.se(qp_delta);
    s.ue(1);
    s
}
fn block_offsets(x: usize, y: usize) -> impl Iterator<Item = usize> {
    let luma = (0..256).map(move |i| (y * 16 + i / 16) * W + x * 16 + i % 16);
    let chroma =
        (0..128).map(move |i| W * H + (y * 8 + i % 64 / 8) * W + x * 16 + i % 8 * 2 + i / 64);
    luma.chain(chroma)
}
pub struct PatternCodec;
impl HardwareVideoCodec for PatternCodec {
    fn encode(&self, f: &DecodedVideoFrame, _: bool) -> Option<Vec<u8>> {
        if !f.valid_nv12() || f.width as usize != W || f.height as usize != H {
            return None;
        }
        let mut out = prefix(W / 16, H / 16, 0, 31);
        let mut s = slice(0, 0);
        for y in 0..H / 16 {
            for x in 0..W / 16 {
                s.ue(25);
                s.used = 0;
                for i in block_offsets(x, y) {
                    s.v.push(if i < W * H {
                        f.y_plane[i]
                    } else {
                        f.uv_plane[i - W * H]
                    });
                }
            }
        }
        s.finish(&mut out, 0x65);
        Some(out)
    }
    fn decode(&self, u: &VideoAccessUnit) -> Option<DecodedVideoFrame> {
        if !u.annex_b.starts_with(&prefix(W / 16, H / 16, 0, 31)) || u.annex_b.len() > 10000 {
            return None;
        }
        let units = split_annex_b(&u.annex_b);
        let nal = *units.get(2)?;
        if nal.first() != Some(&0x65) {
            return None;
        }
        let mut bytes = Vec::new();
        let mut zeros = 0;
        for &b in &nal[1..] {
            if zeros == 2 && b == 3 {
                zeros = 0;
                continue;
            }
            if b == 0 {
                zeros += 1
            } else {
                zeros = 0
            }
            bytes.push(b);
        }
        let mut body = &bytes[..];
        let mut header = slice(0, 0);
        let mut pixels = vec![0; W * H * 3 / 2];
        for y in 0..H / 16 {
            for x in 0..W / 16 {
                header.ue(25);
                body = body.strip_prefix(header.v.as_slice())?;
                header = Bits::default();
                for (i, &b) in block_offsets(x, y).zip(body.get(..384)?) {
                    pixels[i] = b;
                }
                body = &body[384..];
            }
        }
        if body != [128] {
            return None;
        }
        Some(DecodedVideoFrame {
            peer_id: u.peer_id.clone(),
            is_screen_share: u.is_screen_share,
            width: W as u32,
            height: H as u32,
            uv_plane: pixels.split_off(W * H),
            y_plane: pixels,
            rotation_deg: 0,
            pts_us: u.pts_us,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn nv12_pcm_roundtrip() {
        let mut frame = pattern(40000);
        frame.y_plane[..30].fill(0);
        let data = PatternCodec.encode(&frame, false).unwrap();
        let out = PatternCodec
            .decode(&VideoAccessUnit {
                peer_id: "test".into(),
                is_screen_share: true,
                pts_us: 40000,
                annex_b: data,
            })
            .unwrap();
        assert_eq!(out.y_plane, frame.y_plane);
        assert_eq!(out.uv_plane, frame.uv_plane)
    }
}
