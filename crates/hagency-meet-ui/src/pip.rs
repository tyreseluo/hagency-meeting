use crate::{common::MOBILE, video::tile, FrameError, MeetUiAction, VideoTexture};
use hagency_meet_proto::ParticipantSummary;
use hagency_rtc::DecodedVideoFrame;
use makepad_widgets::*;

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*
    mod.widgets.MeetingMiniPipViewBase = #(MeetingMiniPipView::register_widget(vm))
    mod.widgets.MeetingMiniPipView = set_type_default() do mod.widgets.MeetingMiniPipViewBase {
        width: Fill height: Fill flow: Down show_bg: true
        draw_bg +: {pixel: fn(){
            let g = Sdf2d.viewport(self.pos*self.rect_size)
            g.box(0.5,0.5,self.rect_size.x-1.,self.rect_size.y-1.,5.)
            g.fill_keep(#x101722) g.stroke(#x334257,1.)
            return g.result
        }}
        speaker := MeetTile{draw_bg +: {corner: 5.}}
        controls := View{
            width: Fill height: Fit
            buttons := View{
                width: Fill height: Fit
                mute := StageButton{height: 48 width: Fill text: "静音" padding: 0}
                hangup := MeetDanger{width: Fill text: "挂断" padding: 0}
            }
            restore := StagePrimary{width: Fill text: "还原大窗" padding: 0}
        }
    }
}

#[derive(Default)]
pub(crate) struct Placement {
    pub pos: Option<Vec2d>,
    pub drag: Option<Vec2d>,
    bounds: Rect,
    right: bool,
}
impl Placement {
    pub fn layout(&mut self, viewport: Rect) -> Rect {
        let size = dvec2(viewport.size.x.min(132.), viewport.size.y.min(188.));
        let span = viewport.size - size;
        let gap = dvec2(8.0f64.min(span.x * 0.5), 8.0f64.min(span.y * 0.5));
        self.bounds = Rect {
            pos: viewport.pos + gap,
            size: span - gap * 2.,
        };
        if self.pos.is_none() {
            self.right = true;
        }
        let mut pos = self.pos.unwrap_or(self.bounds.pos + dvec2(0., 32.));
        if self.drag.is_none() {
            pos.x = self.bounds.pos.x + if self.right { self.bounds.size.x } else { 0. };
        }
        self.place(pos);
        Rect {
            pos: self.pos.unwrap(),
            size,
        }
    }
    fn place(&mut self, pos: Vec2d) {
        let lo = self.bounds.pos;
        let hi = lo + self.bounds.size;
        self.pos = Some(dvec2(pos.x.clamp(lo.x, hi.x), pos.y.clamp(lo.y, hi.y)));
    }
    pub fn down(&mut self, at: Vec2d) {
        self.drag = self.pos.map(|p| at - p);
    }
    pub fn motion(&mut self, at: Vec2d) {
        if let Some(offset) = self.drag {
            self.place(at - offset);
        }
    }
    pub fn up(&mut self, at: Vec2d) {
        self.motion(at);
        if self.drag.take().is_some() {
            let mut pos = self.pos.unwrap();
            self.right = pos.x >= self.bounds.pos.x + self.bounds.size.x * 0.5;
            pos.x = self.bounds.pos.x + if self.right { self.bounds.size.x } else { 0. };
            self.place(pos);
        }
    }
}

#[derive(Script, ScriptHook, Widget)]
pub struct MeetingMiniPipView {
    #[source]
    source: ScriptObjectRef,
    #[deref]
    view: View,
    #[rust]
    placement: Placement,
    #[rust]
    overlay: Option<bool>,
    #[rust]
    draggable: bool,
    #[rust]
    muted: bool,
    #[rust]
    speaker: Option<ParticipantSummary>,
    #[rust]
    camera: VideoTexture,
}
impl MeetingMiniPipView {
    /// By default mobile devices use a full-parent overlay. On desktop the
    /// secondary window owns positioning and the widget fills its client area.
    pub fn set_overlay(&mut self, cx: &mut Cx, overlay: bool) {
        self.overlay = Some(overlay);
        self.redraw(cx);
    }
    pub fn set_speaker(&mut self, cx: &mut Cx, who: ParticipantSummary) {
        if self
            .speaker
            .as_ref()
            .is_none_or(|p| p.peer_id != who.peer_id)
            || who.video_muted
        {
            self.camera = VideoTexture::default();
        }
        self.speaker = Some(who);
        self.redraw(cx);
    }
    pub fn set_frame(&mut self, cx: &mut Cx, frame: &DecodedVideoFrame) -> Result<(), FrameError> {
        if !frame.is_screen_share
            && self
                .speaker
                .as_ref()
                .is_some_and(|p| p.peer_id == frame.peer_id && !p.video_muted)
        {
            self.camera.upload_nv12(cx, frame)?;
            self.redraw(cx);
        }
        Ok(())
    }
    pub fn set_muted(&mut self, cx: &mut Cx, muted: bool) {
        self.muted = muted;
        self.widget(cx, ids!(mute))
            .set_text(cx, if muted { "取消静音" } else { "静音" });
    }
}
impl Widget for MeetingMiniPipView {
    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        self.draggable = self.overlay.unwrap_or(MOBILE);
        let walk = if self.draggable {
            let mut rect = cx.peek_walk_turtle(walk);
            let i = cx.display_context.safe_area_insets;
            rect.pos += dvec2(i.left, i.top);
            rect.size = dvec2(
                (rect.size.x - i.left - i.right).max(0.),
                (rect.size.y - i.top - i.bottom).max(0.),
            );
            Walk::abs_rect(self.placement.layout(rect))
        } else {
            walk
        };
        if let Some(mut controls) = self.view(cx, ids!(controls)).borrow_mut() {
            controls.layout.flow = if self.draggable {
                Flow::Down
            } else {
                Flow::right()
            };
            controls.walk.height = Size::Fixed(if self.draggable { 96. } else { 48. });
        }
        if let Some(mut buttons) = self.view(cx, ids!(buttons)).borrow_mut() {
            buttons.walk.width = if self.draggable {
                Size::fill()
            } else {
                Size::Fixed(cx.peek_walk_turtle(walk).size.x * 0.62)
            };
        }
        let speaker = self.view(cx, ids!(speaker));
        tile(
            cx,
            &speaker,
            self.speaker.as_ref(),
            Some(&self.camera),
            false,
            Default::default(),
        );
        self.view.draw_walk(cx, scope, walk)
    }
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        if self.draggable {
            match event.hits(cx, self.view(cx, ids!(speaker)).area()) {
                Hit::FingerDown(e) => self.placement.down(e.abs),
                Hit::FingerMove(e) => {
                    self.placement.motion(e.abs);
                    self.redraw(cx);
                }
                Hit::FingerUp(e) => {
                    self.placement.up(e.abs);
                    self.redraw(cx);
                }
                _ => {}
            }
        }
        self.view.handle_event(cx, event, scope);
        if let Event::Actions(a) = event {
            if self.button(cx, ids!(mute)).clicked(a) {
                self.set_muted(cx, !self.muted);
                cx.action(MeetUiAction::SetMicrophone(!self.muted));
            }
            if self.button(cx, ids!(restore)).clicked(a) {
                cx.action(MeetUiAction::RestoreFromPiP);
            }
            if self.button(cx, ids!(hangup)).clicked(a) {
                cx.action(MeetUiAction::LeaveOrEndMeeting { end_for_all: false });
            }
        }
    }
}
