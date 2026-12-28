use crate::{common::*, MeetUiAction};
use hagency_meet_proto::{MeetingCode, MeetingInfo, MeetingStatus, ParsedInviteClipboard};
use makepad_widgets::*;

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*
    // Button owns the description and hover cursor, so the full card shares one hit area.
    let ActionCard = MeetButton {
        width: Fill height: 118 flow: Down padding: Inset{top: 23} spacing: 15
        align: Align{x: 0.5}
        icon_walk: Walk{width: 22 height: 22}
        draw_icon +: {color: #fff}
        draw_description +: {color: #x5A677A text_style +: {font_size: 10}}
        label_walk: Walk{width: 110 height: Fit}
        label_align: Align{x: 0.5}
        draw_text +: {color: #x202B3C text_style: theme.font_bold{font_size: 14}}

        draw_bg +: {
            badge: instance(#x09616F)
            pixel: fn() {
                let s = self.rect_size
                let p = self.pos * s
                let bg = Sdf2d.viewport(p)
                bg.box(0.5,0.5,s.x-1.,s.y-1.,7.)
                bg.fill_keep(#fff.mix(#xF6FAFC,self.hover).mix(#xDDF0F2,self.down))
                bg.stroke(#xDAE3EE.mix(#x09616F,max(self.hover,self.focus)),1.)
                let g = Sdf2d.viewport(p)
                g.box(s.x*0.5-22.,12.,44.,44.,6.)
                g.fill(self.badge)
                return g.result + bg.result * (1.0 - g.result.a)
            }
        }
    }
    let Caption = MeetNote {width: Fit max_lines: 1}
    let HagencyBrandMark = View {
        width: 40 height: 40 show_bg: true
        draw_bg +: {
            pixel: fn() {
                let s = self.rect_size
                let k = min(s.x, s.y) / 40.0
                let g = Sdf2d.viewport(self.pos * s)
                g.box(0., 0., s.x, s.y, 4.0 * k)
                g.fill(#x0A0A0F)
                g.move_to(9.0 * k, 9.0 * k) g.line_to(9.0 * k, 31.0 * k) g.stroke(#x65D5BD, 1.2 * k)
                g.move_to(31.0 * k, 9.0 * k) g.line_to(31.0 * k, 31.0 * k) g.stroke(#x65D5BD, 1.2 * k)
                g.move_to(9.0 * k, 20.0 * k) g.line_to(31.0 * k, 20.0 * k) g.stroke(#x65D5BD, 1.2 * k)
                g.move_to(9.0 * k, 9.0 * k) g.line_to(31.0 * k, 31.0 * k) g.stroke(#x65D5BD, 1.2 * k)
                g.move_to(31.0 * k, 9.0 * k) g.line_to(9.0 * k, 31.0 * k) g.stroke(#x65D5BD, 1.2 * k)
                g.circle(9.0 * k, 9.0 * k, 3.0 * k) g.fill(#x65D5BD)
                g.circle(31.0 * k, 9.0 * k, 3.0 * k) g.fill(#x65D5BD)
                g.circle(9.0 * k, 31.0 * k, 3.0 * k) g.fill(#x65D5BD)
                g.circle(31.0 * k, 31.0 * k, 3.0 * k) g.fill(#x65D5BD)
                g.circle(20.0 * k, 20.0 * k, 4.0 * k)
                g.fill_keep(#x0A0A0F)
                g.stroke(#xFFBD65, 1.5 * k)
                return g.result
            }
        }
    }
    mod.widgets.MeetFeedItem = MeetPanel {
        state := MeetStatus{}
        subject := MeetTitle{draw_text +: {text_style +: {font_size: 15.5}}}
        details := MeetNote{draw_text +: {text_style: theme.font_code{font_size: 12}}}
        View{height: Fit spacing: 8 align: Align{x: 1.}
            copy := MeetButton{width: 96 height: 36 text: "复制邀请"}
            join_now := MeetPrimary{width: 108 height: 36 text: "立即加入"}
        }
    }
    mod.widgets.MeetingHubViewBase = #(MeetingHubView::register_widget(vm))
    mod.widgets.MeetingHubView = set_type_default() do mod.widgets.MeetingHubViewBase {
        width: Fill height: Fill show_bg: true
        draw_bg +: {pixel: fn(){return #xEEF2F7}}
        content_scroll := ScrollYView {
            width: Fill height: Fill flow: Down align: Align{x: 0.5}
            content := View {
                width: Fill height: Fit flow: Down padding: 16 spacing: 24
                top_bar := View{height: Fit align: Align{y: 0.5} spacing: 12
                    HagencyBrandMark{}
                    View{width: Fill height: Fit flow: Down spacing: 4
                        MeetTitle{text: "会议" draw_text +: {text_style +: {font_size: 22}}}
                        MeetNote{text: "高清低延迟音视频协作"}
                    }
                    server_badge := RoundedView{
                        width: Fit height: 30 padding: Inset{left: 12 right: 12} spacing: 7 align: Align{y: 0.5}
                        draw_bg +: {color: #xE4F3F5 border_color: #xC8E2E6 border_size: 1 border_radius: 7.5}
                        RoundedView{width: 7 height: 7 draw_bg +: {color: #x10B981 border_radius: 2.0}}
                        server := Caption{text: "meeting.hagency.org" text_overflow: TextOverflow.Ellipsis draw_text +: {color: #x09616F}}
                    }
                }
                columns := View {
                    width: Fill height: Fit spacing: 24
                    launch := View {
                        width: Fill height: Fit flow: Down spacing: 14
                        View{height: Fit spacing: 14
                            quick := ActionCard{text: "快速会议" description: "即刻开启多人会议" draw_icon.svg: MeetGlyph.video}
                            join := ActionCard{text: "加入会议" description: "输入 9 位会议号入会" draw_icon.svg: MeetGlyph.square_plus draw_bg +: {badge: #x1E5AA8}}
                        }
                        View{height: Fit spacing: 14
                            schedule := ActionCard{text: "预定会议" description: "安排时间与入会密码" draw_icon.svg: MeetGlyph.calendar_plus draw_bg +: {badge: #x5746AF}}
                            share := ActionCard{text: "共享屏幕" description: "快速投屏至会议室" draw_icon.svg: MeetGlyph.monitor_up draw_bg +: {badge: #x0E7460}}
                        }
                        pmi_card := MeetPanel{
                            View{height: Fit align: Align{y: 0.5}
                                View{height: Fit flow: Down spacing: 6
                                    MeetNote{text: "个人固定会议号"}
                                    personal := MeetTitle{text: "尚未分配"}
                                }
                                copy_pmi := MeetButton{width: Fit height: 34 text: "复制 PMI" visible: false}
                            }
                            SolidView{width: Fill height: 1 draw_bg +: {color: #xDCE3EC}}
                            use_pmi := MeetToggle{text: "快速会议使用个人固定会议号"}
                        }
                    }
                    agenda := View {
                        width: Fill height: Fit flow: Down spacing: 14
                        MeetTitle{text: "进行中与待办会议"}
                        empty_card := MeetPanel {
                            height: 226 align: Center spacing: 12
                            RoundedView{width: 52 height: 52 align: Center
                                draw_bg +: {color: #xEEF3F8 border_radius: 7.0}
                                Icon{icon_walk: Walk{width: 24 height: 24} draw_icon +: {svg: MeetGlyph.calendar color: #x64748B}}
                            }
                            empty := MeetTitle{width: Fit text: "暂无进行中或预定的会议" draw_text +: {text_style +: {font_size: 12}}}
                            suggestion := MeetNote{width: Fit text: "点击左侧「快速会议」或「加入会议」开始"}
                        }
                        feed := View {height: Fit flow: Down spacing: 12}
                    }
                }
            }
        }
    }
}

#[derive(Script, ScriptHook, Widget)]
pub struct MeetingHubView {
    #[source]
    source: ScriptObjectRef,
    #[deref]
    view: View,
    #[rust]
    hint: ParsedInviteClipboard,
    #[rust]
    pmi: Option<MeetingCode>,
    #[rust]
    feed: Vec<(MeetingInfo, WidgetRef)>,
    #[rust]
    matrix_room: Option<String>,
    #[rust]
    busy: Option<String>,
}

pub(crate) fn now_ms() -> i64 {
    // Makepad supplies Unix seconds on native and through Date.now on web.
    (Cx::time_now() * 1000.) as i64
}

impl MeetingHubView {
    // Compatibility for hosts that collect context before opening a window.
    pub fn set_clipboard_hint(&mut self, _cx: &mut Cx, text: &str) {
        self.hint = hagency_meet_proto::parse_invite_from_text(text);
    }
    pub fn clipboard_hint(&self) -> &ParsedInviteClipboard {
        &self.hint
    }
    pub fn set_matrix_room(&mut self, _cx: &mut Cx, target: Option<(&str, &str)>) {
        self.matrix_room = target.map(|(id, _)| id.to_owned());
    }
    pub fn matrix_room_id(&self) -> Option<&str> {
        self.matrix_room.as_deref()
    }
    pub fn set_personal_meeting_id(&mut self, cx: &mut Cx, code: Option<MeetingCode>) {
        self.pmi = code.filter(MeetingCode::is_pmi);
        let label = self.pmi.as_ref().map(MeetingCode::formatted);
        self.widget(cx, ids!(personal))
            .set_text(cx, label.as_deref().unwrap_or("尚未分配"));
        self.redraw(cx);
        self.widget(cx, ids!(copy_pmi))
            .set_visible(cx, label.is_some());
    }
    pub fn set_server_url(&mut self, cx: &mut Cx, url: &str) {
        self.widget(cx, ids!(server)).set_text(cx, url);
    }
    /// Use "quick" or the agenda meeting code. Pass None on completion or failure.
    pub fn set_busy_action(&mut self, cx: &mut Cx, action: Option<&str>) {
        self.busy = action
            .map(|id| id.trim().replace('-', ""))
            .filter(|id| !id.is_empty());
        self.refresh_busy(cx);
    }
    fn refresh_busy(&mut self, cx: &mut Cx) {
        let quick = self.busy.as_deref() == Some("quick");
        self.widget(cx, ids!(quick)).set_text(
            cx,
            if quick {
                "正在创建…"
            } else {
                "快速会议"
            },
        );
        self.button(cx, ids!(quick)).set_enabled(cx, !quick);
        for (meeting, row) in &self.feed {
            let joining = self.busy.as_ref() == Some(&meeting.meeting_code);
            row.widget(cx, ids!(join_now)).set_text(
                cx,
                if joining {
                    "正在入会…"
                } else if meeting.status == MeetingStatus::Scheduled {
                    "加入"
                } else {
                    "立即加入"
                },
            );
            row.button(cx, ids!(join_now)).set_enabled(cx, !joining);
        }
        self.redraw(cx);
    }
    pub fn set_meetings(&mut self, cx: &mut Cx, mut meetings: Vec<MeetingInfo>) {
        meetings.retain(|m| m.status != MeetingStatus::Ended);
        meetings.sort_by_key(|m| (m.status != MeetingStatus::Live, m.scheduled_start_ms));
        self.widget(cx, ids!(empty_card))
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
        self.refresh_busy(cx);
        replace_rows(
            cx,
            self.view(cx, ids!(feed)),
            self.feed.iter().map(|(_, row)| row.clone()).collect(),
        );
    }
    fn actions(&mut self, cx: &mut Cx, a: &Actions) {
        for (meeting, row) in &self.feed {
            if row.button(cx, ids!(join_now)).clicked(a)
                && self.busy.as_ref() != Some(&meeting.meeting_code)
            {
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
        if self.button(cx, ids!(quick)).clicked(a) && self.busy.as_deref() != Some("quick") {
            cx.action(MeetUiAction::StartQuickMeeting {
                use_pmi: self.check_box(cx, ids!(use_pmi)).active(cx),
                with_video: false,
            });
        } else if self.button(cx, ids!(schedule)).clicked(a) {
            cx.action(MeetUiAction::ScheduleMeetingRequested);
        } else {
            let share_screen_immediately = self.button(cx, ids!(share)).clicked(a);
            if share_screen_immediately || self.button(cx, ids!(join)).clicked(a) {
                cx.action(MeetUiAction::OpenJoinDialog {
                    share_screen_immediately,
                });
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
        let width = cx.peek_walk_turtle(walk).size.x.min(1180.);
        let wide = width >= WIDE;
        let stack_header = is_mobile_width(width) && width < 440.;
        if let Some(mut content) = self.view(cx, ids!(content)).borrow_mut() {
            content.walk.width = Size::Fixed(width);
            let pad = if wide { 28. } else { 16. };
            content.layout.padding = Inset {
                left: pad,
                right: pad,
                top: pad,
                bottom: pad,
            };
        }
        if let Some(mut top) = self.view(cx, ids!(top_bar)).borrow_mut() {
            top.layout.flow = if stack_header {
                Flow::Down
            } else {
                Flow::right()
            };
        }
        if let Some(mut badge) = self.view(cx, ids!(server_badge)).borrow_mut() {
            badge.walk.max_width = Some(FitBound::Abs(if stack_header {
                width - 32.
            } else {
                width * 0.48
            }));
        }
        if let Some(mut left) = self.view(cx, ids!(launch)).borrow_mut() {
            left.walk.width = if wide {
                Size::Fixed(396.)
            } else {
                Size::fill()
            };
        }
        self.widget(cx, ids!(suggestion)).set_text(
            cx,
            if wide {
                "点击左侧「快速会议」或「加入会议」开始"
            } else {
                "点击上方「快速会议」或「加入会议」开始"
            },
        );
        if let Some(mut columns) = self.view(cx, ids!(columns)).borrow_mut() {
            columns.layout.flow = if wide { Flow::right() } else { Flow::Down };
        }
        self.view.draw_walk(cx, scope, walk)
    }
}
