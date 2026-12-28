use super::*;

impl MeetingStageView {
    fn has_whisper_recipient(&self) -> bool {
        self.state
            .advisor
            .personal
            .iter()
            .any(|(agent, _)| agent.active)
    }

    pub(super) fn require_whisper_recipient(&mut self, cx: &mut Cx) -> bool {
        if self.has_whisper_recipient() {
            return true;
        }
        if self.state.drawer != Drawer::Advisor {
            self.show_drawer(cx, Drawer::Advisor);
        }
        self.show_toast(cx, "请先勾选至少 1 个随行个人 Agent", true);
        false
    }

    pub(super) fn stop_unaddressed_whisper(&mut self, cx: &mut Cx) {
        if self.state.whispering || self.state.whisper_key {
            self.state.whisper_key = false;
            self.set_private_whisper(cx, false, 0., 0);
            cx.action(MeetUiAction::SetPrivateWhisper(false));
        }
    }

    /// The host confirms isolation before this UI indicates a private channel.
    /// Meter refreshes never change the public microphone's state.
    pub fn set_private_whisper(
        &mut self,
        cx: &mut Cx,
        active: bool,
        level: f32,
        agent_count: usize,
    ) {
        let count = agent_count;
        // A late meter callback cannot reopen a session after deselection.
        let active = active && count > 0 && self.has_whisper_recipient();
        self.widget(cx, ids!(whisper_banner))
            .set_visible(cx, active && !self.state.landscape_fullscreen);
        if active != self.state.whispering {
            let mut button = self.widget(cx, ids!(whisper_btn));
            if active {
                script_apply_eval!(cx,button,{draw_text +: {color: #x72D3DF} draw_icon +: {color: #x72D3DF}});
            } else {
                script_apply_eval!(cx,button,{draw_text +: {color: #xEDF2FA} draw_icon +: {color: #xEDF2FA}});
            }
        }
        if active && (!self.state.whispering || self.state.whisper_count != count) {
            self.widget(cx, ids!(whisper_text)).set_text(
                cx,
                &format!(
                    "🔒 对内私密语音中 · 仅您的 {count} 个个人 Agent 可听（会中其他人完全不可闻）"
                ),
            );
        }
        self.state.whisper_count = count;
        self.state.whispering = active;
        self.widget(cx, ids!(whisper_btn))
            .set_text(cx, if active { "结束对内" } else { "对内说" });
        if let Some(mut button) = self.button(cx, ids!(whisper_btn)).borrow_mut() {
            button
                .draw_bg
                .set_dyn_instance(cx, id!(off_state), &[if active { 1. } else { 0. }]);
        }
        let level = if active && level.is_finite() {
            level.clamp(0., 1.)
        } else {
            0.
        };
        if let Some(mut meter) = self.view(cx, ids!(whisper_meter)).borrow_mut() {
            meter.draw_bg.set_dyn_instance(cx, id!(level), &[level]);
        }
        self.redraw(cx);
    }

    pub(super) fn start_whisper(&mut self, cx: &mut Cx, event: &Event) -> bool {
        let Event::KeyDown(key) = event else {
            return false;
        };
        if self.state.advisor.personal.is_empty()
            || key.key_code != KeyCode::Space
            || !key.modifiers.alt
        {
            return false;
        }
        if self.state.whisper_key {
            return true;
        }
        if cx.text_input_has_focus() || cx.hosted_ime_state().visible {
            return false;
        }
        if !self.state.whispering && !key.is_repeat && self.require_whisper_recipient(cx) {
            self.state.whisper_key = true;
            cx.action(MeetUiAction::SetPrivateWhisper(true));
        }
        true
    }

    // Release before modal event routing, even if the focus has moved since
    // key-down. Releasing a key must never close a click-started session.
    pub(super) fn release_whisper(&mut self, cx: &mut Cx, event: &Event) -> bool {
        if !self.state.whisper_key {
            return false;
        }
        let released =
            matches!(event,Event::KeyUp(key) if matches!(key.key_code,KeyCode::Space|KeyCode::Alt));
        if released
            || matches!(
                event,
                Event::WindowLostFocus(_) | Event::Pause | Event::Background
            )
        {
            self.state.whisper_key = false;
            cx.action(MeetUiAction::SetPrivateWhisper(false));
        }
        released
    }
}
