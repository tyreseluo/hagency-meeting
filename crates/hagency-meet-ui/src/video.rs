use hagency_meet_proto::{ParticipantRole, ParticipantSummary};
use hagency_rtc::DecodedVideoFrame;
use makepad_widgets::*;

script_mod! {
    use mod.prelude.widgets.*
    mod.widgets.MeetAvatar = View {
        width: 68 height: 68 align: Center show_bg: true
        draw_bg +: {
            hue_idx: instance(0.)
            speaking: instance(0.)
            pixel: fn(){
                let g = Sdf2d.viewport(self.pos*self.rect_size)
                let mut hue = #x356CB0
                if self.hue_idx > 10.5 {hue = #x905587}
                else if self.hue_idx > 9.5 {hue = #x287C97}
                else if self.hue_idx > 8.5 {hue = #x677C32}
                else if self.hue_idx > 7.5 {hue = #x926B28}
                else if self.hue_idx > 6.5 {hue = #x515DA8}
                else if self.hue_idx > 5.5 {hue = #x4A6B83}
                else if self.hue_idx > 4.5 {hue = #xB74747}
                else if self.hue_idx > 3.5 {hue = #xB55A30}
                else if self.hue_idx > 2.5 {hue = #x257D75}
                else if self.hue_idx > 1.5 {hue = #xAD4874}
                else if self.hue_idx > 0.5 {hue = #x7556A8}
                let r = self.rect_size.x*0.5
                g.circle(r,r,r) g.fill(hue)
                if self.speaking > 0.5 {
                    g.circle(r,r,r-1.) g.stroke(#x10B981,2.)
                }
                return g.result
            }
        }
        initial := Label {padding: 0 text: "我" draw_text +: {color: #fff text_style: theme.font_bold{font_size: 22}}}
    }
    mod.widgets.MeetHand = mod.widgets.Icon {
        visible: false icon_walk: Walk{width: 16 height: 16}
        draw_icon +: {svg: mod.widgets.MeetGlyph.hand color: #xFBBF24}
    }
    mod.widgets.MeetTile = View {
        width: Fill height: Fill flow: Overlay show_bg: true
        draw_bg +: {
            frame_tex: texture_2d(float)
            corner: instance(6.5) aspect: instance(0.0)
            is_share: instance(0.0) rotate_90: instance(0.0)
            level: instance(0.0)
            zoom: instance(1.0)
            pan: instance(vec2(0.0,0.0))
            pixel: fn() {
                let s = self.rect_size
                let sdf = Sdf2d.viewport(self.pos * s)
                let background = #x172130.mix(#x0D131D,self.pos.y)
                let mut ink = background
                if self.aspect > 0.0 {
                    let p = self.pos - 0.5 - self.pan
                    let mut q = p
                    let mut ratio = s.x / max(s.y,1.) / self.aspect
                    if self.rotate_90 > 0.5 {
                        q = vec2(p.y, -p.x)
                        ratio = s.y / max(s.x,1.) / self.aspect
                    }
                    let mut fit = vec2(min(1.,ratio),min(1.,1./ratio))
                    if self.is_share > 0.5 {
                        ink = #x070B14
                        fit = vec2(max(1.,ratio),max(1.,1./ratio))
                    }
                    let uv = q * fit / self.zoom + 0.5
                    if uv.x >= 0.0 && uv.x <= 1.0 && uv.y >= 0.0 && uv.y <= 1.0 {
                        ink = self.frame_tex.sample(uv)
                    }
                }
                if self.corner < 0.5 { return ink }
                let glow = smoothstep(0.0,0.05,self.level)
                sdf.box(1.5,1.5,s.x-3.,s.y-3.,self.corner)
                sdf.fill_keep(ink)
                sdf.stroke(#x334257.mix(#x10B981,glow),1.5+glow)
                sdf.box(4.,4.,s.x-8.,s.y-8.,self.corner-2.5)
                sdf.stroke(vec4(0.06,0.73,0.51,glow*0.14),3.)
                return sdf.result
            }
        }
        avatar := View {
            width: Fill height: Fill align: Center
            medallion := mod.widgets.MeetAvatar{}
        }
        caption := View{
            width: Fill height: Fill align: Align{y: 1.0} padding: 9
            identity := RoundedView {
                width: Fit height: Fit padding: Inset{left: 10 right: 10 top: 5 bottom: 5}
                spacing: 6 align: Align{y: 0.5}
                draw_bg +: {color: #x0F1722DE border_radius: 4.5}
                mic_dot := View{
                    width: 8 height: 8 show_bg: true
                    draw_bg +: {
                        muted: instance(0.)
                        pixel: fn(){
                            let g = Sdf2d.viewport(self.pos*self.rect_size)
                            g.circle(4.,4.,4.) g.fill(#x10B981.mix(#xD93D52,self.muted))
                            return g.result
                        }
                    }
                }
                raised_hand := mod.widgets.MeetHand{}
                monitor := mod.widgets.Icon{visible: false icon_walk: Walk{width: 16 height: 16} draw_icon +: {svg: mod.widgets.MeetGlyph.monitor_up color: #x72D3DF}}
                name := Label{padding: 0 max_lines: 1 flow: Right text_overflow: TextOverflow.Ellipsis text: "我" draw_text +: {color: #fff text_style +: {font_size: 11}}}
            }
        }
        agent_corner := View{width: Fill height: Fill align: Align{x: 1.0 y: 1.0} padding: 9
            agent_badge := RoundedView{
                visible: false width: Fit height: 24 spacing: 3 align: Align{y: 0.5} padding: Inset{left: 6 right: 6}
                draw_bg +: {color: #x102A33E0 border_radius: 4.5}
                mod.widgets.Icon{icon_walk: Walk{width: 13 height: 13} draw_icon +: {svg: mod.widgets.MeetGlyph.sparkles color: #x72D3DF}}
                agent_count := Label{padding: 0 draw_text +: {color: #x72D3DF text_style: theme.font_bold{font_size: 10}}}
                agent_suffix := Label{padding: 0 text: "Agent" draw_text +: {color: #x72D3DF text_style +: {font_size: 10}}}
            }
        }
    }
}

// Use the current layout cell, not the previous frame's area. Compact captions
// still leave a gutter between the two badges on a three-column phone grid.
pub(crate) fn layout_badges(cx: &mut Cx, v: &View, width: f64) {
    let agents = v.widget(cx, ids!(agent_badge)).visible();
    let compact = width < 180.;
    let tiny = width < 120.;
    let inset = if tiny { 4. } else { 9. };
    for id in [id!(caption), id!(agent_corner)] {
        if let Some(mut corner) = v.view(cx, &[id]).borrow_mut() {
            corner.layout.padding = Inset {
                left: inset,
                right: inset,
                bottom: inset,
                top: 0.,
            };
        }
    }
    if let Some(mut badge) = v.view(cx, ids!(agent_badge)).borrow_mut() {
        badge.walk.height = Size::Fixed(if tiny { 20. } else { 24. });
    }
    v.widget(cx, ids!(agent_suffix)).set_visible(cx, !compact);
    let reserve = if !agents {
        0.
    } else if compact {
        45.
    } else {
        86.
    };
    let available = (width - 2. * inset - reserve).max(0.);
    let pad = if tiny {
        3.
    } else if compact {
        4.
    } else {
        10.
    };
    let gap = if compact { 3. } else { 6. };
    let hand = v.widget(cx, ids!(raised_hand));
    let icon = if v.widget(cx, ids!(monitor)).visible() {
        16.
    } else {
        8.
    };
    let extras = if hand.visible() { 16. + gap } else { 0. };
    let room = (available - pad * 2. - gap - icon - extras).max(0.);
    if let Some(mut identity) = v.view(cx, ids!(identity)).borrow_mut() {
        identity.walk.max_width = Some(FitBound::Abs(available));
        identity.layout.spacing = gap;
        identity.layout.padding.top = if tiny { 1. } else { 5. };
        identity.layout.padding.bottom = identity.layout.padding.top;
        identity.layout.padding.left = pad;
        identity.layout.padding.right = pad;
    }
    if let Some(mut name) = v.label(cx, ids!(name)).borrow_mut() {
        name.walk.max_width = Some(FitBound::Abs(room));
        name.set_visible(cx, room >= 12.);
    }
}

pub(crate) fn hue_index(name: &str) -> f32 {
    (name.trim().bytes().fold(2_166_136_261u32, |hash, b| {
        (hash ^ u32::from(b)).wrapping_mul(16_777_619)
    }) % 12) as f32
}

pub(crate) fn set_identity(cx: &Cx, v: &View, name: &str, muted: bool) {
    if let Some(mut avatar) = v.view(cx, ids!(medallion)).borrow_mut() {
        avatar
            .draw_bg
            .set_dyn_instance(cx, id!(hue_idx), &[hue_index(name)]);
    }
    if let Some(mut dot) = v.view(cx, ids!(mic_dot)).borrow_mut() {
        dot.draw_bg
            .set_dyn_instance(cx, id!(muted), &[if muted { 1. } else { 0. }]);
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
    external: bool,
    size: (usize, usize),
}

fn dimensions(w: usize, h: usize) -> Result<usize, FrameError> {
    w.checked_mul(h)
        .filter(|n| (1..=33_554_432).contains(n))
        .ok_or(FrameError::Dimensions)
}

// Avoid a non-inlined clamp per channel in dev builds of the Makepad UI.
#[inline(always)]
fn video_channel(value: i32) -> u32 {
    match value >> 8 {
        ..0 => 0,
        256.. => 255,
        byte => byte as u32,
    }
}

#[inline(always)]
fn bgra(y: u8, cr: i32, cg: i32, cb: i32) -> u32 {
    let l = (i32::from(y) - 16) * 298 + 128;
    let r = video_channel(l + cr);
    let g = video_channel(l + cg);
    let b = video_channel(l + cb);
    0xff000000 | r << 16 | g << 8 | b
}

impl VideoTexture {
    /// Retain a host's `TextureFormat::VideoExternal` handle without copying
    /// its pixels. CPU uploads must never reuse that storage.
    pub(crate) fn external((texture, w, h): (Texture, u32, u32)) -> Option<Self> {
        (w > 0 && h > 0).then_some(Self {
            texture: Some(texture),
            external: true,
            size: (w as usize, h as usize),
        })
    }

    pub(crate) fn is_external(&self) -> bool {
        self.external
    }

    pub fn texture(&self) -> Option<&Texture> {
        self.texture.as_ref()
    }
    pub fn size(&self) -> (usize, usize) {
        self.size
    }

    fn upload(&mut self, cx: &mut Cx, w: usize, h: usize, write: impl FnOnce(&mut [u32])) {
        if self.external {
            *self = Self::default();
        }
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
            if frame.rotation_deg == 0 {
                // Each NV12 chroma pair covers a 2x2 block. Walk consecutive
                // pixel pairs in both rows without rotating or masking indices.
                for ((rows, luma), chroma) in data
                    .chunks_exact_mut(2 * w)
                    .zip(frame.y_plane.chunks_exact(2 * w))
                    .zip(frame.uv_plane.chunks_exact(w))
                {
                    let (top, bottom) = rows.split_at_mut(w);
                    let top = top.as_chunks_mut::<2>().0;
                    let bottom = bottom.as_chunks_mut::<2>().0;
                    let (y0, y1) = luma.split_at(w);
                    let y0 = y0.as_chunks::<2>().0;
                    let y1 = y1.as_chunks::<2>().0;
                    for (i, &[u, v]) in chroma.as_chunks::<2>().0.iter().enumerate() {
                        let u = i32::from(u) - 128;
                        let v = i32::from(v) - 128;
                        let (cr, cg, cb) = (409 * v, -100 * u - 208 * v, 516 * u);
                        top[i] = [bgra(y0[i][0], cr, cg, cb), bgra(y0[i][1], cr, cg, cb)];
                        bottom[i] = [bgra(y1[i][0], cr, cg, cb), bgra(y1[i][1], cr, cg, cb)];
                    }
                }
                return;
            }
            for (y, line) in frame.y_plane.chunks_exact(w).enumerate() {
                let uv = &frame.uv_plane[(y / 2) * w..];
                for (x, &luma) in line.iter().enumerate() {
                    let u = i32::from(uv[x & !1]) - 128;
                    let v = i32::from(uv[x | 1]) - 128;
                    let i = match frame.rotation_deg {
                        90 => x * h + h - 1 - y,
                        180 => n - 1 - y * w - x,
                        270 => (w - 1 - x) * h + y,
                        _ => y * w + x,
                    };
                    data[i] = bgra(luma, 409 * v, -100 * u - 208 * v, 516 * u);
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
    /// Mirror MeetTile's fit, swapping the axes back into screen space
    /// before limiting the pan. A letterboxed axis stays centered.
    pub fn clamp_to(&mut self, rect: Rect, aspect: f64, is_share: bool, rotate_90: bool) {
        let s = rect.size;
        if aspect <= 0. || s.x <= 1. || s.y <= 1. || self.scale <= 1.005 {
            *self = Self::default();
            return;
        }
        self.scale = self.scale.min(4.);
        let ratio = if rotate_90 { s.y / s.x } else { s.x / s.y } / aspect;
        let fit = |r: f64| if is_share { r.max(1.) } else { r.min(1.) };
        let (x, y) = (fit(ratio), fit(1. / ratio));
        let (x, y) = if rotate_90 { (y, x) } else { (x, y) };
        let limit_x = s.x * 0.5 * (self.scale / x - 1.).max(0.);
        let limit_y = s.y * 0.5 * (self.scale / y - 1.).max(0.);
        self.offset.x = self.offset.x.clamp(-limit_x, limit_x);
        self.offset.y = self.offset.y.clamp(-limit_y, limit_y);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn change(
        &mut self,
        rect: Rect,
        aspect: f64,
        is_share: bool,
        rotate_90: bool,
        at: Vec2d,
        factor: f64,
        pan: Vec2d,
    ) {
        let scale = (self.scale * factor).clamp(1., 4.);
        let focus = at - rect.pos - rect.size * 0.5;
        self.offset = focus + (self.offset - focus) * (scale / self.scale) + pan;
        self.scale = scale;
        self.clamp_to(rect, aspect, is_share, rotate_90);
    }

    pub fn apply(self, cx: &mut Cx, v: &mut View, size: Vec2d) {
        v.draw_bg
            .set_dyn_instance(cx, id!(zoom), &[self.scale as f32]);
        v.draw_bg.set_dyn_instance(
            cx,
            id!(pan),
            &[
                (self.offset.x / size.x.max(1.)) as f32,
                (self.offset.y / size.y.max(1.)) as f32,
            ],
        );
    }
}

/// Bind camera or share without moving the texture between participant records.
pub(crate) fn tile(
    cx: &mut Cx,
    tile: &ViewRef,
    who: Option<&ParticipantSummary>,
    frame: Option<&VideoTexture>,
    share: bool,
    rotate_90: bool,
    immersive: bool,
) -> f64 {
    let Some(mut v) = tile.borrow_mut() else {
        return 0.;
    };
    let mut aspect = 0.;
    if let Some(surface) = frame.filter(|_| share || !who.is_some_and(|p| p.video_muted)) {
        if let Some(texture) = surface.texture() {
            v.draw_bg.set_texture(0, texture);
            aspect = surface.size.0 as f64 / surface.size.1 as f64;
        }
    }
    if aspect == 0. {
        v.draw_bg.empty_texture(0);
    }
    let level = who
        .filter(|p| !p.audio_muted)
        .map_or(0., |p| p.speaking_level.clamp(0., 1.));
    v.draw_bg
        .set_dyn_instance(cx, id!(aspect), &[aspect as f32]);
    v.draw_bg
        .set_dyn_instance(cx, id!(is_share), &[if share { 1. } else { 0. }]);
    v.widget(cx, ids!(raised_hand))
        .set_visible(cx, who.is_some_and(|p| p.hand_raised));
    v.widget(cx, ids!(monitor)).set_visible(cx, share);
    v.widget(cx, ids!(mic_dot)).set_visible(cx, !share);
    v.draw_bg.set_dyn_instance(cx, id!(level), &[level]);
    v.draw_bg
        .set_dyn_instance(cx, id!(rotate_90), &[if rotate_90 { 1. } else { 0. }]);
    v.widget(cx, ids!(caption)).set_visible(cx, !immersive);
    v.widget(cx, ids!(agent_corner)).set_visible(cx, !immersive);
    v.widget(cx, ids!(avatar)).set_visible(cx, aspect == 0.);
    let count = who.map_or(0, |p| p.personal_agent_count);
    v.widget(cx, ids!(agent_badge)).set_visible(cx, count > 0);
    if count > 0 {
        v.widget(cx, ids!(agent_count))
            .set_text(cx, &count.to_string());
    }
    if let Some(p) = who {
        let role = match p.role {
            ParticipantRole::Host => " · 主持人",
            ParticipantRole::CoHost => " · 联席主持",
            ParticipantRole::Guest => " · 访客",
            ParticipantRole::Member => "",
        };
        set_identity(cx, &v, &p.display_name, p.audio_muted);
        v.widget(cx, ids!(initial)).set_text(
            cx,
            &p.display_name
                .trim()
                .chars()
                .next()
                .unwrap_or('?')
                .to_string(),
        );
        if !share {
            v.widget(cx, ids!(name))
                .set_text(cx, &format!("{}{role}", p.display_name));
        }
    }
    aspect
}
