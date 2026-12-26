use crate::{video::tile, DeviceKind, FrameError, MeetUiAction, VideoTexture};
use hagency_rtc::DecodedVideoFrame;
use makepad_widgets::*;

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*
    mod.widgets.PreJoinLobbyViewBase = #(PreJoinLobbyView::register_widget(vm))
    mod.widgets.PreJoinLobbyView = set_type_default() do mod.widgets.PreJoinLobbyViewBase {
        width: Fill height: Fill
        ScrollYView{width: Fill height: Fill align: Align{x: 0.5}
            form := View{
                width: Fill height: Fit padding: 16 flow: Down spacing: 12
                MeetTitle{text: "入会准备"}
                preview := MeetTile{}
                MeetNote{text: "麦克风音量"}
                meter := View {
                    width: Fill height: 8 show_bg: true
                    draw_bg +: {
                        level: instance(0.0)
                        pixel: fn() {
                            let sdf = Sdf2d.viewport(self.pos * self.rect_size)
                            sdf.box(0.,0.,self.rect_size.x,self.rect_size.y,4.)
                            sdf.fill(#x0F766E30.mix(#x10b981,step(self.pos.x,self.level)))
                            return sdf.result
                        }
                    }
                }
                View{height: Fit spacing: 6
                    mic := MeetButton{width: Fill text: "麦克风" draw_bg +: {border_radius: 24}}
                    speaker := MeetButton{width: Fill text: "扬声器" draw_bg +: {border_radius: 24}}
                    camera := MeetButton{width: Fill text: "摄像头" draw_bg +: {border_radius: 24}}
                }
                audio_on := Toggle{text: "入会开启麦克风"}
                video_on := Toggle{text: "入会开启摄像头"}
                View{height: Fit spacing: 8
                    cancel := MeetButton{width: Fill text: "取消"}
                    enter := MeetPrimary{width: Fill text: "加入会议"}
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
    pub fn set_display_name(&mut self, cx: &mut Cx, name: &str) {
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
        let width = cx.peek_walk_turtle(walk).size.x.min(592.);
        if let Some(mut form) = self.view(cx, ids!(form)).borrow_mut() {
            form.walk.width = Size::Fixed(width);
        }
        let preview = self.view(cx, ids!(preview));
        if let Some(mut v) = preview.borrow_mut() {
            v.walk.height = Size::Fixed((width - 32.).max(0.) * 9. / 16.);
        }
        let camera = self
            .check_box(cx, ids!(video_on))
            .active(cx)
            .then_some(&self.camera);
        tile(cx, &preview, None, camera, false, Default::default());
        if let Some(mut meter) = self.view(cx, ids!(meter)).borrow_mut() {
            meter
                .draw_bg
                .set_dyn_instance(cx, id!(level), &[self.level]);
        }
        self.view.draw_walk(cx, scope, walk)
    }
}
