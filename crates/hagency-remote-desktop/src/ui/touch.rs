use super::*;
use RemoteCopilotUiAction::Input as Emit;

fn fraction(r: Rect, p: Vec2d) -> (f64, f64) {
    (
        (p.x - r.pos.x) / r.size.x.max(1.),
        (p.y - r.pos.y) / r.size.y.max(1.),
    )
}
fn button(device: DigitDevice) -> PointerButton {
    match device.mouse_button() {
        Some(b) if b.is_secondary() => PointerButton::Right,
        Some(b) if b.is_middle() => PointerButton::Middle,
        _ => PointerButton::Left,
    }
}
impl RemoteDesktopCopilotView {
    fn click(&self, cx: &mut Cx, button: PointerButton, count: u8) {
        for down in [true, false] {
            self.mouse_button(cx, button, down, count)
        }
    }
    fn mouse_button(&self, cx: &mut Cx, button: PointerButton, down: bool, click_count: u8) {
        let (x_norm, y_norm) = self.virtual_cursor();
        cx.action(Emit(Input::MouseButton {
            button,
            down,
            x_norm,
            y_norm,
            click_count,
        }));
    }
    fn key(&mut self, cx: &mut Cx, code: &str) {
        let modifiers = KeyModifiersMask {
            meta: self.sticky && !self.control,
            control: self.sticky && self.control,
            ..Default::default()
        };
        for down in [true, false] {
            cx.action(Emit(Input::Key {
                key_code: code.into(),
                down,
                modifiers,
            }));
        }
        self.sticky = false;
        self.sync(cx);
    }
    pub(super) fn shortcuts(&mut self, cx: &mut Cx, a: &Actions) {
        let clicked = |id| self.button(cx, &[id]).clicked(a);
        let z = self.viewport.zoom;
        for (id, zoom) in [
            (id!(one), 1.),
            (id!(two), 2.),
            (id!(plus), z + 0.5),
            (id!(minus), z - 0.5),
        ] {
            if clicked(id) {
                self.viewport.center_on(self.virtual_cursor(), zoom);
                self.refresh_cursor(cx);
                return;
            }
        }
        if self.mode != RemoteControlMode::HumanRemote {
            return;
        }
        if clicked(id!(pointer_mode)) {
            self.pointer = match self.pointer {
                MobilePointerMode::Trackpad => MobilePointerMode::DirectTouch,
                MobilePointerMode::DirectTouch => MobilePointerMode::Trackpad,
            };
            self.sync(cx);
            return;
        }
        if clicked(id!(modifier)) {
            self.sticky = !self.sticky;
            self.sync(cx);
            return;
        }
        for (id, code) in [
            (id!(esc), "Escape"),
            (id!(tab), "Tab"),
            (id!(enter), "Enter"),
            (id!(back), "Backspace"),
        ] {
            if clicked(id) {
                self.key(cx, code);
                return;
            }
        }
        if clicked(id!(send_text)) {
            let field = self.widget(cx, ids!(remote_text));
            let text = field.text();
            if text.is_empty() || text.len() > crate::MAX_TEXT_BYTES {
                return;
            }
            if self.sticky {
                if text.len() != 1 || !text.as_bytes()[0].is_ascii_alphanumeric() {
                    return;
                }
                self.key(cx, &text);
            } else {
                cx.action(Emit(Input::Text { text }));
            }
            field.set_text(cx, "");
            return;
        }
        if clicked(id!(left)) {
            self.click(cx, PointerButton::Left, 1)
        } else if clicked(id!(right)) {
            self.click(cx, PointerButton::Right, 1)
        } else if clicked(id!(double)) {
            self.click(cx, PointerButton::Left, 2)
        } else if clicked(id!(wheel_up)) || clicked(id!(wheel_down)) {
            cx.action(Emit(Input::Scroll {
                delta_x: 0.,
                delta_y: if clicked(id!(wheel_up)) { 80. } else { -80. },
            }));
        }
    }
    pub(super) fn stage_event(&mut self, cx: &mut Cx, event: &Event) {
        let area = self.widget(cx, ids!(screen)).area();
        let rect = area.rect(cx);
        if rect.size.x <= 0. || rect.size.y <= 0. {
            return;
        }
        if let Event::TouchUpdate(update) = event {
            let mut active = update.touches.iter().filter(|t| {
                !matches!(t.state, TouchState::Stop | TouchState::Cancel) && rect.contains(t.abs)
            });
            if let (Some(a), Some(b)) = (active.next(), active.next()) {
                let center = (a.abs + b.abs) * 0.5;
                let distance = (a.abs - b.abs).length().max(1.);
                if let Some((old, span)) = self.pinch {
                    self.viewport.pinch(
                        fraction(rect, old),
                        fraction(rect, center),
                        distance / span,
                    );
                    self.refresh_cursor(cx);
                }
                self.pinch = Some((center, distance));
                self.drag = None;
                return;
            }
            self.pinch = None;
        }
        if self.mode != RemoteControlMode::HumanRemote {
            return;
        }
        let direct = self.pointer == MobilePointerMode::DirectTouch;
        let mobile = self.is_mobile_layout();
        match event.hits(cx, area) {
            Hit::FingerDown(e) => {
                cx.set_key_focus(area);
                self.drag = Some((e.abs, false));
                if !mobile {
                    self.direct(cx, rect, e.abs);
                    self.mouse_button(cx, button(e.device), true, e.tap_count.clamp(1, 3) as u8);
                }
            }
            Hit::FingerMove(e) => {
                if let Some((last, moved)) = self.drag {
                    let moved = moved || (e.abs - e.abs_start).length() >= 4.;
                    if !moved && mobile {
                        return;
                    }
                    self.drag = Some((e.abs, moved));
                    if direct {
                        self.direct(cx, rect, e.abs)
                    } else {
                        let delta = e.abs - last;
                        self.position = Some(self.viewport.trackpad(
                            self.virtual_cursor(),
                            delta.x / rect.size.x,
                            delta.y / rect.size.y,
                        ));
                        self.refresh_cursor(cx);
                    }
                    self.send_position(cx);
                }
            }
            Hit::FingerUp(e) => {
                if let Some((_, moved)) = self.drag.take() {
                    let count = e.tap_count.clamp(1, 2) as u8;
                    if direct {
                        self.direct(cx, rect, e.abs)
                    }
                    if !mobile {
                        self.mouse_button(cx, button(e.device), false, count)
                    } else if !moved && !e.cancelled && (e.abs - e.abs_start).length() < 5. {
                        self.click(cx, button(e.device), count)
                    }
                }
            }
            Hit::FingerHoverIn(e) | Hit::FingerHoverOver(e) if !mobile => {
                self.direct(cx, rect, e.abs);
                self.send_position(cx);
            }
            Hit::FingerScroll(e) => cx.action(Emit(Input::Scroll {
                delta_x: -e.scroll.x as f32,
                delta_y: -e.scroll.y as f32,
            })),
            Hit::KeyDown(e) | Hit::KeyUp(e) => {
                let down = matches!(event, Event::KeyDown(_));
                let key_code = match e.key_code {
                    KeyCode::ReturnKey => "Enter".into(),
                    KeyCode::Equals => "Equal".into(),
                    KeyCode::Control | KeyCode::Shift | KeyCode::Logo | KeyCode::Alt => return,
                    code => format!("{code:?}"),
                };
                let m = e.modifiers;
                cx.action(Emit(Input::Key {
                    key_code,
                    down,
                    modifiers: KeyModifiersMask {
                        meta: m.logo,
                        control: m.control,
                        alt: m.alt,
                        shift: m.shift,
                    },
                }));
            }
            _ => {}
        }
    }
    fn direct(&mut self, cx: &mut Cx, rect: Rect, p: Vec2d) {
        let (x, y) = fraction(rect, p);
        self.position = Some(self.viewport.to_remote(x, y));
        self.refresh_cursor(cx);
    }
    fn send_position(&self, cx: &mut Cx) {
        let (x_norm, y_norm) = self.virtual_cursor();
        cx.action(Emit(Input::MouseMove { x_norm, y_norm }));
    }
}
