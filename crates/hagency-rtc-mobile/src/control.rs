use crate::ring::{MediaRings, Source, SAMPLE_RATE};
use crate::rotation::{
    normalize_rotation, FoldPosture, Geometry, Lifecycle, MobileThermalPolicy, ThermalState,
};
use crate::{AudioOutputRoute, CameraFacing, PlatformMediaBackend};
use serde_json::{json, Value};
use std::{
    collections::VecDeque,
    sync::{Mutex, MutexGuard},
};

#[derive(Clone, Copy)]
pub(crate) struct Profile {
    pub name: &'static str,
    pub camera: &'static str,
    pub screen: &'static str,
    pub codec: &'static str,
    pub audio: &'static str,
    pub mode: &'static str,
    pub processing: &'static str,
    pub route: &'static str,
    pub background: &'static str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MobileState {
    pub in_call: bool,
    pub facing: CameraFacing,
    pub camera_on: bool,
    pub screen_on: bool,
    pub mic_muted: bool,
    pub route: AudioOutputRoute,
    pub policy: MobileThermalPolicy,
}

impl Default for MobileState {
    fn default() -> Self {
        Self {
            in_call: false,
            facing: CameraFacing::Front,
            camera_on: false,
            screen_on: false,
            mic_muted: true,
            route: AudioOutputRoute::Speaker,
            policy: MobileThermalPolicy::default(),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Input {
    Camera,
    Screen,
    Mic,
}
impl Input {
    fn name(self) -> &'static str {
        match self {
            Self::Camera => "camera",
            Self::Screen => "screen",
            Self::Mic => "microphone",
        }
    }
    fn request_key(self) -> &'static str {
        match self {
            Self::Camera => "ask_camera",
            Self::Screen => "ask_screen",
            Self::Mic => "ask_microphone",
        }
    }
    fn slot(self) -> usize {
        self as usize
    }
}

struct Command {
    key: &'static str,
    spec: String,
    permission: Option<Input>,
}

#[derive(Default)]
struct Control {
    state: MobileState,
    serial: u64,
    pending: [Option<(u64, bool)>; 3],
    commands: VecDeque<Command>,
    starts: [Option<u64>; 3],
    resume_camera: bool,
}

impl Control {
    /// A burst of UI changes before the next native poll needs only the
    /// latest value per device, never a backlog of obsolete starts.
    fn enqueue(&mut self, key: &'static str, mut spec: Value, permission: Option<Input>) {
        self.commands.retain(|c| c.key != key);
        self.serial += 1;
        spec["id"] = json!(self.serial.to_string());
        if let Some(input) = permission {
            self.pending[input.slot()] = Some((self.serial, false));
        }
        self.commands.push_back(Command {
            key,
            spec: spec.to_string(),
            permission,
        });
    }
    fn take(&mut self) -> String {
        let Some(cmd) = self.commands.pop_front() else {
            return String::new();
        };
        if let Some(input) = cmd.permission {
            if let Some(p) = self.pending[input.slot()].as_mut() {
                p.1 = true;
            }
        }
        cmd.spec
    }
}

pub struct MobileBackend {
    profile: Profile,
    control: Mutex<Control>,
    pub rings: MediaRings,
}

impl MobileBackend {
    pub(crate) fn new(profile: Profile) -> Self {
        Self {
            profile,
            control: Mutex::default(),
            rings: MediaRings::default(),
        }
    }
    fn lock(&self) -> MutexGuard<'_, Control> {
        self.control.lock().unwrap_or_else(|e| e.into_inner())
    }
    pub fn state(&self) -> MobileState {
        self.lock().state
    }
    pub fn take_command_json(&self) -> String {
        self.lock().take()
    }

    /// Size includes the trailing NUL. Short buffers leave the command queued.
    pub(crate) fn copy_command(&self, out: &mut [u8]) -> usize {
        let mut c = self.lock();
        let Some(cmd) = c.commands.front() else {
            return 0;
        };
        let n = cmd.spec.len() + 1;
        if out.len() >= n {
            out[..n - 1].copy_from_slice(cmd.spec.as_bytes());
            out[n - 1] = 0;
            c.take();
        }
        n
    }

    fn audio(&self, c: &mut Control) {
        let p = self.profile;
        c.enqueue("audio", json!({"type":"audio","enabled":c.state.in_call,"api":p.audio,
            "mode":p.mode,"processing":p.processing,"sampleRate":SAMPLE_RATE,"channels":1,"aec":true,"agc":true,"ns":true}),None);
    }

