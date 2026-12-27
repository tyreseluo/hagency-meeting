use crate::video::Zoom;
use makepad_widgets::makepad_draw::event::finger::TouchState;
use makepad_widgets::*;

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*
    mod.widgets.MeetBoardBase = #(MeetBoard::register_widget(vm))
    mod.widgets.MeetBoard = set_type_default() do mod.widgets.MeetBoardBase {
        width: Fill height: Fill flow: Overlay
        main_tile := MeetTile{}
        tile_1 := MeetTile{} tile_2 := MeetTile{}
        tile_3 := MeetTile{} tile_4 := MeetTile{} tile_5 := MeetTile{}
        tile_6 := MeetTile{} tile_7 := MeetTile{} tile_8 := MeetTile{}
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
    pub zoom: Zoom,
    #[rust]
    pan: Option<Vec2d>,
    #[rust]
    pinch: Option<(Vec2d, f64)>,
}

pub(super) fn position(rect: Rect, n: usize, i: usize, gallery: bool) -> Rect {
    let s = rect.size;
    let strip_h = if !gallery && n > 1 {
        (s.y * 0.21).clamp(96., 152.).min(s.y * 0.42)
    } else {
        0.
    };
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

impl Widget for MeetBoard {
    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        let bounds = cx.peek_walk_turtle(walk);
        for (i, (_, tile)) in self.view.children.iter().enumerate() {
            if let Some(mut v) = tile.borrow_mut::<View>() {
                v.visible = i < self.count;
                if v.visible {
                    let cell = position(bounds, self.count, i, self.gallery);
                    v.walk = Walk::abs_rect(cell);
                    if let Some(mut medal) = v.view(cx, ids!(medallion)).borrow_mut() {
                        let diameter = (cell.size.y - 52.).min(cell.size.x - 12.).clamp(36., 68.);
                        medal.walk = Walk::fixed(diameter, diameter);
                    }
                    crate::video::layout_badges(cx, &v, cell.size.x);
                } else {
                    v.draw_bg.empty_texture(0);
                }
            }
        }
        self.view.draw_walk(cx, scope, walk)
    }
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        if self.count > 0 && !self.gallery {
            let area = self.widget(cx, ids!(main_tile)).area();
            let rect = area.rect(cx);
            // Native trackpads produce FingerPinch. Touchscreens expose both
            // contacts together, including stationary fingers in the gesture.
            if let Event::TouchUpdate(e) = event {
                let mut points = e.touches.iter().filter(|t| {
                    !matches!(t.state, TouchState::Stop | TouchState::Cancel)
                        && rect.contains(t.abs)
                });
                if let (Some(a), Some(b)) = (points.next(), points.next()) {
                    let center = (a.abs + b.abs) * 0.5;
                    let distance = (a.abs - b.abs).length().max(1.);
                    if let Some((old, span)) = self.pinch {
                        self.zoom.change(rect, old, distance / span, center - old);
                        self.redraw(cx);
                    }
                    self.pinch = Some((center, distance));
                    self.pan = None;
                    return;
                }
                self.pinch = None;
            }
            match event.hits(cx, area) {
                Hit::FingerDown(e) => self.pan = Some(e.abs),
                Hit::FingerMove(e) => {
                    if let Some(old) = self.pan.replace(e.abs) {
                        self.zoom.change(rect, e.abs, 1., e.abs - old);
                        self.redraw(cx);
                    }
                }
                Hit::FingerUp(_) => self.pan = None,
                Hit::FingerScroll(e) => {
                    self.zoom
                        .change(rect, e.abs, (-e.scroll.y * 0.005).exp(), dvec2(0., 0.));
                    self.redraw(cx);
                }
                Hit::FingerPinch(e) => {
                    self.zoom.change(rect, e.abs, e.scale, dvec2(0., 0.));
                    self.redraw(cx);
                }
                _ => {}
            }
        }
        self.view.handle_event(cx, event, scope);
    }
}
