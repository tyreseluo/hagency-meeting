use crate::{video::tile, DeviceKind, FrameError, MeetUiAction, VideoTexture};
use hagency_rtc::DecodedVideoFrame;
use makepad_widgets::*;

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*
    let Device = MeetButton {
        width: Fill height: 36 padding: Inset{left: 22}
        draw_text +: {text_style +: {font_size: 10.5}}
        draw_bg +: {
            kind: instance(0.)
            pixel: fn(){
                let size = self.rect_size
                let g = Sdf2d.viewport(self.pos * size)
                g.box(0.5,0.5,size.x-1.,size.y-1.,3.)
                g.fill_keep(#xE3EAF3.mix(#xD7E0EC,self.hover))
                g.stroke(#xC9D3E0.mix(#x09616F,self.hover),1.)
                let x = size.x*0.5-29.
                let ink = #x09616F
                if self.kind < 0.5 {
                    g.box(x-3.,10.,6.,10.,3.) g.stroke(ink,1.5)
                    g.move_to(x-6.,17.) g.line_to(x-5.,21.) g.line_to(x,23.) g.line_to(x+5.,21.) g.line_to(x+6.,17.) g.stroke(ink,1.5)
                    g.move_to(x,23.) g.line_to(x,26.) g.stroke(ink,1.5)
                } else if self.kind < 1.5 {
                    g.move_to(x-7.,15.) g.line_to(x-4.,15.) g.line_to(x+1.,11.) g.line_to(x+1.,25.)
                    g.line_to(x-4.,21.) g.line_to(x-7.,21.) g.close_path() g.stroke(ink,1.5)
                    g.move_to(x+4.,14.) g.line_to(x+6.,18.) g.line_to(x+4.,22.) g.stroke(ink,1.5)
                } else {
                    g.box(x-8.,13.,11.,10.,2.) g.stroke(ink,1.5)
                    g.move_to(x+3.,16.) g.line_to(x+8.,13.) g.line_to(x+8.,23.) g.line_to(x+3.,20.) g.stroke(ink,1.5)
                }
                return g.result
            }
        }
    }
    mod.widgets.PreJoinLobbyViewBase = #(PreJoinLobbyView::register_widget(vm))
    mod.widgets.PreJoinLobbyView = set_type_default() do mod.widgets.PreJoinLobbyViewBase {
        width: Fill height: Fill show_bg: true
        draw_bg +: {pixel: fn(){return #xEEF2F7}}
        viewport := ScrollYView{width: Fill height: Fill flow: Down align: Align{x: 0.5}
            columns := View{
                width: Fill height: Fit spacing: 32
                studio := View{
                    width: Fill height: Fit flow: Down spacing: 16
                    preview := MeetTile{draw_bg +: {corner: 4.}}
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
                    View{height: Fit spacing: 8
                        mic := Device{text: "麦克风"}
                        speaker := Device{text: "扬声器" draw_bg +: {kind: 1.}}
                        camera := Device{text: "摄像头" draw_bg +: {kind: 2.}}
                    }
                }
                form := MeetPanel {
                    width: 340 padding: 22 spacing: 12
                    draw_bg +: {border_radius: 4.0}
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
    level: f32,
    #[rust]
    target: f32,
    #[rust]
    animation: NextFrame,
}
impl PreJoinLobbyView {
    pub fn set_devices_enabled(&mut self, cx: &mut Cx, microphone: bool, camera: bool) {
        self.check_box(cx, ids!(audio_on))
            .set_active(cx, microphone, Animate::No);
        self.check_box(cx, ids!(video_on))
            .set_active(cx, camera, Animate::No);
        self.redraw(cx);
    }
    pub fn set_device_label(&mut self, cx: &mut Cx, kind: DeviceKind, name: &str) {
        let id = match kind {
            DeviceKind::Microphone => id!(mic),
            DeviceKind::Speaker => id!(speaker),
            DeviceKind::Camera => id!(camera),
        };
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
            if let Some(on) = audio.changed(a) {
                cx.action(MeetUiAction::SetMicrophone(on));
            }
            if let Some(on) = video.changed(a) {
                if !on {
                    self.camera = VideoTexture::default();
                }
                self.redraw(cx);
                cx.action(MeetUiAction::SetCamera(on));
            }
            for (id, kind) in [
                (id!(mic), DeviceKind::Microphone),
                (id!(speaker), DeviceKind::Speaker),
                (id!(camera), DeviceKind::Camera),
            ] {
                if self.button(cx, &[id]).clicked(a) {
                    cx.action(MeetUiAction::SelectDevice(kind));
                }
            }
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
        let preview = self.view(cx, ids!(preview));
        if let Some(mut v) = preview.borrow_mut() {
            let col_w = if wide { width - 372. } else { width };
            v.walk.height = Size::Fixed((col_w * 9. / 16.).min(340.));
        }
        let camera = self
            .check_box(cx, ids!(video_on))
            .active(cx)
            .then_some(&self.camera);
        tile(cx, &preview, None, camera, false, Default::default());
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