    fn codec(&self, c: &mut Control) {
        let decode = c.state.in_call && c.state.policy.budget().max_tiles > 0;
        self.rings.decoding(decode);
        c.enqueue(
            "codec",
            json!({"type":"codec","enabled":c.state.in_call,"api":self.profile.codec,
            "mime":"video/avc","format":"annex_b","pixels":"NV12","hardware":true,"decode":decode}),
            None,
        );
    }

    fn route(&self, c: &mut Control, route: AudioOutputRoute) {
        c.state.route = route;
        let name = match route {
            AudioOutputRoute::Speaker => "speaker",
            AudioOutputRoute::Earpiece => "earpiece",
            AudioOutputRoute::Headphones => "headphones",
            AudioOutputRoute::Bluetooth => "bluetooth",
        };
        c.enqueue(
            "route",
            json!({"type":"route","api":self.profile.route,"route":name}),
            None,
        );
    }

    fn background(&self, c: &mut Control) {
        c.enqueue("background",json!({"type":"background","api":self.profile.background,
            "enabled":c.state.in_call,"audioOnly":c.state.policy.lifecycle==Lifecycle::BackgroundAudio,
            "pip":c.state.policy.lifecycle==Lifecycle::PictureInPicture}),None);
    }

    fn start(&self, c: &mut Control) {
        if c.state.in_call {
            return;
        }
        c.state.in_call = true;
        self.rings.audio(false, true);
        self.audio(c);
        self.route(c, c.state.route);
        self.codec(c);
        self.background(c);
    }
    pub fn start_call(&self) {
        self.start(&mut self.lock());
    }
    pub fn end_call(&self) {
        let mut c = self.lock();
        if !c.state.in_call {
            return;
        }
        c.commands.clear();
        c.pending = [None; 3];
        c.resume_camera = false;
        for input in [Input::Camera, Input::Screen, Input::Mic] {
            self.apply(&mut c, input, false);
        }
        c.state.in_call = false;
        self.rings.audio(false, false);
        self.codec(&mut c);
        self.audio(&mut c);
        self.background(&mut c);
        c.state.facing = CameraFacing::Front;
        c.state.route = AudioOutputRoute::Speaker;
    }

    fn apply(&self, c: &mut Control, input: Input, enabled: bool) {
        c.commands.retain(|cmd| cmd.permission != Some(input));
        let p = self.profile;
        let spec = match input {
            Input::Camera => {
                c.state.camera_on = enabled;
                self.rings.capture(Source::Camera, enabled, c.state.facing);
                json!({"type":"camera","api":p.camera,"enabled":enabled,"facing":if c.state.facing==CameraFacing::Front {"front"} else {"back"},"pixels":"NV12"})
            }
            Input::Screen => {
                c.state.screen_on = enabled;
                self.rings.capture(Source::Screen, enabled, c.state.facing);
                json!({"type":"screen","api":p.screen,"enabled":enabled,"foregroundService":p.name=="android","pixels":"NV12"})
            }
            Input::Mic => {
                c.state.mic_muted = !enabled;
                self.rings.audio(true, enabled);
                json!({"type":"microphone","api":p.audio,"enabled":enabled,"mode":p.mode})
            }
        };
        c.enqueue(input.name(), spec, None);
        c.starts[input.slot()] = enabled.then_some(c.serial);
    }

    fn request(&self, input: Input, enabled: bool) -> Result<(), String> {
        let mut c = self.lock();
        if input == Input::Camera && !enabled {
            c.resume_camera = false;
        }
        if enabled && input != Input::Mic && c.state.policy.lifecycle == Lifecycle::BackgroundAudio
        {
            return Err("Video capture unavailable in audio-only mode".into());
        }
        let active = match input {
            Input::Camera => c.state.camera_on,
            Input::Screen => c.state.screen_on,
            Input::Mic => !c.state.mic_muted,
        };
        if enabled {
            if active || c.pending[input.slot()].is_some() {
                return Ok(());
            }
            self.start(&mut c);
            c.enqueue(
                input.request_key(),
                json!({"type":"permission","permission":input.name()}),
                Some(input),
            );
        } else if active || c.pending[input.slot()].take().is_some() {
            self.apply(&mut c, input, false);
        }
        Ok(())
    }

