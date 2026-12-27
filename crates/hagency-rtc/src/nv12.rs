//! Packed desktop capture to BT.601 video-range NV12, matching the
//! meeting UI's texture upload for both camera and screen-share frames.
use crate::DecodedVideoFrame;

type Rgb = [i32; 3];

#[inline]
fn block(pixels: [Rgb; 4]) -> ([u8; 2], [u8; 2], [u8; 2]) {
    let mut u = 0;
    let mut v = 0;
    let [a, b, c, d] = pixels.map(|[r, g, b]| {
        // Round chroma only after averaging the four fixed-point samples.
        u += -38 * r - 74 * g + 112 * b;
        v += 112 * r - 94 * g - 18 * b;
        (16 + ((66 * r + 129 * g + 25 * b + 128) >> 8)) as u8
    });
    (
        [a, b],
        [c, d],
        [
            (128 + ((u + 512) >> 10)) as u8,
            (128 + ((v + 512) >> 10)) as u8,
        ],
    )
}

// Specialize the common channel layouts outside the inner loop. Each pair of
// source rows produces two luma rows and a single interleaved chroma row.
fn packed(
    src: &[u8],
    stride: usize,
    w: usize,
    y: &mut [u8],
    uv: &mut [u8],
    read: impl Fn(&[u8; 4]) -> Rgb,
) {
    for ((rows, luma), chroma) in src
        .chunks_exact(2 * stride)
        .zip(y.chunks_exact_mut(2 * w))
        .zip(uv.chunks_exact_mut(w))
    {
        let (a, b) = rows.split_at(stride);
        let (top, bottom) = luma.split_at_mut(w);
        let a = a[..4 * w].as_chunks::<4>().0.as_chunks::<2>().0;
        let b = b[..4 * w].as_chunks::<4>().0.as_chunks::<2>().0;
        let top = top.as_chunks_mut::<2>().0;
        let bottom = bottom.as_chunks_mut::<2>().0;
        let chroma = chroma.as_chunks_mut::<2>().0;
        for i in 0..w / 2 {
            let [p, q] = &a[i];
            let [r, s] = &b[i];
            (top[i], bottom[i], chroma[i]) = block([read(p), read(q), read(r), read(s)]);
        }
    }
}

struct Bitmap<'a> {
    src: &'a [u8],
    stride: usize,
    rgb: [usize; 3],
    w: usize,
    h: usize,
}

impl Bitmap<'_> {
    fn scale(&self, canvas: [usize; 2], image: [usize; 2], y: &mut [u8], uv: &mut [u8]) {
        let [ow, oh] = canvas;
        let [dw, dh] = image;
        let left = ((ow - dw) / 2) & !1;
        let top = ((oh - dh) / 2) & !1;
        if canvas != image {
            y.fill(16);
            uv.fill(128);
        }
        let dx = if self.w > dw { 4 } else { 0 };
        let dy = if self.h > dh { self.stride } else { 0 };
        let row = |i: usize| ((2 * i + 1) * self.h / (2 * dh) * self.stride).saturating_sub(dy);
        let sample = |offset: usize| {
            self.rgb.map(|c| {
                let p = offset + c;
                let get = |i: usize| i32::from(self.src[i]);
                (get(p) + get(p + dx) + get(p + dy) + get(p + dx + dy) + 2) >> 2
            })
        };

        // Integer centre stepping is exactly floor((2*x+1)*w/(2*dw)).
        // Hoist the division out of the pixel loop without an offset table.
        let advance = self.w / dw;
        let remainder = self.w % dw;
        let first = self.w / (2 * dw);
        let phase = self.w % (2 * dw);
        for j in (0..dh).step_by(2) {
            let (a, b) = (row(j), row(j + 1));
            let (mut column, mut error) = (first, phase);
            let mut next_column = || {
                let offset = (column * 4).saturating_sub(dx);
                column += advance;
                error += 2 * remainder;
                if error >= 2 * dw {
                    error -= 2 * dw;
                    column += 1;
                }
                offset
            };
            let dst = (top + j) * ow + left;
            let chroma = (top + j) / 2 * ow + left;
            for x in (0..dw).step_by(2) {
                let (p, q) = (next_column(), next_column());
                let (upper, lower, cbcr) =
                    block([sample(a + p), sample(a + q), sample(b + p), sample(b + q)]);
                y[dst + x..dst + x + 2].copy_from_slice(&upper);
                y[dst + ow + x..dst + ow + x + 2].copy_from_slice(&lower);
                uv[chroma + x..chroma + x + 2].copy_from_slice(&cbcr);
            }
        }
    }
}

