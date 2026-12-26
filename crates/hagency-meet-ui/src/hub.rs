use crate::{common::*, MeetUiAction};
use hagency_meet_proto::{
    GuestJoinPolicy, MeetingCode, MeetingInfo, MeetingStatus, ParsedInviteClipboard,
};
use makepad_widgets::*;
use std::time::{SystemTime, UNIX_EPOCH};

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*
    let ActionCard = MeetButton {
        width: Fill height: 96 padding: Inset{top: 36}
        draw_text +: {text_style: theme.font_bold{font_size: 12}}
        draw_bg +: {
            glyph: instance(0.0)
            pixel: fn() {
                let s = self.rect_size
                let p = self.pos * s
                let bg = Sdf2d.viewport(p)
                bg.box(0.,0.,s.x,s.y,14.)
                bg.fill(#x0F766E15.mix(#x0F766E35, self.hover).mix(#x0F766E50,self.down))
                let g = Sdf2d.viewport(p - vec2(s.x * 0.5,32.))
                let ink = #x0F766E
                if self.glyph < 0.5 {
                    g.box(-15.,-9.,19.,18.,4.)
                    g.stroke(ink,2.)
                    g.move_to(4.,-3.) g.line_to(14.,-9.) g.line_to(14.,9.) g.line_to(4.,3.)
                    g.stroke(ink,2.)
                } else if self.glyph < 1.5 {
                    g.box(-12.,-12.,24.,24.,6.) g.stroke(ink,2.)
                    g.move_to(-6.,0.) g.line_to(6.,0.) g.stroke(ink,2.)
                    g.move_to(0.,-6.) g.line_to(0.,6.) g.stroke(ink,2.)
                } else if self.glyph < 2.5 {
                    g.box(-12.,-10.,24.,22.,4.) g.stroke(ink,2.)
                    g.move_to(-12.,-3.) g.line_to(12.,-3.) g.stroke(ink,2.)
                    g.move_to(-6.,-13.) g.line_to(-6.,-7.) g.stroke(ink,2.)
                    g.move_to(6.,-13.) g.line_to(6.,-7.) g.stroke(ink,2.)
                    g.circle(-5.,4.,2.) g.fill(ink)
                } else {
                    g.box(-14.,-11.,28.,19.,3.) g.stroke(ink,2.)
                    g.move_to(-7.,13.) g.line_to(7.,13.) g.stroke(ink,2.)
                    g.move_to(0.,4.) g.line_to(0.,-6.) g.stroke(ink,2.)
                    g.move_to(-5.,-1.) g.line_to(0.,-6.) g.line_to(5.,-1.) g.stroke(ink,2.)
                }
                return g.result + bg.result * (1.0 - g.result.a)
            }
        }
    }
    mod.widgets.MeetFeedItem = MeetPanel {
        subject := MeetTitle{}
        state := MeetStatus{}
        details := MeetNote{}
        View{height: Fit spacing: 8
            copy := MeetButton{width: Fill text: "复制邀请"}
            join_now := MeetPrimary{width: Fill text: "立即加入"}
        }
    }
    mod.widgets.MeetingHubViewBase = #(MeetingHubView::register_widget(vm))
    mod.widgets.MeetingHubView = set_type_default() do mod.widgets.MeetingHubViewBase {
        width: Fill height: Fill flow: Down
        content_scroll := ScrollYView {
            width: Fill height: Fill flow: Down padding: 16 spacing: 18
            MeetTitle{text: "会议" draw_text +: {text_style +: {font_size: 21}}}
            columns := View {
                width: Fill height: Fit spacing: 18
                launch := View {
                    width: Fill height: Fit flow: Down spacing: 12
                    View{height: Fit spacing: 10
                        quick := ActionCard{text: "快速会议"}
                        join := ActionCard{text: "加入会议" draw_bg +: {glyph: 1.0}}
                    }
                    View{height: Fit spacing: 10
                        schedule := ActionCard{text: "预定会议" draw_bg +: {glyph: 2.0}}
                        share := ActionCard{text: "共享屏幕" draw_bg +: {glyph: 3.0}}
                    }
                    use_pmi := Toggle{text: "使用个人固定会议号 (PMI 9XX-XXX-XXX)"}
                    sheet := MeetPanel {
                        visible: false
                        heading := MeetTitle{text: "加入会议"}
                        join_fields := View {height: Fit flow: Down spacing: 8
                            hint := View {visible: false height: Fit align: Align{y: 0.5}
                                notice := MeetNote{}
                                fill_code := MeetButton{text: "一键填入"}
                            }
                            code := MeetInput{empty_text: "会议号  XXX-XXX-XXX" input_mode: mod.ime.InputMode.Tel}
                            pass := MeetInput{empty_text: "6 位入会密码（可选）" is_password: true input_mode: mod.ime.InputMode.Numeric}
                        }
                        schedule_fields := View {visible: false height: Fit flow: Down spacing: 8
                            subject := MeetInput{empty_text: "会议主题"}
                            MeetNote{text: "几分钟后开始  /  会议时长（分钟）"}
                            View{height: Fit spacing: 8
                                start := MeetInput{text: "15" is_numeric_only: true}
                                duration := MeetInput{text: "60" is_numeric_only: true}
                            }
                            schedule_pass := MeetInput{empty_text: "设置 6 位入会密码" is_password: true input_mode: mod.ime.InputMode.Numeric}
                            policy := MeetNote{text: "凭正确密码直接入会"}
                            waiting := Toggle{text: "开启等候室"}
                            matrix := Toggle{text: "分享至指定 Matrix 聊天室"}
                        }
                        feedback := MeetNote{text: "请输入 9 位会议号"}
                        View{height: Fit spacing: 8
                            cancel := MeetButton{width: Fill text: "取消"}
                            submit := MeetPrimary{width: Fill text: "下一步"}
                        }
                    }
                }
                agenda := View {
                    width: Fill height: Fit flow: Down spacing: 12
                    MeetTitle{text: "会议日程"}
                    empty := MeetNote{text: "暂无进行中或已预定的会议"}
                    feed := View {height: Fit flow: Down spacing: 10}
                    MeetPanel{
                        MeetNote{text: "个人固定会议号"}
                        View{height: Fit align: Align{y: 0.5}
                            personal := MeetTitle{text: "尚未分配"}
                            copy_pmi := MeetButton{text: "复制 PMI" visible: false}
                        }
                        server := MeetNote{text: "meet.hagency.org"}
                    }
                }
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Default)]
enum Sheet {
    #[default]
    Closed,
    Join,
    Share,
    Schedule,
}

#[derive(Script, ScriptHook, Widget)]
pub struct MeetingHubView {
    #[source]
    source: ScriptObjectRef,
    #[deref]
    view: View,
    #[rust]
    sheet: Sheet,
    #[rust]
    hint: ParsedInviteClipboard,
    #[rust]
    token: Option<String>,
    #[rust]
    pmi: Option<MeetingCode>,
    #[rust]
    feed: Vec<(MeetingInfo, WidgetRef)>,
    #[rust]
    matrix_room: Option<String>,
}

fn valid_pass(pass: &str) -> bool {
    pass.len() == 6 && pass.bytes().all(|c| c.is_ascii_digit())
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

// The Wave 0 protocol only exports the DTO. The block-local protocol import
// below takes precedence as soon as Wave 1 exports its complete parser.
#[allow(dead_code)]
fn parse_invite_from_text(text: &str) -> ParsedInviteClipboard {
    let mut hint = ParsedInviteClipboard::default();
    for word in text.split_whitespace() {
        let raw = word
            .strip_prefix("https://meet.hagency.org/j/")
            .or_else(|| word.strip_prefix("hagency://meet/"))
            .unwrap_or(word);
        let (code, token) = raw.split_once("?pwd=").unwrap_or((raw, ""));
        if code.chars().all(|c| c.is_ascii_digit() || c == '-') {
            if let Ok(code) = MeetingCode::parse(code) {
                hint.meeting_code = Some(code);
                hint.pwd_token = (!token.is_empty()).then(|| token.to_owned());
                break;
            }
        }
    }
    if let Some((_, pass)) = text.split_once("密码") {
        let pass = pass
            .trim_start_matches([':', '：', ' '])
            .split_whitespace()
            .next()
            .unwrap_or("");
        if valid_pass(pass) {
            hint.passcode = Some(pass.to_owned())
        }
    }
    hint
}
fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

impl MeetingHubView {
    pub fn set_clipboard_hint(&mut self, cx: &mut Cx, text: &str) {
        // Use hagency_meet_proto::parse_invite_from_text when the protocol exports it.
        use hagency_meet_proto::*;
        let hint: ParsedInviteClipboard = parse_invite_from_text(text);
        self.hint = hint;
        self.widget(cx, ids!(hint))
            .set_visible(cx, self.hint.meeting_code.is_some());
        if let Some(code) = &self.hint.meeting_code {
            self.widget(cx, ids!(notice))
                .set_text(cx, &format!("检测到会议 {}", code.formatted()));
        }
    }
    pub fn set_personal_meeting_id(&mut self, cx: &mut Cx, code: Option<MeetingCode>) {
        self.pmi = code.filter(MeetingCode::is_pmi);
        let label = self.pmi.as_ref().map(MeetingCode::formatted);
        self.widget(cx, ids!(personal))
            .set_text(cx, label.as_deref().unwrap_or("尚未分配"));
        self.redraw(cx);
        self.widget(cx, ids!(copy_pmi))
            .set_visible(cx, label.is_some());
        self.widget(cx, ids!(use_pmi)).set_text(
            cx,
            &format!(
                "使用个人固定会议号 (PMI {})",
                label.as_deref().unwrap_or("9XX-XXX-XXX")
            ),
        );
    }
    /// Set the optional chat context. A changed destination requires a fresh
    /// opt-in, so switching rooms never reuses a previous share decision.
    pub fn set_matrix_room(&mut self, cx: &mut Cx, target: Option<(&str, &str)>) {
        let id = target.map(|(id, _)| id.to_string());
        if id != self.matrix_room {
            self.check_box(cx, ids!(matrix))
                .set_active(cx, false, Animate::No);
        }
        self.matrix_room = id;
        let title = target.map_or_else(
            || "分享至指定 Matrix 聊天室".to_owned(),
            |(_, name)| format!("分享至 {name}"),
        );
        self.widget(cx, ids!(matrix)).set_text(cx, &title);
    }
    pub fn set_server_url(&mut self, cx: &mut Cx, url: &str) {
        self.widget(cx, ids!(server)).set_text(cx, url);
    }
    pub fn set_meetings(&mut self, cx: &mut Cx, mut meetings: Vec<MeetingInfo>) {
        meetings.retain(|m| m.status != MeetingStatus::Ended);
        meetings.sort_by_key(|m| (m.status != MeetingStatus::Live, m.scheduled_start_ms));
        self.widget(cx, ids!(empty))
            .set_visible(cx, meetings.is_empty());
        self.feed.clear();
        for m in meetings {
            let row = cx.with_vm(|vm| {
                let value = script_eval!(vm,{use mod.widgets.* MeetFeedItem{}});
                WidgetRef::script_from_value(vm, value)
            });
            row.widget(cx, ids!(subject)).set_text(cx, &m.title);
            status(cx, &row, m.status, m.participant_count);
            let mut details = m.formatted_code.clone();
            if m.status == MeetingStatus::Scheduled {
                row.widget(cx, ids!(join_now)).set_text(cx, "加入");
                if let Some(ms) = m.scheduled_start_ms {
                    details.push_str(&format!(
                        " · {} 分钟后开始",
                        ((ms.saturating_sub(now_ms())) / 60000).max(0)
                    ));
                }
            }
            row.widget(cx, ids!(details)).set_text(cx, &details);
            self.feed.push((m, row));
        }
        replace_rows(
            cx,
            self.view(cx, ids!(feed)),
            self.feed.iter().map(|(_, row)| row.clone()).collect(),
        );
    }
    fn show(&mut self, cx: &mut Cx, sheet: Sheet) {
        self.sheet = sheet;
        let schedule = sheet == Sheet::Schedule;
        self.widget(cx, ids!(sheet))
            .set_visible(cx, sheet != Sheet::Closed);
        self.widget(cx, ids!(schedule_fields))
            .set_visible(cx, schedule);
        self.widget(cx, ids!(join_fields))
            .set_visible(cx, !schedule);
        self.widget(cx, ids!(heading)).set_text(
            cx,
            match sheet {
                Sheet::Share => "共享屏幕",
                Sheet::Schedule => "预定会议",
                _ => "加入会议",
            },
        );
        self.widget(cx, ids!(submit))
            .set_text(cx, if schedule { "预定" } else { "下一步" });
        if sheet == Sheet::Closed {
            self.token = None;
            self.check_box(cx, ids!(matrix))
                .set_active(cx, false, Animate::No);
            for field in [id!(code), id!(pass), id!(schedule_pass)] {
                self.widget(cx, &[field]).set_text(cx, "");
            }
        }
        self.validate(cx);
        self.redraw(cx);
    }
    fn validate(&self, cx: &mut Cx) -> Option<MeetUiAction> {
        let field = |key| self.widget(cx, &[key]).text();
        let (message, action) = if self.sheet == Sheet::Schedule {
            let title = self.widget(cx, ids!(schedule_fields.subject)).text();
            let pass = field(id!(schedule_pass));
            let start = field(id!(start)).parse::<u32>().ok();
            let duration = field(id!(duration)).parse::<u32>().ok();
            let share_to_matrix = self.check_box(cx, ids!(matrix)).active(cx);
            let policy = if self.check_box(cx, ids!(waiting)).active(cx) {
                GuestJoinPolicy::WaitingRoom
            } else {
                GuestJoinPolicy::PasscodeDirect
            };
            if title.trim().is_empty() {
                ("请输入会议主题", None)
            } else if !valid_pass(&pass) {
                ("请设置 6 位数字密码", None)
            } else if let (Some(delay), Some(minutes @ 1..)) = (start, duration) {
                (
                    "可以预定",
                    Some(MeetUiAction::Schedule {
                        title: title.trim().into(),
                        start_ms: now_ms() + i64::from(delay) * 60000,
                        duration_minutes: minutes,
                        passcode: pass,
                        policy,
                        share_to_matrix,
                        matrix_room_id: if share_to_matrix {
                            self.matrix_room.clone()
                        } else {
                            None
                        },
                    }),
                )
            } else {
                ("请输入有效开始时间和时长", None)
            }
        } else {
            let raw = field(id!(code));
            let pass = field(id!(pass));
            if !pass.is_empty() && !valid_pass(&pass) {
                ("密码应为 6 位数字", None)
            } else if let Ok(code) = MeetingCode::parse(&raw) {
                (
                    "会议号校验通过",
                    Some(MeetUiAction::OpenPreJoin {
                        meeting_code: Some(code.digits().to_owned()),
                        passcode: (!pass.is_empty()).then_some(pass),
                        pwd_token: self.token.clone(),
                        with_video: false,
                        share_screen_immediately: self.sheet == Sheet::Share,
                    }),
                )
            } else if raw.len() < 11 {
                ("请输入 9 位会议号", None)
            } else {
                ("会议号校验失败，请核对", None)
            }
        };
        self.widget(cx, ids!(feedback)).set_text(cx, message);
        self.button(cx, ids!(submit))
            .set_enabled(cx, action.is_some());
        action
    }
    fn actions(&mut self, cx: &mut Cx, a: &Actions) {
        for (meeting, row) in &self.feed {
            if row.button(cx, ids!(join_now)).clicked(a) {
                cx.action(MeetUiAction::EnterActiveMeeting(meeting.clone()));
                return;
            }
            if row.button(cx, ids!(copy)).clicked(a) {
                copy_invite(cx, meeting);
                return;
            }
        }
        if self.button(cx, ids!(copy_pmi)).clicked(a) {
            if let Some(pmi) = &self.pmi {
                cx.copy_to_clipboard(&pmi.formatted());
            }
        }
        if self.button(cx, ids!(quick)).clicked(a) {
            cx.action(MeetUiAction::StartQuickMeeting {
                use_pmi: self.check_box(cx, ids!(use_pmi)).active(cx),
                with_video: false,
            });
        }
        for (id, sheet) in [
            (id!(join), Sheet::Join),
            (id!(share), Sheet::Share),
            (id!(schedule), Sheet::Schedule),
            (id!(cancel), Sheet::Closed),
        ] {
            if self.button(cx, &[id]).clicked(a) {
                self.show(cx, sheet);
                return;
            }
        }
        if self.sheet == Sheet::Closed {
            return;
        }
        let code = self.text_input(cx, ids!(code));
        if self.button(cx, ids!(fill_code)).clicked(a) {
            if let Some(hint) = &self.hint.meeting_code {
                code.set_text(cx, &hint.formatted());
                self.widget(cx, ids!(pass))
                    .set_text(cx, self.hint.passcode.as_deref().unwrap_or(""));
                self.token = self.hint.pwd_token.clone();
            }
        }
        if let Some(raw) = code.changed(a) {
            self.token = None;
            let text = formatted(&raw);
            if text != raw {
                let mut cursor = code.cursor();
                cursor.index = formatted(raw.get(..cursor.index).unwrap_or(&raw)).len();
                code.set_text(cx, &text);
                code.set_cursor(cx, cursor, false);
            }
        }
        if self.text_input(cx, ids!(pass)).changed(a).is_some() {
            self.token = None;
        }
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
        let action = self.validate(cx);
        if self.button(cx, ids!(submit)).clicked(a) {
            if let Some(action) = action {
                cx.action(action);
                self.show(cx, Sheet::Closed);
            }
        }
    }
}

impl Widget for MeetingHubView {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        self.view.handle_event(cx, event, scope);
        match event {
            Event::Actions(a) => self.actions(cx, a),
            Event::WindowGeomChange(_) => self.redraw(cx),
            _ => {}
        }
    }
    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        let wide = cx.peek_walk_turtle(walk).size.x >= WIDE;
        if let Some(mut columns) = self.view(cx, ids!(columns)).borrow_mut() {
            columns.layout.flow = if wide { Flow::right() } else { Flow::Down };
        }
        self.view.draw_walk(cx, scope, walk)
    }
}
