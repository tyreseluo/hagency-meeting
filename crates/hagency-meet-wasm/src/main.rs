#![forbid(unsafe_code)]
#[cfg(target_arch = "wasm32")]
pub extern crate makepad_widgets_web as makepad_widgets;
use makepad_widgets::*;
pub mod wire;
app_main!(App, font_set: International);

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*
    startup() do #(App::script_component(vm)){
        ui: Root{
            main_window := Window{
                window.title: "HAgency Meet"
                body +: {
                    flow: Down
                    banner := SolidView{draw_bg.color:#xEEF2F7 visible: false height: Fit padding: 6 spacing: 6 align: Center
                        notice := MeetNote{width: Fill}
                        confirm := MeetPrimary{height: 38 width: Fit}
                        dismiss := MeetButton{height: 38 width: Fit text: "关闭"}
                    }
                    hub := MeetingHubView{}
                    lobby := PreJoinLobbyView{visible: false}
                    stage := MeetingStageView{visible: false}
                    wait_page := SolidView{draw_bg.color:#xEEF2F7 visible:false flow:Down align:Center spacing:16
                        progress := MeetTitle{text:"等候主持人准入"}
                        cancel_wait := MeetButton{width:160 height:44 text:"取消入会"}
                    }
                    dialogs := View{visible:false align:Center
                        panel := View{width:Fill
                            join_dialog := JoinMeetingDialogView{visible:false}
                            schedule_dialog := ScheduleMeetingDialogView{visible:false}
                        }
                    }
                }
            }
        }
    }
}
#[derive(Script, ScriptHook)]
pub struct App {
    #[live]
    ui: WidgetRef,
    #[rust]
    state: Session,
}
use hagency_meet_proto::{
    validate_passcode, ClientSignalMsg as Client, HostControlCommand as Control, MeetingCode,
    MeetingInfo, ParticipantSummary, ServerSignalMsg as Server,
};
use hagency_meet_ui::{
    invite_text as invitation, DeviceKind, JoinMeetingDialogView, MeetUiAction as Action,
    MeetingHubView, MeetingStageView, PreJoinLobbyView, ScreenShareQualityMode as Mode,
    ScreenShareQualityTier as Tier, UiNetworkQuality, UiPersonalAgentOption,
};
use serde_json::{json, Value};
use std::collections::HashMap;
mod actions;
mod events;
mod video;

#[derive(Default, PartialEq, Copy, Clone)]
enum Page {
    #[default]
    Hub,
    Join,
    Schedule,
    Lobby,
    Waiting,
    Stage,
}

#[derive(Default)]
enum Prompt {
    #[default]
    None,
    Share,
    Unlock,
    Copy(String),
    Unmute,
}

struct Session {
    page: Page,
    generation: u64,
    name: String,
    language: String,
    code: String,
    // Only the tab that created or joined the room knows the plaintext PINs.
    passcodes: HashMap<String, String>,
    host_passcodes: HashMap<String, String>,
    own: String,
    peers: Vec<ParticipantSummary>,
    waiting: Vec<(String, String)>,
    agents: Vec<UiPersonalAgentOption>,
    mic: bool,
    camera: bool,
    sharing: bool,
    share_audio: bool,
    screen_audio: bool,
    recording: bool,
    quality: Mode,
    devices: [usize; 3],
    videos: HashMap<String, video::Player>,
    resume: bool,
    quick: bool,
    share_on_join: bool,
    prompt: Prompt,
}

impl Default for Session {
    fn default() -> Self {
        Self {
            page: Page::Hub,
            generation: 0,
            name: String::new(),
            language: String::new(),
            code: String::new(),
            passcodes: HashMap::new(),
            host_passcodes: HashMap::new(),
            own: String::new(),
            peers: Vec::new(),
            waiting: Vec::new(),
            agents: Vec::new(),
            mic: false,
            camera: false,
            sharing: false,
            share_audio: true,
            screen_audio: false,
            recording: false,
            quality: Mode::Auto,
            devices: [0; 3],
            videos: HashMap::new(),
            resume: false,
            quick: false,
            share_on_join: false,
            prompt: Prompt::None,
        }
    }
}