/// Convert top-down four-byte pixels using byte offsets for red, green and blue
/// (RGBA = [0,1,2], BGRA = [2,1,0]). Stride is in bytes, including padding.
/// Crop odd trailing edges. Larger captures fit inside the even-sized bounds
/// with chroma-aligned black bars. The planes retain capacity across calls.
#[allow(clippy::too_many_arguments)]
pub fn convert_rgba_to_nv12_into(
    bytes: &[u8],
    width: usize,
    height: usize,
    stride: usize,
    rgb: [usize; 3],
    max_w: usize,
    max_h: usize,
    y_plane: &mut Vec<u8>,
    uv_plane: &mut Vec<u8>,
) -> Option<(u32, u32)> {
    if !(2..=32768).contains(&width)
        || !(2..=32768).contains(&height)
        || stride < width * 4
        || stride.checked_mul(height)? > bytes.len()
        || rgb.iter().any(|&c| c >= 4)
        || rgb[0] == rgb[1]
        || rgb[1] == rgb[2]
        || rgb[0] == rgb[2]
    {
        return None;
    }
    let (w, h) = (width & !1, height & !1);
    let fit = w <= max_w && h <= max_h;
    let (ow, oh) = if fit {
        (w, h)
    } else {
        (max_w & !1, max_h & !1)
    };
    if !(2..=32768).contains(&ow) || !(2..=32768).contains(&oh) {
        return None;
    }
    let image = if w * oh > h * ow {
        [ow, (h * ow / w) & !1]
    } else {
        [(w * oh / h) & !1, oh]
    };
    if image.contains(&0) {
        return None;
    }
    let pixels = ow.checked_mul(oh)?;
    y_plane
        .try_reserve(pixels.saturating_sub(y_plane.len()))
        .ok()?;
    uv_plane
        .try_reserve((pixels / 2).saturating_sub(uv_plane.len()))
        .ok()?;
    y_plane.resize(pixels, 16);
    uv_plane.resize(pixels / 2, 128);
    if fit {
        match rgb {
            [0, 1, 2] => packed(bytes, stride, w, y_plane, uv_plane, |p| {
                [p[0] as i32, p[1] as i32, p[2] as i32]
            }),
            [2, 1, 0] => packed(bytes, stride, w, y_plane, uv_plane, |p| {
                [p[2] as i32, p[1] as i32, p[0] as i32]
            }),
            _ => packed(bytes, stride, w, y_plane, uv_plane, |p| {
                rgb.map(|c| i32::from(p[c]))
            }),
        }
    } else {
        Bitmap {
            src: bytes,
            stride,
            rgb,
            w,
            h,
        }
        .scale([ow, oh], image, y_plane, uv_plane);
    }
    Some((ow as u32, oh as u32))
}

