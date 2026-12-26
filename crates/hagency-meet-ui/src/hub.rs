use crate::{common::*, MeetUiAction};
use hagency_meet_proto::{MeetingCode, MeetingInfo, MeetingStatus, ParsedInviteClipboard};
use makepad_widgets::*;
use std::time::{SystemTime, UNIX_EPOCH};

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*
    // Button owns the description and hover cursor, so the full card shares one hit area.
    let ActionCard = MeetButton {
        width: Fill height: 118 padding: Inset{top: 54}
        draw_description +: {color: #x5A677A text_style +: {font_size: 10}}
        label_walk: Walk{width: 110 height: Fit}
        label_align: Align{x: 0.5}
        draw_text +: {color: #x202B3C text_style: theme.font_bold{font_size: 14}}

        draw_bg +: {
            glyph: instance(0.0)
            badge: instance(#x09616F)
            pixel: fn() {
                let s = self.rect_size
                let p = self.pos * s
                let bg = Sdf2d.viewport(p)
                bg.box(0.5,0.5,s.x-1.,s.y-1.,4.)
                bg.fill_keep(#fff.mix(#xDDF0F2,self.down))
                bg.stroke(#xC9D3E0.mix(#x09616F,max(self.hover,self.focus)),1.)
                let g = Sdf2d.viewport(p - vec2(s.x * 0.5,36.))
                g.box(-22.,-22.,44.,44.,4.)
                g.fill(self.badge)
                let ink = #fff
                if self.glyph < 0.5 {
                    g.box(-15.,-9.,19.,18.,4.)
                    g.stroke(ink,2.)
                    g.move_to(4.,-3.) g.line_to(14.,-9.) g.line_to(14.,9.) g.line_to(4.,3.)
                    g.stroke(ink,2.)
                } else if self.glyph < 1.5 {
                    g.box(-12.,-12.,24.,24.,2.) g.stroke(ink,2.)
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
    let Caption = MeetNote {width: Fit max_lines: 1}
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
                top_bar := View{height: Fit align: Align{y: 0.5} spacing: 8
                    View{width: Fill height: Fit flow: Down spacing: 5
                        MeetTitle{text: "会议" draw_text +: {text_style +: {font_size: 22}}}
                        MeetNote{text: "高清低延迟音视频协作"}
                    }
                    server_badge := RoundedView{
                        width: Fit height: 30 padding: Inset{left: 12 right: 12} spacing: 7 align: Align{y: 0.5}
                        draw_bg +: {color: #xDDF0F2 border_color: #xC9D3E0 border_size: 1 border_radius: 2.0}
                        RoundedView{width: 7 height: 7 draw_bg +: {color: #x10B981 border_radius: 1.75}}
                        server := Caption{text: "meet.hagency.org" text_overflow: TextOverflow.Ellipsis draw_text +: {color: #x09616F}}
                    }
                }
                columns := View {
                    width: Fill height: Fit spacing: 24
                    launch := View {
                        width: Fill height: Fit flow: Down spacing: 14
                        View{height: Fit spacing: 14
                            quick := ActionCard{text: "快速会议" description: "即刻开启多人会议"}
                            join := ActionCard{text: "加入会议" description: "输入 9 位会议号入会" draw_bg +: {glyph: 1.0 badge: #x1E5AA8}}
                        }
                        View{height: Fit spacing: 14
                            schedule := ActionCard{text: "预定会议" description: "安排时间与入会密码" draw_bg +: {glyph: 2.0 badge: #x5746AF}}
                            share := ActionCard{text: "共享屏幕" description: "快速投屏至会议室" draw_bg +: {glyph: 3.0 badge: #x0E7460}}
                        }
                        MeetPanel{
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
                            View{
                                width: 56 height: 56 show_bg: true
                                draw_bg +: {
                                    pixel: fn(){
                                        let g = Sdf2d.viewport(self.pos*self.rect_size)
                                        g.box(0.,0.,56.,56.,4.) g.fill(#xEEF2F7)
                                        g.box(16.,18.,24.,22.,5.) g.stroke(#x5A677A,2.)
                                        g.move_to(16.,25.) g.line_to(40.,25.) g.stroke(#x5A677A,2.)
                                        g.move_to(22.,15.) g.line_to(22.,21.) g.stroke(#x5A677A,2.)
                                        g.move_to(34.,15.) g.line_to(34.,21.) g.stroke(#x5A677A,2.)
                                        g.circle(23.,32.,2.) g.fill(#x09616F)
                                        return g.result
                                    }
                                }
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
}

pub(crate) fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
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
