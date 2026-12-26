use crate::{common::status, MeetUiAction};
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
        MeetPanel {
            subject := MeetTitle{text: "会议邀请"}
            host := MeetNote{}
            state := MeetStatus{}
            View{height: Fit align: Align{y: 0.5}
                number := MeetTitle{}
                copy := MeetButton{text: "复制会议号" visible: false}
            }
            join := MeetPrimary{width: Fill text: "立即加入" visible: false}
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
    status: MeetingStatus,
}
impl TimelineMeetingCard {
    pub fn set_invite(&mut self, cx: &mut Cx, invite: &MatrixMeetingInviteContent) {
        let code = MeetingCode::parse(&invite.meeting_code).ok();
        let same = self.meeting_id.as_ref() == Some(&invite.meeting_id) && self.code == code;
        self.meeting_id = Some(invite.meeting_id.clone());
        self.code = code;
        self.token = invite.pwd_token.clone();
        self.widget(cx, ids!(subject)).set_text(cx, &invite.title);
        self.widget(cx, ids!(host))
            .set_text(cx, &format!("主持人 · {}", invite.host_display_name));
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
            cx.copy_to_clipboard(&code.formatted());
        }
        if self.status != MeetingStatus::Ended && self.button(cx, ids!(join)).clicked(a) {
            cx.action(MeetUiAction::OpenPreJoin {
                meeting_code: Some(code.digits().into()),
                passcode: None,
                pwd_token: self.token.clone(),
                with_video: false,
                share_screen_immediately: false,
            });
        }
    }
    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        self.view.draw_walk(cx, scope, walk)
    }
}