/// Create an owned frame for MediaBridge. For streaming capture prefer
/// convert_rgba_to_nv12_into with recycled encoder input planes.
#[allow(clippy::too_many_arguments)]
pub fn rgba_to_nv12_frame(
    bytes: &[u8],
    width: usize,
    height: usize,
    stride: usize,
    rgb: [usize; 3],
    max_w: usize,
    max_h: usize,
    pts_us: u64,
    is_screen_share: bool,
) -> Option<DecodedVideoFrame> {
    let (mut y_plane, mut uv_plane) = (Vec::new(), Vec::new());
    let (width, height) = convert_rgba_to_nv12_into(
        bytes,
        width,
        height,
        stride,
        rgb,
        max_w,
        max_h,
        &mut y_plane,
        &mut uv_plane,
    )?;
    Some(DecodedVideoFrame {
        peer_id: String::new(),
        is_screen_share,
        width,
        height,
        y_plane,
        uv_plane,
        rotation_deg: 0,
        pts_us,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bt601_video_range_primaries_and_neutral_endpoints() {
        for (rgb, y, uv) in [
            ([0, 0, 0], 16, [128, 128]),
            ([255, 255, 255], 235, [128, 128]),
            ([255, 0, 0], 82, [90, 240]),
            ([0, 255, 0], 144, [54, 34]),
            ([0, 0, 255], 41, [240, 110]),
        ] {
            assert_eq!(block([rgb; 4]), ([y; 2], [y; 2], uv));
        }
    }

    #[test]
    fn full_hd_fast_path_reuses_both_planes_across_rgba_and_bgra() {
        let (mut y, mut uv) = (Vec::new(), Vec::new());
        let src = [255, 0, 0, 91].repeat(1920 * 1080);
        let size = convert_rgba_to_nv12_into(
            &src,
            1920,
            1080,
            7680,
            [0, 1, 2],
            1920,
            1080,
            &mut y,
            &mut uv,
        );
        assert_eq!(size, Some((1920, 1080)));
        assert_eq!((y.len(), uv.len()), (1920 * 1080, 1920 * 540));
        assert!(y.iter().all(|&v| v == 82));
        assert!(uv.as_chunks::<2>().0.iter().all(|&v| v == [90, 240]));
        let allocation = (y.as_ptr(), y.capacity(), uv.as_ptr(), uv.capacity());
        assert_eq!(
            convert_rgba_to_nv12_into(
                &src,
                1920,
                1080,
                7680,
                [2, 1, 0],
                1920,
                1080,
                &mut y,
                &mut uv
            ),
            size
        );
        assert_eq!(
            allocation,
            (y.as_ptr(), y.capacity(), uv.as_ptr(), uv.capacity())
        );
        assert!(y.iter().all(|&v| v == 41));
        assert!(uv.as_chunks::<2>().0.iter().all(|&v| v == [240, 110]));
    }

    #[test]
    fn full_2k_capture_preserves_last_luma_and_chroma_samples() {
        let bridge = crate::media::MediaBridge::default();
        for height in [1440, 1600] {
            for (width, rgb, y, uv) in [
                (2560, [0, 1, 2], 82, [90, 240]),
                (2816, [2, 1, 0], 41, [240, 110]),
            ] {
                // A padded, native RGBA source and a 110% BGRA source with a
                // contrasting bottom edge detect both cropping and truncation.
                let rows = height * width / 2560;
                let stride = width * 4 + 16;
                let mut bytes = vec![0; stride * rows];
                for row in bytes.chunks_exact_mut(stride).rev().take(4) {
                    for pixel in row[..4 * width].as_chunks_mut::<4>().0 {
                        pixel.copy_from_slice(&[255, 0, 0, 255]);
                    }
                }
                let frame =
                    rgba_to_nv12_frame(&bytes, width, rows, stride, rgb, 2560, height, 123, true)
                        .unwrap();
                assert!(bridge.capture(frame));
                let f = bridge.pop_frame().unwrap();
                assert!(f.valid_nv12() && f.is_screen_share);
                assert_eq!((f.width, f.height, f.pts_us), (2560, height as u32, 123));
                let pixels = 2560 * height;
                assert_eq!((f.y_plane.len(), f.uv_plane.len()), (pixels, pixels / 2));
                assert_eq!((f.y_plane[0], f.y_plane[pixels - 1]), (16, y));
                assert_eq!(f.uv_plane[pixels / 2 - 2..], uv);
            }
        }
    }

    #[test]
    fn odd_padded_bgra_crops_last_row_and_column() {
        let mut bytes = [255; 48];
        bytes[..8].copy_from_slice(&[0, 0, 0, 10, 0, 0, 255, 0]);
        bytes[16..24].copy_from_slice(&[0, 255, 0, 99, 255, 0, 0, 255]);
        let f = rgba_to_nv12_frame(&bytes, 3, 3, 16, [2, 1, 0], 1920, 1080, 42, false).unwrap();
        assert!(f.valid_nv12() && !f.is_screen_share);
        assert_eq!((f.width, f.height, f.pts_us), (2, 2, 42));
        assert_eq!(f.y_plane, [16, 82, 144, 41]);
        assert_eq!(f.uv_plane, [128, 128]);
    }

    #[test]
    fn retina_capture_keeps_full_height_and_chroma_aligned_side_bars() {
        let stride = 3024 * 4 + 16;
        let mut bytes = vec![0; stride * 1964];
        for row in bytes.chunks_exact_mut(stride) {
            for pixel in row[..3024 * 4].as_chunks_mut::<4>().0 {
                pixel.copy_from_slice(&[31, 255, 0, 0]);
            }
        }
        let f = rgba_to_nv12_frame(&bytes, 3024, 1964, stride, [1, 2, 3], 1920, 1080, 123, true)
            .unwrap();
        assert!(f.valid_nv12() && f.is_screen_share);
        assert_eq!((f.width, f.height, f.pts_us), (1920, 1080, 123));
        // 3024 * 1080 / 1964 yields an even image width of 1662.
        for row in f.y_plane.as_chunks::<1920>().0 {
            assert!(row[..128].iter().chain(&row[1790..]).all(|&v| v == 16));
            assert!(row[128..1790].iter().all(|&v| v == 82));
        }
        for row in f.uv_plane.as_chunks::<1920>().0 {
            assert!(row[..128].iter().chain(&row[1790..]).all(|&v| v == 128));
            assert!(row[128..1790]
                .as_chunks::<2>()
                .0
                .iter()
                .all(|&v| v == [90, 240]));
        }
    }

    #[test]
    fn downscale_averages_a_box_before_converting_and_clears_old_padding() {
        let mut bytes = [0; 8 * 4 * 4];
        for row in bytes.as_chunks_mut::<32>().0.iter_mut().step_by(2) {
            for pixel in row.as_chunks_mut::<4>().0.iter_mut().step_by(2) {
                pixel.fill(255);
            }
        }
        let mut y = vec![99; 24];
        let mut uv = vec![77; 12];
        assert_eq!(
            convert_rgba_to_nv12_into(&bytes, 8, 4, 32, [0, 1, 2], 4, 6, &mut y, &mut uv),
            Some((4, 6))
        );
        assert_eq!(&y[..8], &[16; 8]);
        assert_eq!(&y[8..16], &[71; 8]);
        assert_eq!(&y[16..], &[16; 8]);
        assert_eq!(&uv[..4], &[128; 4]);
        assert_eq!(&uv[8..], &[128; 4]);
    }

    #[test]
    fn invalid_layouts_leave_reusable_planes_unchanged() {
        let mut y = vec![1];
        let mut uv = vec![2];
        for (w, h, stride, rgb, max_w) in [
            (2, 2, 7, [0, 1, 2], 2),
            (2, 2, usize::MAX, [0, 1, 2], 2),
            (usize::MAX, 2, 8, [0, 1, 2], 2),
            (2, 3, 8, [0, 1, 2], 2),
            (2, 2, 8, [0, 1, 4], 2),
            (2, 2, 8, [0, 1, 2], 1),
        ] {
            assert!(convert_rgba_to_nv12_into(
                &[0; 16], w, h, stride, rgb, max_w, 2, &mut y, &mut uv
            )
            .is_none());
        }
        assert_eq!(y, [1]);
        assert_eq!(uv, [2]);
    }
}
