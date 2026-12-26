use crate::{
    common::{is_mobile_width, status},
    MeetUiAction,
};
use hagency_meet_proto::{
    MatrixMeetingInviteContent, MatrixMeetingStateContent, MeetingCode, MeetingStatus,
};
use makepad_widgets::*;

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*
    mod.widgets.TimelineMeetingCardBase = #(TimelineMeetingCard::register_widget(vm))
    mod.widgets.TimelineMeetingCard = set_type_default() do mod.widgets.TimelineMeetingCardBase {
        width: Fill height: Fit
        card := MeetPanel {
            padding: 14
            View{height: Fit spacing: 7 align: Align{y: 0.5}
                RoundedView{width: 28 height: 28 align: Center
                    draw_bg +: {color: #xDDF0F2 border_radius: 3.0}
                    Icon{icon_walk: Walk{width: 18 height: 18} draw_icon +: {svg: MeetGlyph.video color: #x09616F}}
                }
                MeetNote{text: "Hagency 视频会议" max_lines: 2}
                state := MeetStatus{}
            }
            subject := MeetTitle{text: "会议邀请" max_lines: 2 flow: Flow.Right{wrap: true} draw_text +: {text_style +: {font_size: 14.5}}}
            RoundedView{height: Fit flow: Down spacing: 5 padding: 10
                draw_bg +: {color: #xF4F7FB border_radius: 3.0}
                View{height: Fit align: Align{y: 0.5}
                    MeetNote{width: Fit text: "会议号：" draw_text +: {color: #x202B3C}}
                    number := MeetTitle{draw_text +: {text_style: theme.font_code{font_size: 12}}}
                }
                passcode_row := View{visible: false height: Fit align: Align{y: 0.5}
                    MeetNote{width: Fit text: "会议密码：" draw_text +: {color: #x202B3C}}
                    passcode_value := MeetTitle{draw_text +: {text_style: theme.font_code{font_size: 12}}}
                }
            }
            View{height: 34 spacing: 8
                copy := MeetButton{width: 96 height: 34 text: "复制信息" visible: false}
                join := MeetPrimary{width: Fill height: 34 text: "立即加入" visible: false}
            }
        }
    }
}
#[derive(Script, ScriptHook, Widget)]
pub struct TimelineMeetingCard {
    #[source]
    source: ScriptObjectRef,
    #[deref]
    view: View,
    #[rust]
    code: Option<MeetingCode>,
    #[rust]
    meeting_id: Option<String>,
    #[rust]
    token: Option<String>,
    #[rust]
    passcode: Option<String>,
    #[rust]
    status: MeetingStatus,
    #[rust]
    joining: bool,
}
impl TimelineMeetingCard {
    pub fn set_joining(&mut self, cx: &mut Cx, joining: bool) {
        self.joining = joining;
        self.widget(cx, ids!(join)).set_text(
            cx,
            if joining {
                "正在加入…"
            } else {
                "立即加入"
            },
        );
        self.button(cx, ids!(join)).set_enabled(cx, !joining);
        self.redraw(cx);
    }
    pub fn meeting_code(&self) -> Option<&MeetingCode> {
        self.code.as_ref()
    }
    pub fn set_live_status(
        &mut self,
        cx: &mut Cx,
        status: MeetingStatus,
        participant_count: usize,
    ) {
        self.update(cx, status, participant_count);
    }
    pub fn set_known_passcode(&mut self, cx: &mut Cx, passcode: Option<&str>) {
        let passcode = passcode.filter(|p| !p.is_empty());
        if self.passcode.as_deref() == passcode {
            return;
        }
        self.passcode = passcode.map(str::to_owned);
        self.widget(cx, ids!(passcode_row))
            .set_visible(cx, passcode.is_some());
        self.widget(cx, ids!(passcode_value))
            .set_text(cx, passcode.unwrap_or_default());
        self.redraw(cx);
    }
    pub fn set_invite(&mut self, cx: &mut Cx, invite: &MatrixMeetingInviteContent) {
        let code = MeetingCode::parse(&invite.meeting_code).ok();
        let same = self.meeting_id.as_ref() == Some(&invite.meeting_id) && self.code == code;
        self.meeting_id = Some(invite.meeting_id.clone());
        self.code = code;
        self.token = invite.pwd_token.clone();
        self.widget(cx, ids!(subject)).set_text(cx, &invite.title);
        self.set_known_passcode(cx, invite.passcode.as_deref());
        self.widget(cx, ids!(number)).set_text(
            cx,
            &self
                .code
                .as_ref()
                .map(MeetingCode::formatted)
                .unwrap_or_else(|| "会议号无效".to_owned()),
        );
        self.widget(cx, ids!(copy))
            .set_visible(cx, self.code.is_some());
        // Rebinding the same Matrix event during list recycling must not
        // overwrite a later state event (especially one ending the meeting).
        if same {
            return;
        }
        self.update(
            cx,
            if invite.scheduled_start_ts.is_some() {
                MeetingStatus::Scheduled
            } else {
                MeetingStatus::Live
            },
            0,
        );
    }
    /// Ignore state events for other meetings in the same Matrix room.
    pub fn set_state(&mut self, cx: &mut Cx, state: &MatrixMeetingStateContent) -> bool {
        if self.code.is_none() || self.code != MeetingCode::parse(&state.meeting_code).ok() {
            return false;
        }
        self.update(cx, state.status, state.participant_count);
        true
    }
    fn update(&mut self, cx: &mut Cx, state: MeetingStatus, count: usize) {
        self.set_joining(cx, false);
        self.status = state;
        let row = self.widget(cx, ids!(state));
        status(cx, &row, state, count);
        self.widget(cx, ids!(join))
            .set_visible(cx, self.code.is_some() && state != MeetingStatus::Ended);
        self.redraw(cx);
    }
}
impl Widget for TimelineMeetingCard {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        self.view.handle_event(cx, event, scope);
        let (Some(code), Event::Actions(a)) = (&self.code, event) else {
            return;
        };
        if self.button(cx, ids!(copy)).clicked(a) {
            let text = match &self.passcode {
                Some(pin) => format!("会议号：{}\n会议密码：{pin}", code.formatted()),
                None => code.formatted(),
            };
            cx.copy_to_clipboard(&text);
        }
        if !self.joining
            && self.status != MeetingStatus::Ended
            && self.button(cx, ids!(join)).clicked(a)
        {
            cx.action(MeetUiAction::JoinFromTimelineCard {
                meeting_code: code.digits().into(),
                passcode: self.passcode.clone(),
                pwd_token: self.token.clone(),
            });
        }
    }
    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, mut walk: Walk) -> DrawStep {
        let width = cx.peek_walk_turtle(walk).size.x;
        if width >= 440. {
            walk.width = Size::Fixed(376.);
        }
        if let Some(mut panel) = self.view(cx, ids!(card)).borrow_mut() {
            let pad = if is_mobile_width(width) && width < 360. {
                10.
            } else {
                14.
            };
            panel.layout.padding = Inset {
                left: pad,
                right: pad,
                top: pad,
                bottom: pad,
            };
        }
        self.view.draw_walk(cx, scope, walk)
    }
}