impl Session {
    fn remember_passcode(&mut self, code: &str, pin: &str) {
        if validate_passcode(pin) {
            if let Ok(code) = MeetingCode::parse(code) {
                self.passcodes
                    .insert(code.digits().to_owned(), pin.to_owned());
            }
        }
    }

    fn restore_passcode(&self, meeting: &mut MeetingInfo) {
        if meeting.passcode.is_none() {
            meeting.passcode = self.passcodes.get(&meeting.meeting_code).cloned();
        }
    }
}

impl AppMain for App {
    fn script_mod(vm: &mut ScriptVm) -> ScriptValue {
        makepad_widgets::script_mod(vm);
        hagency_meet_ui::script_mod(vm);
        self::script_mod(vm)
    }
    fn handle_event(&mut self, cx: &mut Cx, event: &Event) {
        match event {
            Event::Startup => self.send(cx, "boot", json!({})),
            #[cfg(target_arch = "wasm32")]
            Event::ToWasmMsg(ev) => {
                use makepad_widgets::makepad_wasm_bridge::ToWasm;
                if ev.id == wire::ToWasmMeetEvent::live_id() {
                    let msg = wire::ToWasmMeetEvent::read_to_wasm(&mut ev.as_ref());
                    if let Ok(value) = serde_json::from_slice(msg.data.as_slice()) {
                        self.receive(cx, value);
                    }
                }
                return;
            }
            Event::VideoTextureUpdated(_) => {
                let page = if self.state.page == Page::Stage {
                    id!(stage)
                } else {
                    id!(lobby)
                };
                self.ui.widget(cx, &[page]).redraw(cx);
            }
            Event::Actions(actions) => self.actions(cx, actions),
            _ => {}
        }
        self.ui.handle_event(cx, event, &mut Scope::empty());
    }
}