    /// Accept each polled permission exactly once. Late approvals after
    /// cancellation, hangup or backgrounding cannot turn a track back on.
    pub fn report_permission_result(&self, id: &str, granted: bool) -> bool {
        let mut c = self.lock();
        let Some(input) = [Input::Camera, Input::Screen, Input::Mic]
            .into_iter()
            .find(|i| c.pending[i.slot()].is_some_and(|(n, shown)| shown && n.to_string() == id))
        else {
            return false;
        };
        c.pending[input.slot()] = None;
        if granted {
            self.apply(&mut c, input, true);
        }
        true
    }

    /// Native capture failed, the system revoked permission or the user
    /// stopped recording in the OS UI. Ignore notifications for old devices.
    pub fn report_capture_stopped(&self, id: &str) -> bool {
        let mut c = self.lock();
        let Some(input) = [Input::Camera, Input::Screen, Input::Mic]
            .into_iter()
            .find(|i| c.starts[i.slot()].is_some_and(|n| n.to_string() == id))
        else {
            return false;
        };
        self.apply(&mut c, input, false);
        true
    }

    pub fn route_disconnected(&self, lost: AudioOutputRoute) {
        let mut c = self.lock();
        if c.state.route == lost
            && matches!(
                lost,
                AudioOutputRoute::Bluetooth | AudioOutputRoute::Headphones
            )
        {
            self.route(&mut c, AudioOutputRoute::Speaker);
        }
    }

    pub fn on_geometry(
        &self,
        width_pt: u32,
        height_pt: u32,
        posture: FoldPosture,
        degrees: i32,
    ) -> bool {
        if width_pt == 0 || height_pt == 0 {
            return false;
        }
        self.lock().state.policy.geometry = Geometry {
            width_pt,
            height_pt,
            posture,
            rotation_deg: normalize_rotation(degrees),
        };
        true
    }
    pub fn on_power(&self, thermal: ThermalState, battery_saver: bool) {
        let mut c = self.lock();
        let old = c.state.policy.budget();
        c.state.policy.thermal = thermal;
        c.state.policy.battery_saver = battery_saver;
        if c.state.in_call && (old.max_tiles == 0) != (c.state.policy.budget().max_tiles == 0) {
            self.codec(&mut c);
        }
    }
    pub fn on_lifecycle(&self, lifecycle: Lifecycle) {
        let mut c = self.lock();
        let old = c.state.policy.lifecycle;
        if old == lifecycle {
            return;
        }
        c.state.policy.lifecycle = lifecycle;
        if !c.state.in_call {
            return;
        }
        if lifecycle == Lifecycle::BackgroundAudio {
            c.resume_camera = c.state.camera_on;
            for input in [Input::Camera, Input::Screen] {
                c.pending[input.slot()] = None;
                self.apply(&mut c, input, false);
            }
            self.codec(&mut c);
        } else if old == Lifecycle::BackgroundAudio {
            self.codec(&mut c);
            if std::mem::take(&mut c.resume_camera) {
                self.apply(&mut c, Input::Camera, true);
            }
        }
        self.background(&mut c);
    }
}

impl PlatformMediaBackend for MobileBackend {
    fn platform_name(&self) -> &'static str {
        self.profile.name
    }
    fn supports_camera_flip(&self) -> bool {
        true
    }
    fn set_camera_enabled(&self, enabled: bool) -> Result<(), String> {
        self.request(Input::Camera, enabled)
    }
    fn set_screen_share_enabled(&self, enabled: bool) -> Result<(), String> {
        self.request(Input::Screen, enabled)
    }
    fn set_microphone_muted(&self, muted: bool) -> Result<(), String> {
        self.request(Input::Mic, !muted)
    }
    fn flip_camera(&self) -> Result<CameraFacing, String> {
        let mut c = self.lock();
        c.state.facing = if c.state.facing == CameraFacing::Front {
            CameraFacing::Back
        } else {
            CameraFacing::Front
        };
        if c.state.camera_on {
            self.apply(&mut c, Input::Camera, true);
        }
        Ok(c.state.facing)
    }
    fn set_audio_route(&self, route: AudioOutputRoute) -> Result<(), String> {
        let mut c = self.lock();
        self.start(&mut c);
        self.route(&mut c, route);
        Ok(())
    }
}
