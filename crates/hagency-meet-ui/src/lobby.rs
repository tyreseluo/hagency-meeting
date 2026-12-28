use crate::{
    common::{is_mobile_width, ToastState},
    video::tile,
    DeviceKind, FrameError, MeetUiAction, VideoTexture,
};
use hagency_rtc::DecodedVideoFrame;
use makepad_widgets::*;

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*
    let PreviewTool = StageToolBtn {
        width: 36 height: 36 padding: 0 text: ""
        draw_icon +: {color: #xF87171}
        draw_bg +: {preview: 1. off_state: 1.}
    }
    let Device = MeetButton {
        width: Fill height: 36 padding: Inset{left: 7 right: 6} spacing: 5
        icon_walk: Walk{width: 16 height: 16}
        icon_end_walk: Walk{width: 12 height: 12}
        draw_icon +: {color: #x09616F}
        draw_icon_end +: {svg: MeetGlyph.chevron_down color: #x09616F}
        label_walk: Walk{width: Fill height: Fit}
        label_align: Align{x: 0.0 y: 0.5}
        draw_text +: {max_lines: 1 text_overflow: TextOverflow.Ellipsis text_style +: {font_size: 10.5}}
        draw_bg +: {
            opened: instance(0.)
            pixel: fn(){
                let size = self.rect_size
                let g = Sdf2d.viewport(self.pos * size)
                g.box(0.5,0.5,size.x-1.,size.y-1.,4.5)
                g.fill_keep(#xF3F6FA.mix(#xE7EEF6,self.hover))
                g.stroke(#xD2DCE8.mix(#x09616F,max(self.hover,self.opened)),1.+self.opened*0.5)
                return g.result
            }
        }
    }
    mod.widgets.MeetDeviceChoice = MeetButton{
        width: Fill height: 36 align: Align{x: 0. y: 0.5}
        label_walk: Walk{width: Fill height: Fit}
        draw_text +: {max_lines: 1 text_overflow: TextOverflow.Ellipsis}
        draw_bg +: {
            selected: instance(0.)
            pixel: fn(){
                let g = Sdf2d.viewport(self.pos*self.rect_size)
                g.box(0.,0.,self.rect_size.x,self.rect_size.y,4.)
                g.fill(#fff.mix(#xEEF2F7,self.hover).mix(#xDDF0F2,self.selected))
                return g.result
            }
        }
    }
    mod.widgets.MeetSelectedChoice = mod.widgets.MeetDeviceChoice {
        icon_walk: Walk{width: 15 height: 15} draw_icon +: {svg: MeetGlyph.check color: #x09616F}
        draw_text +: {color: #x09616F text_style: theme.font_bold{font_size: 11}}
        draw_bg +: {selected: 1.}
    }
    mod.widgets.PreJoinLobbyViewBase = #(PreJoinLobbyView::register_widget(vm))
    mod.widgets.PreJoinLobbyView = set_type_default() do mod.widgets.PreJoinLobbyViewBase {
        width: Fill height: Fill flow: Overlay show_bg: true
        draw_bg +: {pixel: fn(){return #xEEF2F7}}
        viewport := ScrollYView{width: Fill height: Fill flow: Down align: Align{x: 0.5}
            columns := View{
                width: Fill height: Fit spacing: 32
                studio := View{
                    width: Fill height: Fit flow: Down spacing: 16
                    preview_layer := View{width: Fill height: 300 flow: Overlay align: Align{x: 0.5 y: 1.}
                        preview := MeetTile{caption +: {padding: Inset{left: 9 right: 100 top: 9 bottom: 9}}}
                        preview_controls := View{
                            width: Fill height: Fill align: Align{x: 1.0 y: 1.0} padding: 10 spacing: 8
                            preview_mic := PreviewTool{draw_icon.svg: MeetGlyph.mic_off}
                            preview_cam := PreviewTool{draw_icon.svg: MeetGlyph.video_off}
                        }
                        device_menu := MeetPanel{
                            visible: false width: Fill height: 140 padding: 10 spacing: 6
                            draw_bg +: {border_radius: 6.0}
                            View{height: Fit align: Align{y: 0.5}
                                device_title := MeetTitle{draw_text +: {text_style +: {font_size: 12}}}
                                close_devices := MeetButton{height: 28 text: "关闭"}
                            }
                            device_scroll := ScrollYView{height: Fill
                                device_rows := View{height: Fit flow: Down spacing: 3}
                            }
                        }
                    }
                    View{height: Fit spacing: 14 align: Align{y: 0.5}
                        MeetNote{width: Fit text: "麦克风音量"}
                        meter := View {
                            width: Fill height: 8 show_bg: true
                            draw_bg +: {
                                level: instance(0.0)
                                pixel: fn() {
                                    let sdf = Sdf2d.viewport(self.pos * self.rect_size)
                                    sdf.box(0.,0.,self.rect_size.x,self.rect_size.y,4.)
                                    sdf.fill(#x09616F30.mix(#x10B981,step(self.pos.x,self.level)))
                                    return sdf.result
                                }
                            }
                        }
                    }
                    devices := View{height: Fit spacing: 8
                        audio_devices := View{height: Fit spacing: 8
                            mic := Device{text: "麦克风" draw_icon.svg: MeetGlyph.mic}
                            speaker := Device{text: "扬声器" draw_icon.svg: MeetGlyph.volume_2}
                        }
                        camera := Device{text: "摄像头" draw_icon.svg: MeetGlyph.video}
                    }
                }
                form := MeetPanel {
                    width: 340 padding: 22 spacing: 12
                    draw_bg +: {border_radius: 7.5}
                    heading := MeetTitle {max_lines: 2 flow: Flow.Right{wrap: true} text: "入会准备" draw_text +: {text_style +: {font_size: 17}}}
                    meeting_code_badge := MeetNote {text: "" visible: false draw_text +: {color: #x09616F}}
                    View{height: Fit flow: Down spacing: 6
                        MeetNote{text: "参会昵称"}
                        display_name := MeetInput {empty_text: "输入您的参会昵称"}
                    }
                    passcode_group := View {height: Fit flow: Down spacing: 6
                        MeetNote{text: "入会密码"}
                        passcode := MeetInput {is_password: true input_mode: mod.ime.InputMode.Numeric empty_text: "输入 6 位入会密码"}
                    }
                    SolidView{width: Fill height: 1 draw_bg +: {color: #xDCE3EC}}
                    audio_on := MeetToggle{text: "入会时开启麦克风"}
                    video_on := MeetToggle{text: "入会时开启摄像头"}
                    View{height: Fit spacing: 10
                        cancel := MeetButton{width: 96 height: 42 text: "取消"}
                        enter := MeetPrimary{width: Fill height: 42 text: "加入会议"}
                    }
                }
            }
        }
        toast := MeetToast{}
    }
}

#[derive(Default)]
struct Devices {
    choices: [Vec<String>; 3],
    selected: [usize; 3],
    open: Option<DeviceKind>,
    rows: Vec<WidgetRef>,
}
fn device(kind: DeviceKind) -> (LiveId, &'static str) {
    match kind {
        DeviceKind::Microphone => (id!(mic), "麦克风"),
        DeviceKind::Speaker => (id!(speaker), "扬声器"),
        DeviceKind::Camera => (id!(camera), "摄像头"),
    }
}
#[derive(Script, ScriptHook, Widget)]
pub struct PreJoinLobbyView {
    #[source]
    source: ScriptObjectRef,
    #[deref]
    view: View,
    #[rust]
    camera: VideoTexture,
    #[rust]
    camera_disabled: bool,
    #[rust]
    level: f32,
    #[rust]
    target: f32,
    #[rust]
    animation: NextFrame,
    #[rust]
    devices: Devices,
    #[rust]
    toast: ToastState,
}
impl PreJoinLobbyViewRef {
    pub fn set_local_external_video(&self, cx: &mut Cx, frame: Option<(Texture, u32, u32)>) {
        if let Some(mut lobby) = self.borrow_mut() {
            lobby.set_local_external_video(cx, frame);
        }
    }
}

impl PreJoinLobbyView {
    pub fn show_toast(&mut self, cx: &mut Cx, message: &str, is_error: bool) {
        self.toast.show(cx, &mut self.view, message, is_error);
    }
    pub fn set_device_options(
        &mut self,
        cx: &mut Cx,
        kind: DeviceKind,
        mut options: Vec<String>,
        selected: usize,
    ) {
        let i = kind as usize;
        if options.is_empty() {
            options.push(format!("系统默认{}", device(kind).1));
        }
        let selected = selected.min(options.len() - 1);
        self.set_device_label(cx, kind, &options[selected]);
        if self.devices.choices[i] == options && self.devices.selected[i] == selected {
            return;
        }
        self.devices.choices[i] = options;
        self.devices.selected[i] = selected;
        if self.devices.open == Some(kind) {
            self.menu(cx, Some(kind));
        }
    }
    fn menu(&mut self, cx: &mut Cx, open: Option<DeviceKind>) {
        self.devices.open = open;
        self.widget(cx, ids!(preview_controls))
            .set_visible(cx, open.is_none());
        self.widget(cx, ids!(device_menu))
            .set_visible(cx, open.is_some());
        for kind in [
            DeviceKind::Microphone,
            DeviceKind::Speaker,
            DeviceKind::Camera,
        ] {
            let mut pill = self.widget(cx, &[device(kind).0]);
            if open == Some(kind) {
                script_apply_eval!(cx,pill,{draw_icon_end.svg: mod.widgets.MeetGlyph.chevron_up});
            } else {
                script_apply_eval!(cx,pill,{draw_icon_end.svg: mod.widgets.MeetGlyph.chevron_down});
            }
            if let Some(mut button) = self.button(cx, &[device(kind).0]).borrow_mut() {
                button.draw_bg.set_dyn_instance(
                    cx,
                    id!(opened),
                    &[if open == Some(kind) { 1. } else { 0. }],
                );
            }
        }
        self.devices.rows.clear();
        if let Some(kind) = open {
            let i = kind as usize;
            let title = device(kind).1;
            self.widget(cx, ids!(device_title))
                .set_text(cx, &format!("选择{title}"));
            if self.devices.choices[i].is_empty() {
                self.devices.choices[i].push(format!("系统默认{title}"));
            }
            for (idx, name) in self.devices.choices[i].iter().enumerate() {
                let selected = self.devices.selected[i] == idx;
                let row = cx.with_vm(|vm| {
                    let value = if selected {
                        script_eval!(vm,{use mod.widgets.* MeetSelectedChoice{}})
                    } else {
                        script_eval!(vm,{use mod.widgets.* MeetDeviceChoice{}})
                    };
                    WidgetRef::script_from_value(vm, value)
                });
                row.set_text(cx, name);
                self.devices.rows.push(row);
            }
            self.view(cx, ids!(device_scroll))
                .set_scroll_pos(cx, dvec2(0., 0.));
        }
        crate::common::replace_rows(
            cx,
            self.view(cx, ids!(device_rows)),
            self.devices.rows.clone(),
        );
        self.redraw(cx);
    }
    fn device_actions(&mut self, cx: &mut Cx, a: &Actions) {
        for kind in [
            DeviceKind::Microphone,
            DeviceKind::Speaker,
            DeviceKind::Camera,
        ] {
            if self.button(cx, &[device(kind).0]).clicked(a) {
                self.menu(cx, (self.devices.open != Some(kind)).then_some(kind));
                return;
            }
        }
        let Some(kind) = self.devices.open else {
            return;
        };
        if self.button(cx, ids!(close_devices)).clicked(a) {
            self.menu(cx, None);
        } else if let Some(index) = self
            .devices
            .rows
            .iter()
            .position(|row| row.as_button().clicked(a))
        {
            let name = self.devices.choices[kind as usize][index].clone();
            self.devices.selected[kind as usize] = index;
            self.set_device_label(cx, kind, &name);
            self.menu(cx, None);
            self.show_toast(cx, &format!("已切换至：{name}"), false);
            cx.action(MeetUiAction::PickDevice { kind, index });
        }
    }
    fn sync_preview_tool(&self, cx: &mut Cx, id: LiveId, on: bool) {
        crate::icons::media(cx, self.widget(cx, &[id]), id == id!(preview_cam), !on);
        if let Some(mut button) = self.button(cx, &[id]).borrow_mut() {
            button
                .draw_bg
                .set_dyn_instance(cx, id!(off_state), &[if on { 0. } else { 1. }]);
        }
    }
    pub fn set_devices_enabled(&mut self, cx: &mut Cx, microphone: bool, camera: bool) {
        self.camera_disabled = !camera;
        if !camera && (self.camera.is_external() || self.check_box(cx, ids!(video_on)).active(cx)) {
            self.camera = VideoTexture::default();
        }
        self.sync_preview_tool(cx, id!(preview_mic), microphone);
        self.sync_preview_tool(cx, id!(preview_cam), camera);
        self.check_box(cx, ids!(audio_on))
            .set_active(cx, microphone, Animate::No);
        self.check_box(cx, ids!(video_on))
            .set_active(cx, camera, Animate::No);
        self.redraw(cx);
    }
    pub fn set_device_label(&mut self, cx: &mut Cx, kind: DeviceKind, name: &str) {
        let id = device(kind).0;
        self.widget(cx, &[id]).set_text(cx, name);
    }
    pub fn set_meeting_code(&mut self, cx: &mut Cx, code: &str) {
        let badge = self.widget(cx, ids!(meeting_code_badge));
        let code = code.trim();
        let text = if code.is_empty() {
            String::new()
        } else {
            let code = hagency_meet_proto::MeetingCode::parse(code)
                .map(|v| v.formatted())
                .unwrap_or_else(|_| code.to_owned());
            format!("会议号：{code}")
        };
        badge.set_text(cx, &text);
        badge.set_visible(cx, !code.is_empty());
        self.redraw(cx);
    }
    pub fn set_display_name(&mut self, cx: &mut Cx, name: &str) {
        let field = self.widget(cx, ids!(display_name));
        if field.text() != name {
            field.set_text(cx, name);
        }
        self.update_preview_name(cx, name);
    }
    fn update_preview_name(&mut self, cx: &mut Cx, name: &str) {
        let name = if name.trim().is_empty() {
            "我"
        } else {
            name.trim()
        };
        self.widget(cx, ids!(initial))
            .set_text(cx, &name.chars().next().unwrap_or('我').to_string());
        self.widget(cx, ids!(name)).set_text(cx, name);
    }
    /// Bind the host's live video texture. No pixel data crosses into Wasm.
    pub fn set_local_external_video(&mut self, cx: &mut Cx, frame: Option<(Texture, u32, u32)>) {
        // Late callbacks must not restore a camera the user just disabled.
        self.camera = frame
            .filter(|_| !self.camera_disabled)
            .and_then(VideoTexture::external)
            .unwrap_or_default();
        self.redraw(cx);
    }

    pub fn set_frame(&mut self, cx: &mut Cx, frame: &DecodedVideoFrame) -> Result<(), FrameError> {
        self.camera.upload_nv12(cx, frame)?;
        self.redraw(cx);
        Ok(())
    }
    pub fn set_rgba(
        &mut self,
        cx: &mut Cx,
        width: usize,
        height: usize,
        rgba: &[u8],
    ) -> Result<(), FrameError> {
        self.camera.upload_rgba(cx, width, height, rgba)?;
        self.redraw(cx);
        Ok(())
    }
    pub fn set_microphone_level(&mut self, cx: &mut Cx, level: f32) {
        self.target = level.clamp(0., 1.);
        if !cx.next_frame_is_pending(self.animation) {
            self.animation = cx.new_next_frame();
        }
    }
}
impl Widget for PreJoinLobbyView {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        self.toast.event(cx, &mut self.view, event);
        self.view.handle_event(cx, event, scope);
        if self.animation.is_event(event).is_some() {
            self.level += (self.target - self.level) * 0.35;
            if (self.target - self.level).abs() > 0.005 {
                self.animation = cx.new_next_frame();
            } else {
                self.level = self.target;
            }
            self.redraw(cx);
        }
        if let Event::Actions(a) = event {
            if let Some(name) = self.text_input(cx, ids!(display_name)).changed(a) {
                self.update_preview_name(cx, &name);
            }
            let audio = self.check_box(cx, ids!(audio_on));
            let video = self.check_box(cx, ids!(video_on));
            for (toggle, tool) in [(&audio, id!(preview_mic)), (&video, id!(preview_cam))] {
                let on = if self.devices.open.is_none() && self.button(cx, &[tool]).clicked(a) {
                    let on = !toggle.active(cx);
                    toggle.set_active(cx, on, Animate::No);
                    on
                } else if let Some(on) = toggle.changed(a) {
                    on
                } else {
                    continue;
                };
                self.sync_preview_tool(cx, tool, on);
                if tool == id!(preview_cam) {
                    self.camera_disabled = !on;
                    if !on {
                        self.camera = VideoTexture::default();
                    }
                    cx.action(MeetUiAction::SetCamera(on));
                } else {
                    cx.action(MeetUiAction::SetMicrophone(on));
                }
                self.redraw(cx);
            }
            self.device_actions(cx, a);
            if self.button(cx, ids!(enter)).clicked(a) {
                cx.action(MeetUiAction::Join {
                    microphone: audio.active(cx),
                    camera: video.active(cx),
                });
            }
            if self.button(cx, ids!(cancel)).clicked(a) {
                cx.action(MeetUiAction::CancelPreJoin);
            }
        }
    }
    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        let size = cx.peek_walk_turtle(walk).size;
        let wide = size.x >= crate::common::WIDE;
        let pad = if wide { 28. } else { 16. };
        let width = (size.x - pad * 2.).clamp(0., if wide { 976. } else { 604. });
        if let Some(mut viewport) = self.view(cx, ids!(viewport)).borrow_mut() {
            viewport.layout.align.y = if wide && size.y >= 520. { 0.5 } else { 0. };
            viewport.layout.padding = Inset {
                top: pad,
                bottom: pad,
                ..Default::default()
            };
        }
        if let Some(mut columns) = self.view(cx, ids!(columns)).borrow_mut() {
            columns.walk.width = Size::Fixed(width);
            columns.layout.flow = if wide { Flow::right() } else { Flow::Down };
            columns.layout.align.y = if wide { 0.5 } else { 0. };
            columns.layout.spacing = if wide { 32. } else { 16. };
        }
        if let Some(mut form) = self.view(cx, ids!(form)).borrow_mut() {
            form.walk.width = if wide {
                Size::Fixed(340.)
            } else {
                Size::fill()
            };
        }
        self.toast.layout(cx, &self.view, size.x);
        let col_w = if wide { width - 372. } else { width };
        let preview_h = if wide {
            (col_w * 9. / 16.).min(340.)
        } else {
            (col_w * 9. / 16.).clamp(168., 300.)
        };
        if let Some(mut layer) = self.view(cx, ids!(preview_layer)).borrow_mut() {
            layer.walk.height = Size::Fixed(preview_h);
        }
        if let Some(mut menu) = self.view(cx, ids!(device_menu)).borrow_mut() {
            menu.walk.height =
                Size::Fixed((56. + self.devices.rows.len() as f64 * 39.).min(preview_h));
            menu.walk.width = Size::Fixed(col_w.min(390.));
        }
        let wrap = is_mobile_width(size.x) && size.x < 420.;
        if let Some(mut devices) = self.view(cx, ids!(devices)).borrow_mut() {
            devices.layout.flow = if wrap { Flow::Down } else { Flow::right() };
        }
        if let Some(mut audio) = self.view(cx, ids!(audio_devices)).borrow_mut() {
            audio.walk.width = if wrap {
                Size::fill()
            } else {
                Size::Fixed((col_w * 2. - 8.) / 3.)
            };
        }
        let preview = self.view(cx, ids!(preview));
        let camera = (self.camera.is_external() || self.check_box(cx, ids!(video_on)).active(cx))
            .then_some(&self.camera);
        tile(cx, &preview, None, camera, false, false, Default::default());
        if let Some(v) = preview.borrow() {
            crate::video::set_identity(
                cx,
                &v,
                &v.widget(cx, ids!(name)).text(),
                !self.check_box(cx, ids!(audio_on)).active(cx),
            );
        }
        if let Some(mut meter) = self.view(cx, ids!(meter)).borrow_mut() {
            meter
                .draw_bg
                .set_dyn_instance(cx, id!(level), &[self.level]);
        }
        self.view.draw_walk(cx, scope, walk)
    }
}
