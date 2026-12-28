use crate::video::Zoom;
use makepad_widgets::makepad_draw::event::finger::TouchState;
use makepad_widgets::*;

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*
    let HudButton = ButtonFlat{
        width: Fit height: 30 padding: Inset{left: 9 right: 9} margin: 0
        draw_text +: {color: #xEDF2FA color_hover: #fff color_focus: #fff color_down: #fff text_style +: {font_size: 10}}
        draw_bg +: {
            border_color: #x475569
            pixel: fn(){
                let s = self.rect_size
                let g = Sdf2d.viewport(self.pos*s)
                g.box(0.5,0.5,s.x-1.,s.y-1.,5.)
                g.fill_keep(#x0F1722DC.mix(#x253348,max(self.hover,self.down)))
                g.stroke(self.border_color,1.)
                return g.result
            }
        }
    }
    mod.widgets.MeetBoardBase = #(MeetBoard::register_widget(vm))
    mod.widgets.MeetBoard = set_type_default() do mod.widgets.MeetBoardBase {
        width: Fill height: Fill flow: Overlay
        main_tile := MeetTile{}
        tile_1 := MeetTile{} tile_2 := MeetTile{}
        tile_3 := MeetTile{} tile_4 := MeetTile{} tile_5 := MeetTile{}
        tile_6 := MeetTile{} tile_7 := MeetTile{} tile_8 := MeetTile{}
        stage_hud := View{visible: false align: Align{x: 1.0 y: 1.0} spacing: 6
            zoom_reset_btn := HudButton{visible: false text: "1x 复位"}
            immersive_mic_btn := HudButton{visible: false text: "开麦"}
            landscape_btn := HudButton{text: "横屏全屏" draw_bg +: {border_color: #x72D3DF88}}
        }
    }
}

#[derive(Script, ScriptHook, Widget)]
pub struct MeetBoard {
    #[source]
    source: ScriptObjectRef,
    #[deref]
    pub view: View,
    #[rust]
    pub count: usize,
    #[rust]
    pub gallery: bool,
    #[rust]
    pub main_aspect: f64,
    #[rust]
    pub main_is_share: bool,
    #[rust]
    pub share_name: String,
    #[rust]
    pub rotate_90: bool,
    #[rust]
    pub immersive: bool,
    #[rust]
    pub zoom: Zoom,
    #[rust]
    pan: Option<Vec2d>,
    #[rust]
    pinch: Option<(u64, u64, Vec2d, f64)>,
    #[rust]
    multi_touch_active: bool,
    #[rust]
    last_tap: Option<(f64, Vec2d)>,
}

pub(super) fn position(
    rect: Rect,
    n: usize,
    i: usize,
    gallery: bool,
    main_is_share: bool,
    immersive: bool,
) -> Rect {
    let s = rect.size;
    let hidden = Rect {
        pos: rect.pos,
        size: Vec2d::default(),
    };
    if immersive {
        return if i == 0 { rect } else { hidden };
    }
    let strip_h = if gallery || n <= 1 || (main_is_share && s.y < 460.) {
        0.
    } else if main_is_share && s.x < 600. {
        64.
    } else {
        (s.y * 0.21).clamp(96., 152.).min(s.y * 0.42)
    };
    if !gallery && i > 0 && strip_h == 0. {
        return hidden;
    }
    if n == 1 || (!gallery && i == 0) {
        let hero_h = (s.y - strip_h).max(0.);
        let pad = 4.0_f64.min(s.x.max(0.) / 2.).min(hero_h / 2.);
        return Rect {
            pos: rect.pos + dvec2(pad, pad),
            size: dvec2((s.x - 2. * pad).max(0.), (hero_h - 2. * pad).max(0.)),
        };
    }
    // Use the same aspect fit for the grid and a single centered strip row.
    let (count, index, cols, height) = if gallery {
        let cols = match n {
            2 if s.y > s.x * 1.05 => 1,
            2..=4 => 2,
            5..=6 if s.y > s.x => 2,
            _ => 3,
        };
        (n, i, cols, s.y)
    } else {
        (n - 1, i - 1, n - 1, strip_h)
    };
    let rows = count.div_ceil(cols);
    let gap = 8.0_f64
        .min((s.x / (cols as f64 + 1.)).max(0.))
        .min((height / (rows as f64 + 1.)).max(0.));
    let row = index / cols;
    let items = (count - row * cols).min(cols);
    // Two outer 4pt margins account for one extra gap per axis.
    let w = (s.x / cols as f64 - gap)
        .min((height / rows as f64 - gap) * 16. / 9.)
        .max(0.);
    let h = w * 9. / 16.;
    let x = (s.x - (w + gap) * items as f64 + gap) * 0.5;
    let y = s.y - height + (height - (h + gap) * rows as f64 + gap) * 0.5;
    Rect {
        pos: rect.pos
            + dvec2(
                (x + (index % cols) as f64 * (w + gap)).clamp(0., (s.x - w).max(0.)),
                (y + row as f64 * (h + gap)).clamp(0., (s.y - h).max(0.)),
            ),
        size: dvec2(w, h),
    }
}

impl MeetBoard {
    pub fn reset_zoom(&mut self, cx: &mut Cx) {
        self.zoom = Zoom::default();
        self.pinch = None;
        self.pan = None;
        self.last_tap = None;
        self.redraw(cx);
    }

    fn transform(&mut self, cx: &mut Cx, rect: Rect, at: Vec2d, factor: f64, pan: Vec2d) {
        self.zoom.change(
            rect,
            self.main_aspect,
            self.main_is_share,
            self.rotate_90,
            at,
            factor,
            pan,
        );
        self.redraw(cx);
    }
}

impl Widget for MeetBoard {
    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        let bounds = cx.peek_walk_turtle(walk);
        let main = position(
            bounds,
            self.count,
            0,
            self.gallery,
            self.main_is_share,
            self.immersive,
        );
        self.zoom
            .clamp_to(main, self.main_aspect, self.main_is_share, self.rotate_90);
        let hud = self.main_is_share && !self.gallery && self.count > 0;
        let reset = self.zoom.scale > 1.02;
        self.widget(cx, ids!(landscape_btn)).set_visible(cx, hud);
        self.widget(cx, ids!(zoom_reset_btn))
            .set_visible(cx, hud && reset);
        self.widget(cx, ids!(immersive_mic_btn))
            .set_visible(cx, self.immersive);
        if let Some(mut overlay) = self.view(cx, ids!(stage_hud)).borrow_mut() {
            overlay.visible = hud;
            overlay.walk = Walk::abs_rect(main);
            let safe = if self.immersive {
                cx.display_context.safe_area_insets
            } else {
                Default::default()
            };
            overlay.layout.padding = Inset {
                right: 10. + safe.right,
                bottom: 10. + safe.bottom,
                ..Default::default()
            };
        }
        for (i, (_, tile)) in self.view.children.iter().take(9).enumerate() {
            if let Some(mut v) = tile.borrow_mut::<View>() {
                let cell = if i == 0 {
                    main
                } else if i < self.count {
                    position(
                        bounds,
                        self.count,
                        i,
                        self.gallery,
                        self.main_is_share,
                        self.immersive,
                    )
                } else {
                    Rect::default()
                };
                v.visible = i < self.count && cell.size.y > 0.;
                if v.visible {
                    v.walk = Walk::abs_rect(cell);
                    if i == 0 {
                        v.draw_bg.set_dyn_instance(
                            cx,
                            id!(corner),
                            &[if self.immersive { 0. } else { 6.5 }],
                        );
                        self.zoom.apply(cx, &mut v, cell.size);
                        // Use the live cell width, including the first frame after rotation.
                        if self.main_is_share && !self.immersive {
                            let suffix = if cell.size.x < 460. {
                                "正在共享"
                            } else if self.gallery {
                                "正在共享屏幕"
                            } else {
                                "正在共享屏幕 · 滚轮/双指缩放"
                            };
                            v.widget(cx, ids!(name))
                                .set_text(cx, &format!("{} {suffix}", self.share_name));
                        }
                    }
                    let compact_pill = cell.size.y < 68.;
                    if let Some(mut medal) = v.view(cx, ids!(medallion)).borrow_mut() {
                        medal.visible = !compact_pill;
                        let diameter = (cell.size.y - 30.).min(cell.size.x - 10.).clamp(24., 68.);
                        medal.walk = Walk::fixed(diameter, diameter);
                    }
                    let reserve = if i == 0 && hud {
                        if reset {
                            166.
                        } else {
                            92.
                        }
                    } else {
                        0.
                    };
                    crate::video::layout_badges(cx, &v, cell.size.x - reserve);
                    let audio_pill = compact_pill && v.widget(cx, ids!(avatar)).visible();
                    if let Some(mut cap) = v.view(cx, ids!(caption)).borrow_mut() {
                        cap.layout.align = Align {
                            x: 0.0,
                            y: if audio_pill { 0.5 } else { 1.0 },
                        };
                        if audio_pill {
                            cap.layout.padding.top = cap.layout.padding.bottom;
                        }
                    }
                    if let Some(mut corner) = v.view(cx, ids!(agent_corner)).borrow_mut() {
                        corner.layout.padding.right += reserve;
                    }
                } else {
                    v.draw_bg.empty_texture(0);
                }
            }
        }
        self.view.draw_walk(cx, scope, walk)
    }

    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        // Give the overlaid controls first refusal on pointer hits.
        self.view.handle_event(cx, event, scope);
        if self.count == 0 || self.gallery {
            self.multi_touch_active = false;
            return;
        }
        let area = self.widget(cx, ids!(main_tile)).area();
        let rect = area.rect(cx);
        let mut ending_pinch = false;
        if let Event::TouchUpdate(e) = event {
            let active = e
                .touches
                .iter()
                .filter(|t| !matches!(t.state, TouchState::Stop | TouchState::Cancel));
            match active.clone().count() {
                0 => {
                    ending_pinch = self.multi_touch_active;
                    self.multi_touch_active = false;
                    self.pinch = None;
                }
                1 => self.pinch = None,
                _ => {
                    self.multi_touch_active = true;
                    self.pan = None;
                    self.last_tap = None;
                    // Never mix a new finger's coordinates with another pair's baseline.
                    let old = self.pinch.take();
                    let find = |uid| active.clone().find(|p| p.uid == uid);
                    let pair = old
                        .and_then(|(a, b, _, _)| find(a).zip(find(b)))
                        .or_else(|| {
                            let a = active.clone().find(|p| rect.contains(p.abs))?;
                            let b = active.clone().find(|p| p.uid != a.uid)?;
                            Some((a, b))
                        });
                    if let Some((a, b)) = pair {
                        let distance = (a.abs - b.abs).length();
                        if distance >= 18. {
                            let center = (a.abs + b.abs) * 0.5;
                            if let Some((ua, ub, prev, span)) = old {
                                if (ua, ub) == (a.uid, b.uid) && span >= 18. {
                                    self.transform(
                                        cx,
                                        rect,
                                        prev,
                                        (distance / span).clamp(0.8, 1.25),
                                        center - prev,
                                    );
                                }
                            }
                            self.pinch = Some((a.uid, b.uid, center, distance));
                        }
                    }
                    return;
                }
            }
        }
        match event.hits(cx, area) {
            Hit::FingerDown(_) | Hit::FingerMove(_) if self.multi_touch_active => self.pan = None,
            Hit::FingerDown(e) => self.pan = Some(e.abs),
            Hit::FingerMove(e) => {
                if let Some(old) = self.pan.replace(e.abs) {
                    self.transform(cx, rect, e.abs, 1., e.abs - old);
                }
            }
            Hit::FingerUp(e) => {
                self.pan = None;
                if ending_pinch
                    || self.multi_touch_active
                    || e.cancelled
                    || (e.abs - e.abs_start).length() > 14.
                {
                    self.last_tap = None;
                } else if self.last_tap.is_some_and(|(time, pos)| {
                    (0.0..=0.32).contains(&(e.time - time)) && (e.abs - pos).length() <= 36.
                }) {
                    self.last_tap = None;
                    if self.zoom.scale > 1.01 {
                        self.reset_zoom(cx);
                    }
                } else {
                    self.last_tap = Some((e.time, e.abs));
                }
            }
            Hit::FingerScroll(e) => self.transform(
                cx,
                rect,
                e.abs,
                (-e.scroll.y * 0.005).exp(),
                Vec2d::default(),
            ),
            Hit::FingerPinch(e) if !self.multi_touch_active => {
                self.transform(cx, rect, e.abs, e.scale.clamp(0.8, 1.25), Vec2d::default())
            }
            _ => {}
        }
    }
}
