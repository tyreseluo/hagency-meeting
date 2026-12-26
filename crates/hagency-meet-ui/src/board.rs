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

fn position(rect: Rect, n: usize, i: usize, gallery: bool) -> Rect {
    let s = rect.size;
    let mut pos = rect.pos;
    let size = if n == 1 {
        s
    } else if gallery {
        let (cols, rows) = match n {
            2 if s.y > s.x => (1, 2),
            2 => (2, 1),
            3..=4 => (2, 2),
            _ => (3, 3),
        };
        let size = dvec2(s.x / cols as f64, s.y / rows as f64);
        pos += dvec2((i % cols) as f64 * size.x, (i / cols) as f64 * size.y);
        size
    } else {
        let h = (s.y * 0.24).min(132.);
        if i == 0 {
            dvec2(s.x, s.y - h)
        } else {
            let w = s.x / (n - 1) as f64;
            pos += dvec2((i - 1) as f64 * w, s.y - h);
            dvec2(w, h)
        }
    };
    Rect {
        pos: pos + dvec2(3., 3.),
        size: dvec2((size.x - 6.).max(0.), (size.y - 6.).max(0.)),
    }
}

impl Widget for MeetBoard {
    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        let bounds = cx.peek_walk_turtle(walk);
        for (i, (_, tile)) in self.view.children.iter().enumerate() {
            if let Some(mut v) = tile.borrow_mut::<View>() {
                v.visible = i < self.count;
                if v.visible {
                    v.walk = Walk::abs_rect(position(bounds, self.count, i, self.gallery));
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
