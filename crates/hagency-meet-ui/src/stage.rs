use crate::{board::MeetBoard, common::*, video::tile, FrameError, MeetUiAction, VideoTexture};
use hagency_meet_proto::{HostControlCommand as Command, MeetingInfo, ParticipantSummary};
use hagency_rtc::{AudioOutputRoute, DecodedVideoFrame};
use makepad_widgets::*;
use std::{
    collections::{HashMap, VecDeque},
    time::Instant,
};

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*
    let Key = MeetButton{width: Fill padding: 0}
    mod.widgets.MeetControlRow = View {
        height: Fit spacing: 4 align: Align{y: 0.5}
        person := Label{width: Fill}
        first := MeetButton{text: "静音" width: 52}
        second := MeetButton{text: "移出" width: 52}
    }
    mod.widgets.MeetingStageViewBase = #(MeetingStageView::register_widget(vm))
    mod.widgets.MeetingStageView = set_type_default() do mod.widgets.MeetingStageViewBase {
        width: Fill height: Fill flow: Down padding: 8 spacing: 6
        header := View{
            width: Fill height: Fit spacing: 4
            info := View{
                width: Fill height: 48 spacing: 6 align: Align{y: 0.5}
                shield := View{
                    width: 26 height: 34 show_bg: true visible: false
                    draw_bg +: {
                        pixel: fn() {
                            let g = Sdf2d.viewport(self.pos * self.rect_size)
                            g.move_to(13.,4.) g.line_to(23.,8.) g.line_to(23.,18.)
                            g.line_to(19.,25.) g.line_to(13.,29.) g.line_to(7.,25.)
                            g.line_to(3.,18.) g.line_to(3.,8.) g.close_path()
                            g.fill(#x0F766E)
                            g.move_to(8.,16.) g.line_to(12.,20.) g.line_to(18.,13.) g.stroke(#fff,2.)
                            return g.result
                        }
                    }
                }
                View {width: Fill height: Fit flow: Down spacing: 2
                    subject := MeetTitle{text: "会议"}
                    code := MeetNote{text: "连接中"}
                }
                clock := Label{text: "00:00"}
                copy := MeetButton{text: "复制邀请"}
            }
            tools := View {
                width: Fill height: 48 spacing: 4
                mode := Key{text: "宫格"}
                route := Key{text: "扬声器"}
                flip := Key{text: "翻转镜头"}
                mini := Key{text: "小窗"}
            }
        }
        center := View{
            width: Fill height: Fill spacing: 6
            canvas := View {
                width: Fill height: Fill flow: Down
                empty_stage := View{width: Fill height: Fill align: Center
                    Label{text: "等待成员加入"}
                }
                board := MeetBoard{}
                pager := View{visible: false height: Fit align: Center spacing: 12
                    previous := MeetButton{text: "上一页"}
                    page := Label{text: "1 / 1"}
                    next := MeetButton{text: "下一页"}
                }
            }
            drawer := MeetPanel{
                visible: false height: Fill width: 290 padding: 10
                View{height: Fit align: Align{y: 0.5}
                    panel_title := MeetTitle{text: "参会成员与会控"}
                    close_panel := MeetButton{text: "收起"}
                }
                members_panel := View{
                    width: Fill height: Fill flow: Down spacing: 6
                    host_controls := View{height: Fit spacing: 4 visible: false
                        mute_all := Key{text: "全员静音"}
                        lock := Key{text: "锁定会议"}
                    }
                    ScrollYView{
                        width: Fill height: Fill flow: Down spacing: 6
                        waiting_title := MeetNote{text: "等候室" visible: false}
                        waiting_list := View{height: Fit flow: Down spacing: 4}
                        MeetNote{text: "参会成员"}
                        people := View{height: Fit flow: Down spacing: 4}
                    }
                }
                chat_panel := View{
                    visible: false width: Fill height: Fill flow: Down spacing: 8
                    messages_scroll := ScrollYView{width: Fill height: Fill
                        messages := Label{width: Fill}
                    }
                    View{height: Fit spacing: 4
                        draft := MeetInput{empty_text: "发送消息"}
                        send := MeetPrimary{text: "发送"}
                    }
                }
                leave_panel := View{visible: false height: Fit flow: Down spacing: 10
                    end_all := MeetDanger{width: Fill text: "结束全员会议"}
                    leave_only := MeetButton{width: Fill text: "仅自己离开"}
                }
            }
        }
        footer := View{height: Fit spacing: 4
            media := View{height: 48 spacing: 4
                mute := Key{text: "解除静音"}
                camera := Key{text: "开启视频"}
                share := Key{text: "共享屏幕"}
            }
            session := View{height: 48 spacing: 4
                invite := Key{text: "邀请"}
                members := Key{text: "成员(0)"}
                chat := Key{text: "聊天"}
                leave := MeetDanger{text: "离开会议" width: Fill padding: 0}
            }
        }
    }
}

#[derive(Default, PartialEq, Clone, Copy)]
enum Drawer {
    #[default]
    Closed,
    Members,
    Chat,
    Leave,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum MeetingSecurity {
    #[default]
    Unknown,
    Tls,
    EndToEnd,
}

#[derive(Default)]
struct Stage {
    meeting: Option<MeetingInfo>,
    security: MeetingSecurity,
    participants: Vec<ParticipantSummary>,
    waiting: Vec<(String, String)>,
    local_peer: Option<String>,
    host: bool,
    locked: bool,
    microphone: bool,
    camera: bool,
    sharing: bool,
    flip: bool,
    route: AudioOutputRoute,
    gallery: bool,
    compact: bool,
    page: usize,
    drawer: Drawer,
    messages: VecDeque<String>,
    rows: Vec<(WidgetRef, Command, Command)>,
    start: Option<Instant>,
    elapsed: u64,
    timer: Timer,
    frames: HashMap<(String, bool), VideoTexture>,
    levels: HashMap<String, f32>,
    animation: NextFrame,
    spotlight: Option<(String, bool)>,
}

#[derive(Script, ScriptHook, Widget)]
pub struct MeetingStageView {
    #[source]
    source: ScriptObjectRef,
    #[deref]
    view: View,
    #[rust]
    state: Stage,
}

impl MeetingStageView {
    pub fn set_meeting(&mut self, cx: &mut Cx, meeting: MeetingInfo) {
        if self
            .state
            .meeting
            .as_ref()
            .is_none_or(|m| m.meeting_id != meeting.meeting_id)
        {
            if self.state.meeting.is_some() {
                if self.state.timer.0 != 0 {
                    cx.stop_timer(self.state.timer);
                }
                self.state = Stage {
                    flip: self.state.flip,
                    ..Default::default()
                };
                self.widget(cx, ids!(messages)).set_text(cx, "");
                self.widget(cx, ids!(draft)).set_text(cx, "");
                self.show_drawer(cx, Drawer::Closed);
                self.set_participants(cx, vec![]);
                self.set_host(cx, false);
                self.set_media(cx, false, false, false);
                self.set_audio_route(cx, AudioOutputRoute::Speaker);
            }
            self.set_elapsed(cx, 0);
        }
        self.widget(cx, ids!(subject)).set_text(cx, &meeting.title);
        self.set_locked(cx, meeting.locked);
        self.state.meeting = Some(meeting);
        self.set_security(cx, self.state.security);
    }
    /// Show a security badge only for the transport verified by the session.
    pub fn set_security(&mut self, cx: &mut Cx, security: MeetingSecurity) {
        self.state.security = security;
        let prefix = match security {
            MeetingSecurity::Unknown => "",
            MeetingSecurity::Tls => "TLS · ",
            MeetingSecurity::EndToEnd => "E2E · ",
        };
        self.widget(cx, ids!(shield))
            .set_visible(cx, !prefix.is_empty());
        if let Some(m) = &self.state.meeting {
            self.widget(cx, ids!(code))
                .set_text(cx, &format!("{prefix}{}", m.formatted_code));
        }
        self.redraw(cx);
    }
    pub fn set_elapsed(&mut self, cx: &mut Cx, seconds: u64) {
        self.state.start = Some(Instant::now());
        self.state.elapsed = seconds;
        self.redraw(cx);
    }
    pub fn set_supports_camera_flip(&mut self, cx: &mut Cx, enabled: bool) {
        self.state.flip = enabled;
        self.redraw(cx);
    }
    pub fn set_local_peer(&mut self, cx: &mut Cx, peer_id: &str) {
        self.state.local_peer = Some(peer_id.into());
        self.refresh_members(cx);
    }
    pub fn set_host(&mut self, cx: &mut Cx, host: bool) {
        self.state.host = host;
        self.widget(cx, ids!(leave))
            .set_text(cx, if host { "结束会议" } else { "离开会议" });
        self.widget(cx, ids!(host_controls)).set_visible(cx, host);
        if !host && self.state.drawer == Drawer::Leave {
            self.show_drawer(cx, Drawer::Closed);
        }
        self.refresh_members(cx);
    }
    pub fn set_locked(&mut self, cx: &mut Cx, locked: bool) {
        self.state.locked = locked;
        self.widget(cx, ids!(lock)).set_text(
            cx,
            if locked {
                "解锁会议"
            } else {
                "锁定会议"
            },
        );
    }
    pub fn set_media(&mut self, cx: &mut Cx, microphone: bool, camera: bool, sharing: bool) {
        self.state.microphone = microphone;
        self.state.camera = camera;
        self.state.sharing = sharing;
        self.widget(cx, ids!(mute))
            .set_text(cx, if microphone { "静音" } else { "解除静音" });
        self.widget(cx, ids!(camera)).set_text(
            cx,
            if camera {
                "关闭视频"
            } else {
                "开启视频"
            },
        );
        self.widget(cx, ids!(share)).set_text(
            cx,
            if sharing {
                "停止共享"
            } else {
                "共享屏幕"
            },
        );
    }
    pub fn set_audio_route(&mut self, cx: &mut Cx, route: AudioOutputRoute) {
        self.state.route = route;
        self.widget(cx, ids!(route)).set_text(
            cx,
            match route {
                AudioOutputRoute::Speaker => "扬声器",
                AudioOutputRoute::Earpiece => "听筒",
                AudioOutputRoute::Headphones => "耳机",
                AudioOutputRoute::Bluetooth => "蓝牙",
            },
        );
    }
    pub fn set_waiting(&mut self, cx: &mut Cx, waiting: Vec<(String, String)>) {
        self.state.waiting = waiting;
        self.refresh_members(cx);
    }
    pub fn set_participants(&mut self, cx: &mut Cx, peers: Vec<ParticipantSummary>) {
        let previous = &self.state.participants;
        let changed = previous.len() != peers.len()
            || previous
                .iter()
                .zip(&peers)
                .any(|(a, b)| a.peer_id != b.peer_id || a.display_name != b.display_name);
        if peers.iter().any(|p| p.screen_sharing) && !previous.iter().any(|p| p.screen_sharing) {
            self.state.gallery = false;
            self.state.page = 0;
        }
        self.state
            .levels
            .retain(|id, _| peers.iter().any(|p| p.peer_id == *id));
        self.state.frames.retain(|(id, share), _| {
            peers.iter().any(|p| {
                p.peer_id == *id
                    && if *share {
                        p.screen_sharing
                    } else {
                        !p.video_muted
                    }
            })
        });
        self.state.participants = peers;
        if changed {
            self.widget(cx, ids!(members))
                .set_text(cx, &format!("成员({})", self.state.participants.len()));
            self.refresh_members(cx);
        }
        self.redraw(cx);
    }

    pub fn set_frame(&mut self, cx: &mut Cx, frame: &DecodedVideoFrame) -> Result<(), FrameError> {
        let key = (frame.peer_id.clone(), frame.is_screen_share);
        if self.visible_tracks().contains(&key) {
            self.state
                .frames
                .entry(key)
                .or_default()
                .upload_nv12(cx, frame)?;
            self.redraw(cx);
        }
        Ok(())
    }

    /// The host can use this list for SFU video subscriptions. The boolean
    /// distinguishes a shared screen from that peer's camera.
    pub fn visible_tracks(&self) -> Vec<(String, bool)> {
        self.visible_slots()
            .into_iter()
            .filter(|(p, share)| *share || !p.video_muted)
            .map(|(p, share)| (p.peer_id.clone(), share))
            .collect()
    }
    fn page_size(&self) -> usize {
        if self.state.gallery {
            9
        } else if self.state.compact {
            3
        } else {
            5
        }
    }
    fn pages(&self) -> usize {
        let count = self.state.participants.len();
        if self.state.gallery {
            count.div_ceil(9).max(1)
        } else {
            let has_share = self.state.participants.iter().any(|p| p.screen_sharing);
            count
                .saturating_sub(usize::from(!has_share))
                .div_ceil(self.page_size())
                .max(1)
        }
    }
    fn visible_slots(&self) -> Vec<(&ParticipantSummary, bool)> {
        let peers = &self.state.participants;
        let page = self.state.page.min(self.pages() - 1);
        if self.state.gallery {
            return peers
                .iter()
                .skip(page * 9)
                .take(9)
                .map(|p| (p, false))
                .collect();
        }
        let share = peers.iter().find(|p| p.screen_sharing);
        let primary = share.or_else(|| {
            peers
                .iter()
                .enumerate()
                .max_by_key(|(i, p)| {
                    let level = if p.audio_muted {
                        0
                    } else {
                        (p.speaking_level * 100.) as i32
                    };
                    (level, std::cmp::Reverse(*i))
                })
                .map(|(_, p)| p)
        });
        let Some(primary) = primary else {
            return vec![];
        };
        let mut slots = vec![(primary, share.is_some())];
        slots.extend(
            peers
                .iter()
                .filter(|p| share.is_some() || p.peer_id != primary.peer_id)
                .skip(page * self.page_size())
                .take(self.page_size())
                .map(|p| (p, false)),
        );
        slots
    }
    pub fn push_chat(&mut self, cx: &mut Cx, sender: &str, text: &str) {
        let chat = &mut self.state.messages;
        if chat.len() == 200 {
            chat.pop_front();
        }
        chat.push_back(format!("{sender}  ·  {text}"));
        let text = chat
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join("\n\n");
        self.widget(cx, ids!(messages)).set_text(cx, &text);
        self.view(cx, ids!(messages_scroll))
            .set_scroll_pos(cx, dvec2(0., 1e7));
        self.redraw(cx);
    }
    fn refresh_members(&mut self, cx: &mut Cx) {
        self.state.rows.clear();
        if self.state.drawer != Drawer::Members {
            return;
        }
        let mut people = vec![];
        let mut waiting = vec![];
        for (is_waiting, peer, name) in self
            .state
            .waiting
            .iter()
            .filter(|_| self.state.host)
            .map(|(id, name)| (true, id, name))
            .chain(
                self.state
                    .participants
                    .iter()
                    .map(|p| (false, &p.peer_id, &p.display_name)),
            )
        {
            let row = cx.with_vm(|vm| {
                let value = script_eval!(vm,{use mod.widgets.* MeetControlRow{}});
                WidgetRef::script_from_value(vm, value)
            });
            row.widget(cx, ids!(person)).set_text(cx, name);
            if is_waiting {
                row.widget(cx, ids!(first)).set_text(cx, "准入");
                row.widget(cx, ids!(second)).set_text(cx, "拒绝");
                self.state.rows.push((
                    row.clone(),
                    Command::AdmitWaiting {
                        wait_id: peer.clone(),
                    },
                    Command::RejectWaiting {
                        wait_id: peer.clone(),
                    },
                ));
                waiting.push(row);
            } else {
                if self.state.host && self.state.local_peer.as_ref() != Some(peer) {
                    self.state.rows.push((
                        row.clone(),
                        Command::MutePeer {
                            peer_id: peer.clone(),
                        },
                        Command::KickPeer {
                            peer_id: peer.clone(),
                            ban_rejoin: false,
                        },
                    ));
                } else {
                    row.widget(cx, ids!(first)).set_visible(cx, false);
                    row.widget(cx, ids!(second)).set_visible(cx, false);
                }
                people.push(row);
            }
        }
        self.widget(cx, ids!(waiting_title))
            .set_visible(cx, !waiting.is_empty());
        replace_rows(cx, self.view(cx, ids!(waiting_list)), waiting);
        replace_rows(cx, self.view(cx, ids!(people)), people);
    }
    fn show_drawer(&mut self, cx: &mut Cx, drawer: Drawer) {
        let drawer = if self.state.drawer == drawer {
            Drawer::Closed
        } else {
            drawer
        };
        self.state.drawer = drawer;
        self.widget(cx, ids!(drawer))
            .set_visible(cx, drawer != Drawer::Closed);
        self.widget(cx, ids!(members_panel))
            .set_visible(cx, drawer == Drawer::Members);
        self.widget(cx, ids!(chat_panel))
            .set_visible(cx, drawer == Drawer::Chat);
        self.widget(cx, ids!(leave_panel))
            .set_visible(cx, drawer == Drawer::Leave);
        self.widget(cx, ids!(panel_title)).set_text(
            cx,
            match drawer {
                Drawer::Members => "参会成员与会控",
                Drawer::Chat => "会中聊天",
                _ => "结束或离开会议",
            },
        );
        self.refresh_members(cx);
        self.redraw(cx);
    }
}

impl MeetingStageView {
    fn change_page(&mut self, cx: &mut Cx, forward: bool) {
        self.state.page = if forward {
            (self.state.page + 1).min(self.pages() - 1)
        } else {
            self.state.page.saturating_sub(1)
        };
        self.redraw(cx);
    }

    fn actions(&mut self, cx: &mut Cx, a: &Actions) {
        let clicked = |id| self.button(cx, &[id]).clicked(a);
        if clicked(id!(mini)) {
            cx.action(MeetUiAction::MinimizeToPiP);
        } else if clicked(id!(mode)) {
            self.state.gallery = !self.state.gallery;
            self.state.page = 0;
            self.redraw(cx);
        } else if clicked(id!(previous)) {
            self.change_page(cx, false);
        } else if clicked(id!(next)) {
            self.change_page(cx, true);
        } else if clicked(id!(copy)) {
            if let Some(m) = &self.state.meeting {
                copy_invite(cx, m);
            }
        } else if clicked(id!(invite)) {
            if let Some(m) = &self.state.meeting {
                cx.action(MeetUiAction::ShareInviteToMatrixRoom { meeting: m.clone() });
            }
        } else if clicked(id!(flip)) {
            cx.action(MeetUiAction::FlipCamera);
        } else if clicked(id!(route)) {
            let route = match self.state.route {
                AudioOutputRoute::Speaker => AudioOutputRoute::Earpiece,
                AudioOutputRoute::Earpiece => AudioOutputRoute::Bluetooth,
                _ => AudioOutputRoute::Speaker,
            };
            self.set_audio_route(cx, route);
            cx.action(MeetUiAction::SetAudioRoute(route));
        } else if clicked(id!(mute)) {
            self.set_media(
                cx,
                !self.state.microphone,
                self.state.camera,
                self.state.sharing,
            );
            cx.action(MeetUiAction::SetMicrophone(self.state.microphone));
        } else if clicked(id!(camera)) {
            self.set_media(
                cx,
                self.state.microphone,
                !self.state.camera,
                self.state.sharing,
            );
            cx.action(MeetUiAction::SetCamera(self.state.camera));
        } else if clicked(id!(share)) {
            self.set_media(
                cx,
                self.state.microphone,
                self.state.camera,
                !self.state.sharing,
            );
            cx.action(MeetUiAction::SetScreenSharing(self.state.sharing));
        } else if clicked(id!(members)) {
            self.show_drawer(cx, Drawer::Members);
        } else if clicked(id!(chat)) {
            self.show_drawer(cx, Drawer::Chat);
        } else if clicked(id!(close_panel)) {
            self.show_drawer(cx, Drawer::Closed);
        } else if clicked(id!(leave)) {
            if self.state.host {
                self.show_drawer(cx, Drawer::Leave);
            } else {
                cx.action(MeetUiAction::LeaveOrEndMeeting { end_for_all: false });
            }
        } else if self.state.drawer == Drawer::Leave && self.state.host {
            if clicked(id!(leave_only)) || clicked(id!(end_all)) {
                cx.action(MeetUiAction::LeaveOrEndMeeting {
                    end_for_all: clicked(id!(end_all)),
                });
                self.show_drawer(cx, Drawer::Closed);
            }
        } else if self.state.drawer == Drawer::Chat && clicked(id!(send)) {
            let draft = self.widget(cx, ids!(draft));
            let text = draft.text();
            if !text.trim().is_empty() {
                cx.action(MeetUiAction::SendChat(text.trim().to_owned()));
                draft.set_text(cx, "");
            }
        } else if self.state.drawer == Drawer::Members && self.state.host {
            let command = if clicked(id!(mute_all)) {
                Some(Command::MuteAll {
                    allow_self_unmute: true,
                })
            } else if clicked(id!(lock)) {
                Some(Command::SetLocked {
                    locked: !self.state.locked,
                })
            } else {
                self.state.rows.iter().find_map(|(row, first, second)| {
                    if row.button(cx, ids!(first)).clicked(a) {
                        Some(first.clone())
                    } else if row.button(cx, ids!(second)).clicked(a) {
                        Some(second.clone())
                    } else {
                        None
                    }
                })
            };
            if let Some(cmd) = command {
                cx.action(MeetUiAction::HostControl(cmd));
            }
        }
    }

    fn layout_stage(&mut self, cx: &mut Cx2d, walk: Walk) {
        let size = cx.peek_walk_turtle(walk).size;
        let safe = cx.display_context.safe_area_insets;
        self.view.layout.padding = Inset {
            left: 8. + safe.left,
            right: 8. + safe.right,
            top: 8. + safe.top,
            bottom: 8. + safe.bottom,
        };
        let w = size.x - safe.left - safe.right;
        let h = size.y - safe.top - safe.bottom;
        let compact = w < WIDE;
        self.state.compact = compact;
        let mobile = MOBILE || compact || self.state.flip;
        self.widget(cx, ids!(route)).set_visible(cx, mobile);
        self.widget(cx, ids!(flip)).set_visible(cx, mobile);
        for id in [id!(header), id!(footer)] {
            if let Some(mut v) = self.view(cx, &[id]).borrow_mut() {
                v.layout.flow = if compact { Flow::Down } else { Flow::right() };
                v.walk.height = Size::Fixed(if compact { 100. } else { 48. });
            }
        }
        if let Some(mut v) = self.view(cx, ids!(center)).borrow_mut() {
            v.layout.flow = if compact { Flow::Down } else { Flow::right() };
        }
        let drawer = self.state.drawer != Drawer::Closed;
        let replace = drawer && compact && h < 580.;
        self.widget(cx, ids!(canvas)).set_visible(cx, !replace);
        let empty = self.state.participants.is_empty();
        self.widget(cx, ids!(empty_stage)).set_visible(cx, empty);
        self.widget(cx, ids!(board)).set_visible(cx, !empty);
        if let Some(mut panel) = self.view(cx, ids!(drawer)).borrow_mut() {
            panel.walk.width = if compact {
                Size::fill()
            } else {
                Size::Fixed(290.)
            };
            panel.walk.height = if compact && !replace {
                Size::Fixed(if self.state.drawer == Drawer::Leave {
                    202.
                } else {
                    (h * 0.4).min(330.)
                })
            } else {
                Size::fill()
            };
        }
        let pages = self.pages();
        self.state.page = self.state.page.min(pages - 1);
        self.widget(cx, ids!(mode)).set_text(
            cx,
            if self.state.gallery {
                "演讲者"
            } else {
                "宫格"
            },
        );
        self.widget(cx, ids!(pager)).set_visible(cx, pages > 1);
        self.widget(cx, ids!(page))
            .set_text(cx, &format!("{} / {pages}", self.state.page + 1));
        self.button(cx, ids!(next))
            .set_enabled(cx, self.state.page + 1 < pages);
        self.button(cx, ids!(previous))
            .set_enabled(cx, self.state.page > 0);
    }
    fn update_board(&mut self, cx: &mut Cx) {
        let board = self.widget(cx, ids!(board));
        let Some(mut board) = board.borrow_mut::<MeetBoard>() else {
            return;
        };
        let tracks = self.visible_tracks();
        self.state.frames.retain(|key, _| tracks.contains(key));
        let slots: Vec<_> = self
            .visible_slots()
            .into_iter()
            .map(|(p, s)| (p.clone(), s))
            .collect();
        let main = slots
            .first()
            .map(|(peer, share)| (peer.peer_id.clone(), *share));
        if main != self.state.spotlight || board.gallery != self.state.gallery {
            board.zoom = Default::default();
        }
        self.state.spotlight = main;
        board.gallery = self.state.gallery;
        board.count = slots.len();
        let mut animate = false;
        for (i, (mut peer, share)) in slots.into_iter().enumerate() {
            let key = (peer.peer_id.clone(), share);
            let level = self.state.levels.entry(peer.peer_id.clone()).or_default();
            let target = if peer.audio_muted {
                0.
            } else {
                peer.speaking_level.clamp(0., 1.)
            };
            *level += (target - *level) * 0.35;
            if (target - *level).abs() > 0.01 {
                animate = true;
            } else {
                *level = target;
            }
            peer.speaking_level = *level;
            let zoom = if i == 0 {
                board.zoom
            } else {
                Default::default()
            };
            let view = board.view.children[i].1.as_view();
            tile(
                cx,
                &view,
                Some(&peer),
                self.state.frames.get(&key),
                share,
                zoom,
            );
        }
        if animate && !cx.next_frame_is_pending(self.state.animation) {
            self.state.animation = cx.new_next_frame();
        }
    }
}

impl Widget for MeetingStageView {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        if self.state.gallery && self.pages() > 1 && self.widget(cx, ids!(canvas)).visible() {
            let board = self.widget(cx, ids!(board)).area();
            if let Hit::FingerUp(e) = event.hits(cx, board) {
                let delta = e.abs - e.abs_start;
                if !e.cancelled && delta.x.abs() > 48. && delta.x.abs() > delta.y.abs() * 1.5 {
                    self.change_page(cx, delta.x < 0.);
                }
            }
        }
        self.view.handle_event(cx, event, scope);
        if self.state.timer.is_event(event).is_some() {
            self.state.timer = Timer::default();
            self.redraw(cx);
        }
        if self.state.animation.is_event(event).is_some()
            || matches!(event, Event::WindowGeomChange(_))
        {
            self.redraw(cx);
        }
        if let Event::Actions(a) = event {
            self.actions(cx, a);
        }
    }
    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        if let Some(start) = self.state.start {
            let seconds = self.state.elapsed.saturating_add(start.elapsed().as_secs());
            self.widget(cx, ids!(clock))
                .set_text(cx, &format!("{:02}:{:02}", seconds / 60, seconds % 60));
            if self.state.timer.0 == 0 {
                self.state.timer = cx.start_timeout(1.);
            }
        }
        self.layout_stage(cx, walk);
        self.update_board(cx);
        self.view.draw_walk(cx, scope, walk)
    }
}
