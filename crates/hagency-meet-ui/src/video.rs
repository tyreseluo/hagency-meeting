use hagency_meet_proto::{ParticipantRole, ParticipantSummary};
use hagency_rtc::DecodedVideoFrame;
use makepad_widgets::*;

script_mod! {
    use mod.prelude.widgets.*
    mod.widgets.MeetTile = View {
        width: Fill height: Fill flow: Overlay show_bg: true
        draw_bg +: {
            frame_tex: texture_2d(float)
            aspect: instance(0.0)
            level: instance(0.0)
            zoom: instance(1.0)
            pan: instance(vec2(0.0,0.0))
            pixel: fn() {
                let s = self.rect_size
                let sdf = Sdf2d.viewport(self.pos * s)
                let background = #x22374A.mix(#x122133,self.pos.y)
                let mut ink = background
                if self.aspect > 0.0 {
                    let ratio = s.x / max(s.y,1.) / self.aspect
                    let fit = vec2(max(1.,ratio),max(1.,1./ratio))
                    let uv = (self.pos - 0.5 - self.pan) * fit / self.zoom + 0.5
                    if uv.x >= 0.0 && uv.x <= 1.0 && uv.y >= 0.0 && uv.y <= 1.0 {
                        ink = self.frame_tex.sample(uv)
                    }
                }
                sdf.box(1.5,1.5,s.x-3.,s.y-3.,12.)
                sdf.fill_keep(ink)
                sdf.stroke(#x364c60.mix(#x34d399, min(1., self.level * 4.0)),1.0 + 2.0 * self.level)
                return sdf.result
            }
        }
        avatar := View {
            width: Fill height: Fill align: Center
            RoundedView {
                width: 48 height: 48 align: Center
                draw_bg +: {color: #x0F766E border_radius: 24}
                initial := Label {text: "我" draw_text +: {color: #fff text_style: theme.font_bold{font_size: 17}}}
            }
        }
        caption := View{
            width: Fill height: Fill align: Align{y: 1.0} padding: 6
            RoundedView {
                width: Fit height: Fit padding: Inset{left: 6 right: 6 top: 4 bottom: 4}
                draw_bg +: {color: #x07111fc9 border_radius: 6}
                name := Label{max_lines: 1 text_overflow: TextOverflow.Ellipsis text: "我" draw_text +: {color: #fff text_style +: {font_size: 9}}}
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameError {
    Dimensions,
    Rotation,
    PlaneSize,
}

/// Reuse a Makepad texture and its CPU storage across resolution and orientation changes.
/// Makepad stores packed RGBA colors as 0xAARRGGBB in VecBGRAu8_32.
#[derive(Default)]
pub struct VideoTexture {
    texture: Option<Texture>,
    size: (usize, usize),
}

fn dimensions(w: usize, h: usize) -> Result<usize, FrameError> {
    w.checked_mul(h)
        .filter(|n| (1..=33_554_432).contains(n))
        .ok_or(FrameError::Dimensions)
}

impl VideoTexture {
    pub fn texture(&self) -> Option<&Texture> {
        self.texture.as_ref()
    }
    pub fn size(&self) -> (usize, usize) {
        self.size
    }

    fn upload(&mut self, cx: &mut Cx, w: usize, h: usize, write: impl FnOnce(&mut [u32])) {
        let mut data = self
            .texture
            .as_ref()
            .map(|t| t.take_vec_u32(cx))
            .unwrap_or_default();
        data.resize(w * h, 0);
        write(&mut data);
        if let Some(tex) = &self.texture {
            tex.set_data_u32(cx, w, h, data);
        } else {
            self.texture = Some(Texture::new_with_format(
                cx,
                TextureFormat::VecBGRAu8_32 {
                    width: w,
                    height: h,
                    data: Some(data),
                    updated: TextureUpdated::Full,
                },
            ));
        }
        self.size = (w, h);
    }

    /// Tightly packed NV12, BT.601 video range. Clockwise rotation happens in
    /// the same pass as color conversion. Invalid frames leave the last one intact.
    pub fn upload_nv12(
        &mut self,
        cx: &mut Cx,
        frame: &DecodedVideoFrame,
    ) -> Result<(), FrameError> {
        let (w, h) = (frame.width as usize, frame.height as usize);
        let n = dimensions(w, h)?;
        if w % 2 != 0 || h % 2 != 0 {
            return Err(FrameError::Dimensions);
        }
        if frame.y_plane.len() != n || frame.uv_plane.len() != n / 2 {
            return Err(FrameError::PlaneSize);
        }
        let (width, height) = match frame.rotation_deg {
            0 | 180 => (w, h),
            90 | 270 => (h, w),
            _ => return Err(FrameError::Rotation),
        };
        self.upload(cx, width, height, |data| {
            for (y, line) in frame.y_plane.chunks_exact(w).enumerate() {
                let uv = &frame.uv_plane[(y / 2) * w..];
                for (x, &luma) in line.iter().enumerate() {
                    let u = i32::from(uv[x & !1]) - 128;
                    let v = i32::from(uv[x | 1]) - 128;
                    let l = (i32::from(luma) - 16) * 298 + 128;
                    let channel = |s: i32| ((l + s) >> 8).clamp(0, 255) as u32;
                    let i = match frame.rotation_deg {
                        90 => x * h + h - 1 - y,
                        180 => n - 1 - y * w - x,
                        270 => (w - 1 - x) * h + y,
                        _ => y * w + x,
                    };
                    data[i] = 0xff000000
                        | channel(409 * v) << 16
                        | channel(-100 * u - 208 * v) << 8
                        | channel(516 * u);
                }
            }
        });
        Ok(())
    }
    pub fn upload_rgba(
        &mut self,
        cx: &mut Cx,
        w: usize,
        h: usize,
        rgba: &[u8],
    ) -> Result<(), FrameError> {
        if rgba.len() != dimensions(w, h)? * 4 {
            return Err(FrameError::PlaneSize);
        }
        self.upload(cx, w, h, |data| {
            for (pixel, bytes) in data.iter_mut().zip(rgba.as_chunks::<4>().0) {
                *pixel = u32::from_be_bytes([bytes[3], bytes[0], bytes[1], bytes[2]]);
            }
        });
        Ok(())
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Zoom {
    pub scale: f64,
    pub offset: Vec2d,
}
impl Default for Zoom {
    fn default() -> Self {
        Self {
            scale: 1.,
            offset: dvec2(0., 0.),
        }
    }
}
impl Zoom {
    pub fn change(&mut self, rect: Rect, at: Vec2d, factor: f64, pan: Vec2d) {
        let scale = (self.scale * factor).clamp(1., 8.);
        let focus = at - rect.pos - rect.size * 0.5;
        let offset = focus + (self.offset - focus) * (scale / self.scale) + pan;
        let limit = rect.size * ((scale - 1.) * 0.5);
        self.offset = dvec2(
            offset.x.clamp(-limit.x, limit.x),
            offset.y.clamp(-limit.y, limit.y),
        );
        self.scale = scale;
    }
}

/// Bind camera or share without moving the texture between participant records.
pub(crate) fn tile(
    cx: &mut Cx,
    tile: &ViewRef,
    who: Option<&ParticipantSummary>,
    frame: Option<&VideoTexture>,
    share: bool,
    zoom: Zoom,
) {
    let Some(mut v) = tile.borrow_mut() else {
        return;
    };
    let mut aspect = 0.;
    if let Some(surface) = frame.filter(|_| share || !who.is_some_and(|p| p.video_muted)) {
        if let Some(texture) = surface.texture() {
            v.draw_bg.set_texture(0, texture);
            aspect = surface.size.0 as f32 / surface.size.1 as f32;
        }
    }
    if aspect == 0. {
        v.draw_bg.empty_texture(0);
    }
    let level = who
        .filter(|p| !p.audio_muted)
        .map_or(0., |p| p.speaking_level.clamp(0., 1.));
    let size = v.area().rect(cx).size;
    v.draw_bg.set_dyn_instance(cx, id!(aspect), &[aspect]);
    v.draw_bg.set_dyn_instance(cx, id!(level), &[level]);
    v.draw_bg
        .set_dyn_instance(cx, id!(zoom), &[zoom.scale as f32]);
    v.draw_bg.set_dyn_instance(
        cx,
        id!(pan),
        &[
            (zoom.offset.x / size.x.max(1.)) as f32,
            (zoom.offset.y / size.y.max(1.)) as f32,
        ],
    );
    v.widget(cx, ids!(avatar)).set_visible(cx, aspect == 0.);
    if let Some(p) = who {
        let role = match p.role {
            ParticipantRole::Host => " · 主持人",
            ParticipantRole::CoHost => " · 联席主持",
            ParticipantRole::Guest => " · 访客",
            ParticipantRole::Member => "",
        };
        let mic = if p.audio_muted { "静音 · " } else { "" };
        let kind = if share { "共享 · " } else { "" };
        v.widget(cx, ids!(initial)).set_text(
            cx,
            &p.display_name.chars().next().unwrap_or('?').to_string(),
        );
        v.widget(cx, ids!(name))
            .set_text(cx, &format!("{kind}{mic}{}{role}", p.display_name));
    }
}