impl App {
    fn send(&self, cx: &mut Cx, cmd: &str, mut fields: Value) {
        fields["v"] = 1.into();
        fields["cmd"] = cmd.into();
        if cmd == "copy_text" {
            fields["canonical_invite"] = true.into();
        }
        fields["session_gen"] = self.state.generation.into();
        wire::send(cx, fields);
    }
    fn signal(&self, cx: &mut Cx, signal: Client) {
        self.send(cx, "ws_signal", json!({"signal":signal}));
    }
    fn page(&mut self, cx: &mut Cx, page: Page) {
        self.state.page = page;
        self.state.prompt = Prompt::None;
        for (id, visible) in [
            (id!(hub), page == Page::Hub),
            (id!(lobby), page == Page::Lobby),
            (id!(wait_page), page == Page::Waiting),
            (id!(stage), page == Page::Stage),
            (id!(dialogs), matches!(page, Page::Join | Page::Schedule)),
            (id!(join_dialog), page == Page::Join),
            (id!(schedule_dialog), page == Page::Schedule),
            (id!(banner), false),
        ] {
            self.ui.widget(cx, &[id]).set_visible(cx, visible);
        }
        if matches!(page, Page::Lobby | Page::Stage | Page::Hub) {
            self.send(cx, "set_route", json!({"code":self.state.code}));
        }
        self.ui.redraw(cx);
    }
    fn prompt(&mut self, cx: &mut Cx, text: &str, prompt: Prompt) {
        let label = match prompt {
            Prompt::None => "",
            Prompt::Share => "选择屏幕",
            Prompt::Unlock => "开启声音",
            Prompt::Copy(_) => "复制邀请",
            Prompt::Unmute => "开启麦克风",
        };
        self.state.prompt = prompt;
        self.ui.widget(cx, ids!(notice)).set_text(cx, text);
        let confirm = self.ui.widget(cx, ids!(confirm));
        confirm.set_visible(cx, !label.is_empty());
        confirm.set_text(cx, label);
        self.ui.widget(cx, ids!(banner)).set_visible(cx, true);
        self.ui.redraw(cx);
    }
    fn notice(&mut self, cx: &mut Cx, text: &str, error: bool) {
        match self.state.page {
            Page::Stage => self.stage(cx, |s, cx| s.show_toast(cx, text, error)),
            Page::Lobby => self.lobby(cx, |v, cx| v.show_toast(cx, text, error)),
            _ => self.prompt(cx, text, Prompt::None),
        }
    }
    fn stage(&self, cx: &mut Cx, f: impl FnOnce(&mut MeetingStageView, &mut Cx)) {
        if let Some(mut view) = self
            .ui
            .widget(cx, ids!(stage))
            .borrow_mut::<MeetingStageView>()
        {
            f(&mut view, cx)
        }
    }
    fn lobby(&self, cx: &mut Cx, f: impl FnOnce(&mut PreJoinLobbyView, &mut Cx)) {
        if let Some(mut view) = self
            .ui
            .widget(cx, ids!(lobby))
            .borrow_mut::<PreJoinLobbyView>()
        {
            f(&mut view, cx)
        }
    }
    fn hub(&mut self, cx: &mut Cx) {
        self.page(cx, Page::Hub);
        let hub = self.ui.widget(cx, ids!(hub));
        hub.widget(cx, ids!(use_pmi)).set_visible(cx, false);
        hub.widget(cx, ids!(pmi_card)).set_visible(cx, false);
        self.send(cx, "list_meetings", json!({}));
    }
    fn reset(&mut self, cx: &mut Cx, forget: bool) {
        if forget {
            self.send(cx, "leave_meeting", json!({}));
        }
        for key in self.state.videos.keys().cloned().collect::<Vec<_>>() {
            self.remove_video(cx, &key);
        }
        self.stage(cx, |s, cx| {
            s.set_screen_share_request(cx, None);
            s.set_host_passcode(cx, None);
            s.set_media(cx, false, false, false);
            s.set_screen_share_audio(cx, true, false);
            s.set_participants(cx, vec![]);
            s.set_waiting(cx, vec![]);
        });
        let prev = std::mem::take(&mut self.state);
        self.state = Session {
            generation: prev.generation + 1,
            name: prev.name,
            language: prev.language,
            passcodes: prev.passcodes,
            host_passcodes: prev.host_passcodes,
            agents: prev.agents,
            devices: prev.devices,
            quality: prev.quality,
            ..Default::default()
        };
        for agent in &mut self.state.agents {
            agent.active = false;
        }
        self.hub(cx);
    }
    fn open_lobby(&mut self, cx: &mut Cx, raw: &str, pin: Option<&str>, preview: bool) -> bool {
        let Ok(code) = MeetingCode::parse(raw) else {
            self.notice(cx, "请核对 9 位会议号", true);
            return false;
        };
        self.state.code = code.digits().into();
        self.page(cx, Page::Lobby);
        self.lobby(cx, |v, cx| {
            v.set_meeting_code(cx, &self.state.code);
            v.set_display_name(cx, &self.state.name);
            v.widget(cx, ids!(passcode))
                .set_text(cx, pin.unwrap_or_default());
            v.widget(cx, ids!(heading)).set_text(cx, "入会准备");
            v.set_devices_enabled(cx, self.state.mic, self.state.camera);
        });
        if preview {
            self.send(cx, "preview_meeting", json!({"code":self.state.code}));
        }
        true
    }
    fn join(&mut self, cx: &mut Cx, pin: &str, trusted: bool) {
        if self.state.name.trim().is_empty() {
            self.notice(cx, "请输入参会昵称", true);
            return;
        }
        if validate_passcode(pin) {
            self.state
                .passcodes
                .insert(self.state.code.clone(), pin.to_owned());
        } else if !trusted {
            self.notice(cx, "请输入 6 位数字入会密码", true);
            return;
        }
        self.send(cx, "unlock_audio", json!({}));
        self.send(
            cx,
            "set_storage",
            json!({"key":"name","value":self.state.name}),
        );
        self.send(
            cx,
            "join_meeting",
            json!({
                "code": self.state.code,
                "display_name": self.state.name,
                "passcode": pin,
                "use_resume": self.state.resume
            }),
        );
        self.state.resume = false;
        self.page(cx, Page::Waiting);
        self.ui
            .widget(cx, ids!(progress))
            .set_text(cx, "正在连接会议…");
    }
}
