use crate::{hub::now_ms, MeetUiAction};
use hagency_meet_proto::{
    parse_invite_from_text, GuestJoinPolicy, MeetingCode, ParsedInviteClipboard,
};
use makepad_widgets::*;

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*
    let Field = View {height: Fit flow: Down spacing: 4}
    let Input = MeetInput {height: 38 padding: Inset{left: 10 right: 10 top: 9 bottom: 6}}
    let ErrorNote = MeetNote {visible: false draw_text +: {color: #xC43245}}
    let On = MeetToggle {animator +: {active +: {default: @on}}}
    mod.widgets.JoinMeetingDialogViewBase = #(JoinMeetingDialogView::register_widget(vm))
    mod.widgets.JoinMeetingDialogView = set_type_default() do mod.widgets.JoinMeetingDialogViewBase {
        width: Fill height: Fill flow: Down padding: 24 spacing: 14 show_bg: true
        draw_bg +: {pixel: fn(){return #xFFFFFF}}
        View{height: Fit align: Align{y: 0.5} spacing: 10
            cancel := MeetBackBtn{}
            dialog_title := MeetTitle{text: "加入会议"}
        }
        ScrollYView{width: Fill height: Fill flow: Down spacing: 10
            hint_row := RoundedView{visible: false height: Fit padding: 5 align: Align{y: 0.5}
                draw_bg +: {color: #xDDF0F2 border_radius: 3.0}
                notice := MeetNote{draw_text +: {color: #x09616F}}
                fill_code := MeetButton{height: 28 text: "一键填入"}
            }
            Field{
                MeetNote{text: "会议号"}
                code := Input{empty_text: "请输入 9 位会议号或邀请链接"}
            }
            Field{
                MeetNote{text: "您的名称"}
                display_name := Input{empty_text: "输入参会名称"}
            }
            Field{
                MeetNote{text: "入会密码"}
                passcode := Input{is_password: true input_mode: mod.ime.InputMode.Numeric empty_text: "输入 6 位入会密码（若会议设密）"}
            }
            Field{
                MeetNote{text: "会议设置"}
                connect_audio := On{text: "自动连接音频"}
                mic_on := On{text: "入会时开启麦克风"}
                camera_on := MeetToggle{text: "入会时开启摄像头"}
                share_audio_on := On{text: "共享电脑声音"}
            }
        }
        error_note := ErrorNote{}
        submit := MeetPrimary{width: Fill height: 42 text: "加入会议" enabled: false}
    }

    mod.widgets.ScheduleMeetingDialogViewBase = #(ScheduleMeetingDialogView::register_widget(vm))
    mod.widgets.ScheduleMeetingDialogView = set_type_default() do mod.widgets.ScheduleMeetingDialogViewBase {
        width: Fill height: Fill flow: Down padding: 24 spacing: 14 show_bg: true
        draw_bg +: {pixel: fn(){return #xFFFFFF}}
        View{height: Fit align: Align{y: 0.5} spacing: 10
            cancel := MeetBackBtn{}
            dialog_title := MeetTitle{text: "预定会议"}
        }
        ScrollYView{width: Fill height: Fill flow: Down spacing: 14
            Field{
                MeetNote{text: "会议主题"}
                subject := Input{empty_text: "请输入会议主题"}
            }
            View{height: Fit spacing: 10
                Field{
                    MeetNote{text: "几分钟后开始"}
                    start := Input{text: "15" is_numeric_only: true}
                }
                Field{
                    MeetNote{text: "会议时长（分钟）"}
                    duration := Input{text: "60" is_numeric_only: true}
                }
            }
            Field{
                MeetNote{text: "入会密码"}
                schedule_pass := Input{empty_text: "设置 6 位入会密码" is_password: true input_mode: mod.ime.InputMode.Numeric}
            }
            Field{
                MeetNote{text: "主持人密码（选填，留空自动生成）"}
                host_passcode := Input{empty_text: "输入 6 位主持人密码" is_password: true input_mode: mod.ime.InputMode.Numeric}
            }
            waiting := MeetToggle{text: "开启等候室"}
            policy := MeetNote{text: "凭正确密码直接入会"}
            matrix := MeetToggle{text: "同时发送到当前聊天室"}
        }
        error_note := ErrorNote{}
        submit := MeetPrimary{width: Fill height: 42 text: "预定会议"}
    }
}

fn show_error(view: &mut View, cx: &mut Cx, message: &str) {
    let label = view.widget(cx, ids!(error_note));
    label.set_text(cx, message);
    label.set_visible(cx, !message.is_empty());
    view.redraw(cx);
}

#[derive(Script, ScriptHook, Widget)]
pub struct JoinMeetingDialogView {
    #[source]
    source: ScriptObjectRef,
    #[deref]
    view: View,
    #[rust]
    share_mode: bool,
    #[rust]
    hint: ParsedInviteClipboard,
    #[rust]
    filled_for: Option<MeetingCode>,
}

fn formatted(raw: &str) -> String {
    let mut text = String::new();
    for (i, ch) in raw.chars().filter(char::is_ascii_digit).enumerate() {
        if i == 3 || i == 6 {
            text.push('-');
        }
        text.push(ch);
    }
    text
}

impl JoinMeetingDialogView {
    pub fn prepare(&mut self, cx: &mut Cx, display_name: &str, share_screen_immediately: bool) {
        self.share_mode = share_screen_immediately;
        self.widget(cx, ids!(dialog_title)).set_text(
            cx,
            if self.share_mode {
                "共享屏幕入会"
            } else {
                "加入会议"
            },
        );
        self.widget(cx, ids!(code)).set_text(cx, "");
        self.set_passcode(cx, "");
        self.set_display_name(cx, display_name);
        self.set_clipboard_hint(cx, "");
        self.set_error(cx, "");
        for (key, on) in [
            (id!(connect_audio), true),
            (id!(mic_on), true),
            (id!(camera_on), false),
        ] {
            self.check_box(cx, &[key]).set_active(cx, on, Animate::No);
        }
    }
    pub fn set_error(&mut self, cx: &mut Cx, msg: &str) {
        show_error(&mut self.view, cx, msg);
    }
    pub fn set_screen_share_audio(&mut self, cx: &mut Cx, enabled: bool) {
        self.check_box(cx, ids!(share_audio_on))
            .set_active(cx, enabled, Animate::No);
    }
    pub fn set_display_name(&mut self, cx: &mut Cx, name: &str) {
        self.widget(cx, ids!(display_name)).set_text(cx, name);
        self.validate(cx);
    }
    pub fn typed_meeting_code(&self, cx: &Cx) -> Option<MeetingCode> {
        MeetingCode::parse(&self.widget(cx, ids!(code)).text()).ok()
    }
    /// A delayed lookup must not replace a typed PIN or fill another meeting.
    pub fn set_remembered_passcode(&mut self, cx: &mut Cx, code: &MeetingCode, pass: &str) {
        let input = self.widget(cx, ids!(passcode));
        if !pass.is_empty()
            && input.text().is_empty()
            && self.typed_meeting_code(cx).as_ref() == Some(code)
        {
            self.filled_for = Some(code.clone());
            input.set_text(cx, pass);
        }
    }
    pub fn set_passcode(&mut self, cx: &mut Cx, pass: &str) {
        self.filled_for = None;
        self.widget(cx, ids!(passcode)).set_text(cx, pass);
    }
    pub fn set_clipboard_hint(&mut self, cx: &mut Cx, text: &str) {
        self.hint = parse_invite_from_text(text);
        self.widget(cx, ids!(hint_row))
            .set_visible(cx, self.hint.meeting_code.is_some());
        if let Some(code) = &self.hint.meeting_code {
            self.widget(cx, ids!(notice))
                .set_text(cx, &format!("检测到会议号 {}", code.formatted()));
        }
        self.redraw(cx);
    }
    fn validate(&self, cx: &mut Cx) -> Option<MeetingCode> {
        let code = self
            .typed_meeting_code(cx)
            .filter(|_| !self.widget(cx, ids!(display_name)).text().trim().is_empty());
        self.button(cx, ids!(submit))
            .set_enabled(cx, code.is_some());
        code
    }
    fn fill(&mut self, cx: &mut Cx, invite: &ParsedInviteClipboard) {
        if let Some(code) = &invite.meeting_code {
            self.filled_for = invite.passcode.as_ref().map(|_| code.clone());
            self.widget(cx, ids!(code)).set_text(cx, &code.formatted());
            self.widget(cx, ids!(passcode))
                .set_text(cx, invite.passcode.as_deref().unwrap_or_default());
            self.widget(cx, ids!(hint_row)).set_visible(cx, false);
        }
    }
    fn actions(&mut self, cx: &mut Cx, a: &Actions) {
        if self.button(cx, ids!(cancel)).clicked(a) {
            cx.action(MeetUiAction::CloseModalDialog);
            return;
        }
        if let Some(enabled) = self.check_box(cx, ids!(share_audio_on)).changed(a) {
            cx.action(MeetUiAction::SetScreenShareAudio(enabled));
        }
        let input = self.text_input(cx, ids!(code));
        if self.button(cx, ids!(fill_code)).clicked(a) {
            let invite = std::mem::take(&mut self.hint);
            self.fill(cx, &invite);
            self.set_error(cx, "");
        } else if let Some(raw) = input.changed(a) {
            // An invite PIN must never follow an edit to a different meeting.
            if self
                .filled_for
                .as_ref()
                .is_some_and(|old| MeetingCode::parse(&raw).as_ref().ok() != Some(old))
            {
                self.set_passcode(cx, "");
            }
            self.set_error(cx, "");
            if raw
                .chars()
                .all(|c| c.is_ascii_digit() || c == '-' || c.is_whitespace())
            {
                let text = formatted(&raw);
                if text != raw {
                    let mut cursor = input.cursor();
                    cursor.index = formatted(raw.get(..cursor.index).unwrap_or(&raw)).len();
                    input.set_text(cx, &text);
                    input.set_cursor(cx, cursor, false);
                }
                if text.len() >= 11 && MeetingCode::parse(&text).is_err() {
                    self.set_error(cx, "会议号校验失败，请核对");
                }
            } else {
                let invite = parse_invite_from_text(&raw);
                if invite.meeting_code.is_some() {
                    self.fill(cx, &invite);
                } else {
                    input.set_text(cx, "");
                    self.set_error(cx, "未识别有效会议号");
                }
            }
        } else if self.text_input(cx, ids!(passcode)).changed(a).is_some() {
            self.filled_for = None;
            self.set_error(cx, "");
        }
        let code = self.validate(cx);
        if self.button(cx, ids!(submit)).clicked(a) {
            if let Some(code) = code {
                let pass = self.widget(cx, ids!(passcode)).text();
                let connect_audio = self.check_box(cx, ids!(connect_audio)).active(cx);
                cx.action(MeetUiAction::JoinDirect {
                    meeting_code: code.digits().to_owned(),
                    display_name: self.widget(cx, ids!(display_name)).text().trim().to_owned(),
                    passcode: (!pass.is_empty()).then_some(pass),
                    connect_audio,
                    microphone: connect_audio && self.check_box(cx, ids!(mic_on)).active(cx),
                    camera: self.check_box(cx, ids!(camera_on)).active(cx),
                    share_screen_immediately: self.share_mode,
                });
            }
        }
    }
}
impl Widget for JoinMeetingDialogView {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        self.view.handle_event(cx, event, scope);
        if let Event::Actions(a) = event {
            self.actions(cx, a);
        }
    }
    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        self.view.draw_walk(cx, scope, walk)
    }
}

#[derive(Script, ScriptHook, Widget)]
pub struct ScheduleMeetingDialogView {
    #[source]
    source: ScriptObjectRef,
    #[deref]
    view: View,
    #[rust]
    matrix_room: Option<String>,
}
impl ScheduleMeetingDialogView {
    pub fn set_matrix_room(&mut self, cx: &mut Cx, room: Option<(&str, &str)>) {
        let id = room.map(|(id, _)| id.to_owned());
        if id != self.matrix_room {
            self.check_box(cx, ids!(matrix))
                .set_active(cx, false, Animate::No);
        }
        self.matrix_room = id;
        let label = room.map_or_else(
            || "同时发送到当前聊天室".to_owned(),
            |(_, name)| format!("同时发送到 {name}"),
        );
        self.widget(cx, ids!(matrix)).set_text(cx, &label);
    }
    pub fn set_error(&mut self, cx: &mut Cx, msg: &str) {
        show_error(&mut self.view, cx, msg);
    }
    fn schedule(&self, cx: &Cx) -> Result<MeetUiAction, &'static str> {
        let field = |id| self.widget(cx, &[id]).text();
        let title = field(id!(subject)).trim().to_owned();
        if title.is_empty() {
            return Err("请输入会议主题");
        }
        let passcode = field(id!(schedule_pass));
        if !hagency_meet_proto::validate_passcode(&passcode) {
            return Err("请设置 6 位数字密码");
        }
        let host_passcode = field(id!(host_passcode));
        if !host_passcode.is_empty() && !hagency_meet_proto::validate_passcode(&host_passcode) {
            return Err("主持人密码需为 6 位数字");
        }
        let delay = field(id!(start))
            .parse::<u32>()
            .map_err(|_| "请输入有效开始时间")?;
        let duration_minutes = field(id!(duration))
            .parse::<u32>()
            .ok()
            .filter(|n| *n > 0)
            .ok_or("请输入有效会议时长")?;
        let share_to_matrix = self.check_box(cx, ids!(matrix)).active(cx);
        let policy = if self.check_box(cx, ids!(waiting)).active(cx) {
            GuestJoinPolicy::WaitingRoom
        } else {
            GuestJoinPolicy::PasscodeDirect
        };
        Ok(MeetUiAction::Schedule {
            title,
            start_ms: now_ms() + i64::from(delay) * 60000,
            duration_minutes,
            passcode,
            host_passcode: (!host_passcode.is_empty()).then_some(host_passcode),
            policy,
            share_to_matrix,
            matrix_room_id: if share_to_matrix {
                self.matrix_room.clone()
            } else {
                None
            },
        })
    }
}
impl Widget for ScheduleMeetingDialogView {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        self.view.handle_event(cx, event, scope);
        if let Event::Actions(a) = event {
            if let Some(wait) = self.check_box(cx, ids!(waiting)).changed(a) {
                self.widget(cx, ids!(policy)).set_text(
                    cx,
                    if wait {
                        "访客需主持人准入"
                    } else {
                        "凭正确密码直接入会"
                    },
                );
            }
            if self.button(cx, ids!(cancel)).clicked(a) {
                cx.action(MeetUiAction::CloseModalDialog);
            } else if self.button(cx, ids!(submit)).clicked(a) {
                match self.schedule(cx) {
                    Ok(action) => {
                        self.set_error(cx, "");
                        cx.action(action);
                    }
                    Err(message) => self.set_error(cx, message),
                }
            }
        }
    }
    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        self.view.draw_walk(cx, scope, walk)
    }
}
