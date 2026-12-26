use crate::{
    board::MeetBoard, common::*, video::tile, FrameError, MeetUiAction, ScreenShareSource,
    VideoTexture,
};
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
    let Key = StageButton{width: Fill height: 36 padding: 0}
    let Caption = Label{padding: 0 draw_text +: {color: #xE2E8F0 text_style +: {font_size: 11}}}
    let EndButton = MeetDanger{
        width: 84 height: 40 padding: 0
        draw_text +: {text_style: theme.font_bold{font_size: 11.5}}
        draw_bg +: {color: #xDC2626 color_default: #xDC2626 color_hover: #xEF4444 color_down: #xB91C1C color_focus: #xB91C1C border_radius: 11}
    }
    mod.widgets.MeetingStageViewBase = #(MeetingStageView::register_widget(vm))
    mod.widgets.MeetingStageView = set_type_default() do mod.widgets.MeetingStageViewBase {
        width: Fill height: Fill flow: Down padding: 12 spacing: 10 show_bg: true
        draw_bg +: {pixel: fn(){return #x0B1120}}
        header := RoundedView{
            width: Fill height: 44 padding: Inset{left: 14 right: 14} align: Align{y: 0.5} spacing: 8
            draw_bg +: {color: #x131C2EE6 border_radius: 12}
            info := View{
                width: Fill height: Fit spacing: 10 align: Align{y: 0.5}
                title_group := View{width: Fit height: Fit align: Align{y: 0.5} spacing: 8
                    shield := View{
                        width: 26 height: 34 show_bg: true visible: false
                        draw_bg +: {
                            pixel: fn() {
                                let g = Sdf2d.viewport(self.pos * self.rect_size)
                                g.move_to(13.,4.) g.line_to(23.,8.) g.line_to(23.,18.)
                                g.line_to(19.,25.) g.line_to(13.,29.) g.line_to(7.,25.)
                                g.line_to(3.,18.) g.line_to(3.,8.) g.close_path()
                                g.fill(#x059669)
                                g.move_to(8.,16.) g.line_to(12.,20.) g.line_to(18.,13.) g.stroke(#fff,2.)
                                return g.result
                            }
                        }
                    }
                    subject := MeetTitle{width: Fit text: "会议" draw_text +: {color: #xF8FAFC text_style +: {font_size: 14}}}
                }
                metadata := View{width: Fit height: Fit spacing: 10 align: Align{y: 0.5}
                    StagePill {
                        code := Caption{text: "连接中" draw_text +: {color: #x94A3B8}}
                    }
                    StagePill {
                        RoundedView{width: 7 height: 7 draw_bg +: {color: #x10B981 border_radius: 4}}
                        clock := Caption{text: "00:00"}
                    }
                    copy := StageButton{height: 28 padding: Inset{left: 10 right: 10} text: "复制邀请"}
                }
            }
            tools := View {
                width: Fit height: Fit spacing: 8 align: Align{y: 0.5}
                mode := StageButton{text: "演讲者视图"}
                route := StageButton{text: "扬声器" visible: false}
                flip := StageButton{text: "翻转镜头" visible: false}
                mini := StageButton{text: "小窗"}
            }
        }
        share_banner := RoundedView{
            visible: false width: Fill height: 44 padding: Inset{left: 14 right: 8} align: Align{y: 0.5} spacing: 8
            draw_bg +: {color: #x064E3B border_color: #x10B981 border_size: 1 border_radius: 12}
            RoundedView{width: 8 height: 8 draw_bg +: {color: #x34D399 border_radius: 4}}
            sharing_label := Caption{width: Fill text: "您正在共享屏幕（参会成员均可实时查看）"}
            stop_share_banner_btn := EndButton{height: 30 text: "停止共享"}
        }
        center := View{
            width: Fill height: Fill spacing: 6
            canvas := View {
                width: Fill height: Fill flow: Down
                empty_stage := View{width: Fill height: Fill align: Center
                    Caption{text: "等待成员加入"}
                }
                board := MeetBoard{}
                pager := View{visible: false height: Fit align: Center spacing: 12
                    previous := StageButton{text: "上一页"}
                    page := Caption{text: "1 / 1"}
                    next := StageButton{text: "下一页"}
                }
            }
            drawer := MeetPanel{
                visible: false height: Fill width: 308 padding: 14
                draw_bg +: {color: #x141E30 border_color: #x29384E}
                View{height: Fit align: Align{y: 0.5}
                    panel_title := MeetTitle{text: "参会成员与会控" draw_text +: {color: #xF1F5F9 text_style +: {font_size: 13}}}
                    close_panel := StageButton{text: "收起"}
                }
                members_panel := View{
                    width: Fill height: Fill flow: Down spacing: 6
                    host_controls := View{height: Fit spacing: 4 visible: false
                        mute_all := Key{text: "全员静音"}
                        lock := Key{text: "锁定会议"}
                    }
                    ScrollYView{
                        width: Fill height: Fill flow: Down spacing: 6
                        waiting_title := StageNote{text: "等候室" visible: false}
                        waiting_list := View{height: Fit flow: Down spacing: 4}
                        StageNote{text: "参会成员"}
                        people := View{height: Fit flow: Down spacing: 4}
                    }
                }
                chat_panel := View{
                    visible: false width: Fill height: Fill flow: Down spacing: 8
                    messages_scroll := ScrollYView{width: Fill height: Fill
                        messages := View{width: Fill height: Fit spacing: 8 flow: Down}
                    }
                    View{height: Fit spacing: 4
                        draft := MeetInput{empty_text: "发送消息"
                            draw_text +: {color: #xF1F5F9 color_hover: #fff color_focus: #fff color_down: #fff color_empty: #x94A3B8 color_empty_focus: #x94A3B8}
                            draw_bg +: {pixel: fn(){
                                let g = Sdf2d.viewport(self.pos*self.rect_size)
                                g.box(0.5,0.5,self.rect_size.x-1.,self.rect_size.y-1.,10.)
                                g.fill_keep(#x1E293B) g.stroke(#x334155.mix(#x10B981,self.focus),1.)
                                return g.result
                            }}
                        }
                        send := MeetPrimary{text: "发送"}
                    }
                }
                sources_panel := View{visible: false width: Fill height: Fill flow: Down spacing: 10
                    ScrollYView{width: Fill height: Fill flow: Down spacing: 8
                        displays_title := StageNote{text: "桌面屏幕"}
                        displays := View{height: Fit flow: Down spacing: 6}
                        windows_title := StageNote{text: "应用窗口"}
                        windows := View{height: Fit flow: Down spacing: 6}
                    }
                    start_share := MeetPrimary{width: Fill height: 42 text: "开始共享"}
                }
                leave_panel := View{visible: false height: Fit flow: Down spacing: 10
                    end_all := MeetDanger{width: Fill text: "结束全员会议"}
                    leave_only := StageButton{width: Fill text: "仅自己离开"}
                }
            }
        }
        footer := View{width: Fill height: Fit align: Center
            dock := RoundedView{
                width: Fit height: 64 align: Center padding: Inset{left: 14 right: 14 top: 6 bottom: 6} spacing: 6
                draw_bg +: {color: #x151F32F2 border_color: #x29384E border_size: 1 border_radius: 18}
                media := View{width: Fit height: 50 spacing: 6 align: Center
                    mute := StageToolBtn{text: "解除静音" draw_bg +: {off_state: 1.}}
                    camera := StageToolBtn{text: "开启视频" draw_bg +: {kind: 1. off_state: 1.}}
                    share := StageToolBtn{text: "共享屏幕" draw_bg +: {kind: 2.}}
                }
                divider := StageRule{}
                session := View{width: Fit height: 50 spacing: 6 align: Center
                    invite := StageToolBtn{text: "邀请" draw_bg +: {kind: 3.}}
                    members := StageToolBtn{text: "成员(0)" draw_bg +: {kind: 4.}}
                    chat := StageToolBtn{text: "聊天" draw_bg +: {kind: 5.}}
                    StageRule{}
                    leave := EndButton{text: "离开"}
                }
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
    Sources,
    Leave,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum MeetingSecurity {
    #[default]
    Unknown,
    Tls,
    EndToEnd,
}

struct Stage {
    meeting: Option<MeetingInfo>,
    security: MeetingSecurity,
    participants: Vec<ParticipantSummary>,
    early_share: Option<(ParticipantSummary, Instant)>,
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
    messages: VecDeque<WidgetRef>,
    sources: Vec<ScreenShareSource>,
    source_rows: Vec<(String, WidgetRef)>,
    selected_source: Option<String>,
    narrow_dock: Option<bool>,
    rows: Vec<(WidgetRef, Command, Command)>,
    start: Option<Instant>,
    elapsed: u64,
    timer: Timer,
    frames: HashMap<(String, bool), VideoTexture>,
    levels: HashMap<String, f32>,
    animation: NextFrame,
    spotlight: Option<(String, bool)>,
}

impl Default for Stage {
    fn default() -> Self {
        Self {
            meeting: Default::default(),
            security: Default::default(),
            participants: Default::default(),
            early_share: None,
            waiting: Default::default(),
            local_peer: Default::default(),
            host: Default::default(),
            locked: Default::default(),
            microphone: Default::default(),
            camera: Default::default(),
            sharing: Default::default(),
            flip: Default::default(),
            route: Default::default(),
            gallery: true,
            compact: Default::default(),
            page: Default::default(),
            drawer: Default::default(),
            messages: Default::default(),
            sources: Default::default(),
            source_rows: Default::default(),
            selected_source: Default::default(),
            narrow_dock: Default::default(),
            rows: Default::default(),
            start: Default::default(),
            elapsed: Default::default(),
            timer: Default::default(),
            frames: Default::default(),
            levels: Default::default(),
            animation: Default::default(),
            spotlight: Default::default(),
        }
    }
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
                    sources: std::mem::take(&mut self.state.sources),
                    ..Default::default()
                };
                replace_rows(cx, self.view(cx, ids!(messages)), vec![]);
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
            .set_text(cx, if host { "结束" } else { "离开" });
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
        self.widget(cx, ids!(share_banner)).set_visible(cx, sharing);
        if sharing && self.state.drawer == Drawer::Sources {
            self.show_drawer(cx, Drawer::Closed);
        }
        for (id, off) in [
            (id!(mute), !microphone),
            (id!(camera), !camera),
            (id!(share), sharing),
        ] {
            if let Some(mut b) = self.button(cx, &[id]).borrow_mut() {
                b.draw_bg
                    .set_dyn_instance(cx, id!(off_state), &[if off { 1. } else { 0. }]);
            }
        }
        self.redraw(cx);
        self.widget(cx, ids!(mute))
            .set_text(cx, if microphone { "静音" } else { "解除静音" });
        self.widget(cx, ids!(camera)).set_text(
            cx,
            if camera {
                "停止视频"
            } else {
                "开启视频"
            },
        );
        self.widget(cx, ids!(share)).set_text(
            cx,
            if sharing {
                "结束共享"
            } else {
                "共享屏幕"
            },
        );
    }
    /// Refresh the offered targets by opaque ID. If a selected window goes
    /// away, require another explicit selection before accepting the picker.
    pub fn set_screen_share_sources(&mut self, cx: &mut Cx, sources: Vec<ScreenShareSource>) {
        if self.state.sources == sources {
            return;
        }
        self.state.sources = sources;
        if !self
            .state
            .sources
            .iter()
            .any(|s| Some(&s.id) == self.state.selected_source.as_ref())
        {
            self.state.selected_source = None;
        }
        if self.state.drawer == Drawer::Sources {
            if self.state.sources.is_empty() {
                self.show_drawer(cx, Drawer::Closed);
            } else {
                self.refresh_sources(cx);
            }
        }
    }
    fn refresh_sources(&mut self, cx: &mut Cx) {
        self.state.source_rows.clear();
        let mut displays = Vec::new();
        let mut windows = Vec::new();
        for source in &self.state.sources {
            let row = cx.with_vm(|vm| {
                let value = script_eval!(vm,{use mod.widgets.* StageSource{}});
                WidgetRef::script_from_value(vm, value)
            });
            row.widget(cx, ids!(source_title))
                .set_text(cx, &source.title);
            if let Some(mut button) = row.button(cx, ids!(pick_source)).borrow_mut() {
                button.draw_bg.set_dyn_instance(
                    cx,
                    id!(display),
                    &[if source.is_display { 1. } else { 0. }],
                );
            }
            self.state
                .source_rows
                .push((source.id.clone(), row.clone()));
            if source.is_display {
                displays.push(row)
            } else {
                windows.push(row)
            }
        }
        self.widget(cx, ids!(displays_title))
            .set_visible(cx, !displays.is_empty());
        self.widget(cx, ids!(windows_title))
            .set_visible(cx, !windows.is_empty());
        replace_rows(cx, self.view(cx, ids!(displays)), displays);
        replace_rows(cx, self.view(cx, ids!(windows)), windows);
        self.highlight_source(cx);
    }
    fn highlight_source(&mut self, cx: &mut Cx) {
        for (id, row) in &self.state.source_rows {
            if let Some(mut button) = row.button(cx, ids!(pick_source)).borrow_mut() {
                let checked = Some(id) == self.state.selected_source.as_ref();
                button
                    .draw_bg
                    .set_dyn_instance(cx, id!(chosen), &[if checked { 1. } else { 0. }]);
            }
        }
        self.button(cx, ids!(start_share))
            .set_enabled(cx, self.state.selected_source.is_some());
        self.redraw(cx);
    }
    fn request_share(&mut self, cx: &mut Cx, enabled: bool, source: Option<String>) {
        self.set_media(cx, self.state.microphone, self.state.camera, enabled);
        // One request per click. The host confirms or rolls back via set_media.
        cx.action(match source {
            Some(source_id) => MeetUiAction::StartScreenShareWithSource { source_id },
            None => MeetUiAction::SetScreenSharing(enabled),
        });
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
        let announced = peers.iter().find(|p| p.screen_sharing);
        let old = self.presenter().map(|p| p.peer_id.clone());
        if let Some(active) = announced {
            if old.as_ref() != Some(&active.peer_id) {
                self.state.gallery = false;
                self.state.page = 0;
            }
            self.state.early_share = None;
        } else if let Some((hint, _)) = &mut self.state.early_share {
            if let Some(p) = peers.iter().find(|p| p.peer_id == hint.peer_id) {
                *hint = p.clone();
            } else if previous.iter().any(|p| p.peer_id == hint.peer_id) {
                self.state.early_share = None;
            }
        }
        self.state
            .levels
            .retain(|id, _| peers.iter().any(|p| p.peer_id == *id));
        let early = self.state.early_share.as_ref().map(|(p, _)| &p.peer_id);
        self.state.frames.retain(|(id, share), _| {
            (*share && early == Some(id))
                || peers.iter().any(|p| {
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
        // The first decoded share may arrive ahead of the signaling update.
        // Only a newly observed track may change a user's chosen layout.
        if frame.is_screen_share && !self.state.participants.iter().any(|p| p.screen_sharing) {
            let first = self
                .state
                .early_share
                .as_ref()
                .is_none_or(|(p, _)| p.peer_id != frame.peer_id);
            if first {
                let mut texture = VideoTexture::default();
                texture.upload_nv12(cx, frame)?;
                let peer = self
                    .state
                    .participants
                    .iter()
                    .find(|p| p.peer_id == frame.peer_id)
                    .cloned()
                    .unwrap_or_else(|| ParticipantSummary {
                        peer_id: frame.peer_id.clone(),
                        user_id: None,
                        display_name: "参会者".into(),
                        avatar_url: None,
                        role: Default::default(),
                        audio_muted: true,
                        video_muted: true,
                        screen_sharing: true,
                        hand_raised: false,
                        speaking_level: 0.,
                    });
                self.state.early_share = Some((peer, Instant::now()));
                self.state.gallery = false;
                self.state.page = 0;
                self.state.frames.insert(key, texture);
                self.redraw(cx);
                return Ok(());
            }
            if let Some((_, last)) = &mut self.state.early_share {
                *last = Instant::now();
            }
        }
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
    fn presenter(&self) -> Option<&ParticipantSummary> {
        self.state
            .participants
            .iter()
            .find(|p| p.screen_sharing)
            .or_else(|| self.state.early_share.as_ref().map(|(peer, _)| peer))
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
            let has_share = self.presenter().is_some();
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
        let share = self.presenter();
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
        let bubble = cx.with_vm(|vm| {
            let value = script_eval!(vm,{use mod.widgets.* StageBubble{}});
            WidgetRef::script_from_value(vm, value)
        });
        bubble.widget(cx, ids!(author)).set_text(cx, sender);
        bubble.widget(cx, ids!(body)).set_text(cx, text);
        chat.push_back(bubble);
        let rows = chat.iter().cloned().collect();
        replace_rows(cx, self.view(cx, ids!(messages)), rows);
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
        if self.state.drawer == Drawer::Sources {
            self.state.selected_source = None;
            self.state.source_rows.clear();
            replace_rows(cx, self.view(cx, ids!(displays)), vec![]);
            replace_rows(cx, self.view(cx, ids!(windows)), vec![]);
        }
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
        self.widget(cx, ids!(sources_panel))
            .set_visible(cx, drawer == Drawer::Sources);
        self.widget(cx, ids!(leave_panel))
            .set_visible(cx, drawer == Drawer::Leave);
        self.widget(cx, ids!(panel_title)).set_text(
            cx,
            match drawer {
                Drawer::Members => "参会成员与会控",
                Drawer::Chat => "会中聊天",
                Drawer::Sources => "选择要共享的内容",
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
        } else if self.state.sharing && (clicked(id!(share)) || clicked(id!(stop_share_banner_btn)))
        {
            self.request_share(cx, false, None);
        } else if clicked(id!(share)) {
            match self.state.sources.as_slice() {
                [] => self.request_share(cx, true, None),
                [source] => self.request_share(cx, true, Some(source.id.clone())),
                _ => {
                    self.show_drawer(cx, Drawer::Sources);
                    if self.state.drawer == Drawer::Sources {
                        self.state.selected_source = None;
                        self.refresh_sources(cx);
                    }
                }
            }
        } else if clicked(id!(members)) {
            self.show_drawer(cx, Drawer::Members);
        } else if clicked(id!(chat)) {
            self.show_drawer(cx, Drawer::Chat);
        } else if clicked(id!(close_panel)) {
            self.show_drawer(cx, Drawer::Closed);
        } else if clicked(id!(leave)) {
            if self.state.host && self.state.participants.len() > 1 {
                self.show_drawer(cx, Drawer::Leave);
            } else {
                cx.action(MeetUiAction::LeaveOrEndMeeting {
                    end_for_all: self.state.host,
                });
            }
        } else if self.state.drawer == Drawer::Sources && !self.state.sharing {
            if clicked(id!(start_share)) {
                if let Some(id) = self.state.selected_source.clone() {
                    self.request_share(cx, true, Some(id));
                }
            } else if let Some((id, _)) = self
                .state
                .source_rows
                .iter()
                .find(|(_, row)| row.button(cx, ids!(pick_source)).clicked(a))
            {
                self.state.selected_source = Some(id.clone());
                self.highlight_source(cx);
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
            left: 12. + safe.left,
            right: 12. + safe.right,
            top: 12. + safe.top,
            bottom: 12. + safe.bottom,
        };
        let w = size.x - safe.left - safe.right;
        let h = size.y - safe.top - safe.bottom;
        let compact = w < WIDE;
        self.state.compact = compact;
        self.widget(cx, ids!(route)).set_visible(cx, MOBILE);
        self.widget(cx, ids!(flip)).set_visible(cx, self.state.flip);
        let narrow = w < 600.;
        let tight = w < 365.;
        self.widget(cx, ids!(copy))
            .set_text(cx, if tight { "复制" } else { "复制邀请" });
        if let Some(mut meta) = self.view(cx, ids!(metadata)).borrow_mut() {
            meta.layout.spacing = if tight { 3. } else { 10. };
        }
        if let Some(mut tools) = self.view(cx, ids!(tools)).borrow_mut() {
            tools.layout.spacing = if tight { 3. } else { 8. };
        }
        if let Some(mut header) = self.view(cx, ids!(header)).borrow_mut() {
            header.layout.flow = if narrow { Flow::Down } else { Flow::right() };
            header.layout.align = Align {
                x: if narrow { 0.5 } else { 0. },
                y: 0.5,
            };
            header.layout.spacing = if narrow { 5. } else { 8. };
            let side = if narrow { 6. } else { 14. };
            header.layout.padding = Inset {
                left: side,
                right: side,
                ..Default::default()
            };
            header.walk.height = Size::Fixed(if narrow {
                116.
            } else if compact {
                82.
            } else {
                44.
            });
        }
        if let Some(mut info) = self.view(cx, ids!(info)).borrow_mut() {
            info.layout.flow = if compact { Flow::Down } else { Flow::right() };
            info.layout.spacing = if compact { 4. } else { 10. };
            info.layout.align = Align {
                x: if narrow { 0.5 } else { 0. },
                y: 0.5,
            };
        }
        if let Some(mut label) = self.label(cx, ids!(subject)).borrow_mut() {
            let reserve = if narrow {
                80.
            } else if compact {
                300.
            } else {
                565. + if self.state.flip { 90. } else { 0. } + if MOBILE { 76. } else { 0. }
            };
            label.walk.max_width = Some(FitBound::Abs((w - reserve).max(62.)));
        }
        if let Some(mut v) = self.view(cx, ids!(dock)).borrow_mut() {
            v.layout.flow = if narrow { Flow::Down } else { Flow::right() };
            v.walk.height = Size::Fixed(if narrow { 120. } else { 64. });
            let side = if tight { 4. } else { 14. };
            v.layout.padding = Inset {
                left: side,
                right: side,
                top: 6.,
                bottom: 6.,
            };
        }
        self.widget(cx, ids!(divider)).set_visible(cx, !narrow);
        if self.state.narrow_dock != Some(tight) {
            self.state.narrow_dock = Some(tight);
            let width = if tight { 56. } else { 68. };
            for id in [id!(mode), id!(route), id!(flip), id!(mini)] {
                let mut b = self.widget(cx, &[id]);
                let side = if tight { 6. } else { 12. };
                script_apply_eval!(cx,b,{padding: mod.turtle.Inset{left: #(side) right: #(side)}});
            }
            for id in [id!(invite), id!(members), id!(chat)] {
                let mut b = self.widget(cx, &[id]);
                script_apply_eval!(cx,b,{width: #(width)});
            }
        }
        self.widget(cx, ids!(sharing_label)).set_text(
            cx,
            if narrow {
                "您正在共享屏幕"
            } else {
                "您正在共享屏幕（参会成员均可实时查看）"
            },
        );
        if let Some(mut v) = self.view(cx, ids!(center)).borrow_mut() {
            v.layout.flow = if compact { Flow::Down } else { Flow::right() };
        }
        let drawer = self.state.drawer != Drawer::Closed;
        let replace = drawer && compact && h < 650.;
        self.widget(cx, ids!(canvas)).set_visible(cx, !replace);
        let empty = self.state.participants.is_empty() && self.state.early_share.is_none();
        self.widget(cx, ids!(empty_stage)).set_visible(cx, empty);
        self.widget(cx, ids!(board)).set_visible(cx, !empty);
        if let Some(mut panel) = self.view(cx, ids!(drawer)).borrow_mut() {
            panel.walk.width = if compact {
                Size::fill()
            } else {
                Size::Fixed(308.)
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
                "演讲者视图"
            } else {
                "宫格视图"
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
        if self
            .state
            .early_share
            .as_ref()
            .is_some_and(|(_, last)| last.elapsed().as_secs() >= 3)
        {
            self.state.early_share = None;
        }
        if self.state.early_share.is_some() && self.state.timer.0 == 0 {
            self.state.timer = cx.start_timeout(1.);
        }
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
