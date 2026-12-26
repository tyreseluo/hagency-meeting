use crate::{
    common::{Takeover, MOBILE},
    video::tile,
    FrameError, MeetUiAction, VideoTexture,
};
use hagency_meet_proto::ParticipantSummary;
use hagency_rtc::DecodedVideoFrame;
use makepad_widgets::*;

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*
    let Icon = ButtonFlat{
        width: 32 height: 32 padding: 0 margin: 0 text: ""
        draw_bg +: {
            kind: instance(0.) muted: instance(0.)
            pixel: fn(){
                let g = Sdf2d.viewport(self.pos*self.rect_size)
                let active = max(self.hover,self.down)
                let mut face = #x1E293B.mix(#x334155,active)
                if self.kind > 1.5 {face = #xC43245.mix(#xEF4444,self.hover).mix(#xA3182C,self.down)}
                else if self.kind > 0.5 {face = #x1E293B.mix(#x09616F,active)}
                else if self.muted > 0.5 {face = #x7F1D1DCC.mix(#x991B1B,active)}
                g.circle(16.,16.,16.) g.fill(face)
                if self.kind < 0.5 {
                    let ink = #xEDF2FA.mix(#xFCA5A5,self.muted)
                    g.box(13.,7.,6.,12.,1.5) g.stroke(ink,1.6)
                    g.move_to(9.,15.) g.line_to(10.,19.) g.line_to(13.,22.)
                    g.line_to(19.,22.) g.line_to(22.,19.) g.line_to(23.,15.) g.stroke(ink,1.6)
                    g.move_to(16.,22.) g.line_to(16.,25.) g.stroke(ink,1.6)
                    if self.muted > 0.5 {
                        g.move_to(7.,7.) g.line_to(25.,25.) g.stroke(face,4.)
                        g.move_to(7.,7.) g.line_to(25.,25.) g.stroke(#xEF4444,2.)
                    }
                } else if self.kind < 1.5 {
                    let ink = #xEDF2FA.mix(#fff,active)
                    g.move_to(17.,8.) g.line_to(24.,8.) g.line_to(24.,15.) g.stroke(ink,1.8)
                    g.move_to(24.,8.) g.line_to(18.,14.) g.stroke(ink,1.8)
                    g.move_to(15.,24.) g.line_to(8.,24.) g.line_to(8.,17.) g.stroke(ink,1.8)
                    g.move_to(8.,24.) g.line_to(14.,18.) g.stroke(ink,1.8)
                } else {
                    g.move_to(5.,18.) g.line_to(6.,15.) g.line_to(10.,12.)
                    g.line_to(16.,11.) g.line_to(22.,12.) g.line_to(26.,15.)
                    g.line_to(27.,18.) g.line_to(25.,20.) g.line_to(21.,18.)
                    g.line_to(21.,15.) g.line_to(16.,14.) g.line_to(11.,15.)
                    g.line_to(11.,18.) g.line_to(7.,20.) g.close_path() g.fill(#fff)
                }
                return g.result
            }
        }
    }
    mod.widgets.MeetingMiniPipViewBase = #(MeetingMiniPipView::register_widget(vm))
    mod.widgets.MeetingMiniPipView = set_type_default() do mod.widgets.MeetingMiniPipViewBase {
        width: Fill height: Fill flow: Overlay show_bg: true
        draw_bg +: {pixel: fn(){
            let g = Sdf2d.viewport(self.pos*self.rect_size)
            g.box(0.5,0.5,self.rect_size.x-1.,self.rect_size.y-1.,5.)
            g.fill_keep(#x101722) g.stroke(#x334257,1.)
            return g.result
        }}
        speaker := MeetTile{draw_bg +: {corner: 5.}}
        View{align: Align{x: 0.5} padding: Inset{top: 5}
            pip_share_bar := RoundedView{visible: false width: Fit height: 28 spacing: 4 padding: Inset{left: 5 right: 3} align: Align{y: 0.5}
                draw_bg +: {color: #x064E3BEB border_color: #x10B981 border_size: 1 border_radius: 3.0}
                RoundedView{width: 7 height: 7 draw_bg +: {color: #x34D399 border_radius: 2.0}}
                StageNote{width: Fit text: "共享中" draw_text +: {color: #fff text_style +: {font_size: 9}}}
                stop_share := MeetDanger{height: 22 width: 60 padding: 0 text: "停止共享" draw_text +: {text_style +: {font_size: 9}}}
            }
        }
        View{align: Align{x: 0.5 y: 0.88}
            hover_dock := RoundedView{
                visible: false width: Fit height: 44 spacing: 12 padding: Inset{left: 10 right: 10} align: Align{y: 0.5}
                draw_bg +: {color: #x0F172AE6 border_color: #x334257 border_size: 1 border_radius: 5.0}
                mute := Icon{}
                restore := Icon{draw_bg +: {kind: 1.}}
                hangup := Icon{draw_bg +: {kind: 2.}}
            }
        }
        takeover := SolidView{visible: false align: Center draw_bg +: {color: #x050B16B0}
            MeetPanel{width: Fill padding: 8 spacing: 6
                draw_bg +: {color: #x1B2636 border_color: #x334257 border_radius: 5.0}
                request_message := StageNote{max_lines: 2 text_overflow: TextOverflow.Ellipsis draw_text +: {color: #xEDF2FA}}
                View{height: Fit spacing: 4
                    reject := StageButton{width: Fill height: 32 padding: 0 text: "拒绝"}
                    approve := StagePrimary{width: Fill height: 32 padding: 0 text: "让出"}
                }
            }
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
    hovered: bool,
    #[rust]
    screen_sharing: bool,
    #[rust]
    request: Takeover,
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
        if let Some(mut button) = self.button(cx, ids!(mute)).borrow_mut() {
            button
                .draw_bg
                .set_dyn_instance(cx, id!(muted), &[if muted { 1. } else { 0. }]);
        }
        self.redraw(cx);
    }
    pub fn set_controls_hovered(&mut self, cx: &mut Cx, hovered: bool) {
        if self.hovered != hovered {
            self.hovered = hovered;
            self.widget(cx, ids!(hover_dock)).set_visible(cx, hovered);
            self.redraw(cx);
        }
    }
    pub fn is_controls_hovered(&self) -> bool {
        self.hovered
    }
    pub fn set_screen_sharing(&mut self, cx: &mut Cx, sharing: bool) {
        self.screen_sharing = sharing;
        self.widget(cx, ids!(pip_share_bar))
            .set_visible(cx, sharing);
        self.redraw(cx);
    }
    pub fn set_screen_share_request(&mut self, cx: &mut Cx, request: Option<(String, String)>) {
        self.request.set(cx, &mut self.view, request, true);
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
        if let Some(mut dock) = self.view(cx, ids!(hover_dock)).borrow_mut() {
            let compact = cx.peek_walk_turtle(walk).size.x < 150.;
            let pad = if compact { 5. } else { 10. };
            dock.layout.spacing = if compact { 6. } else { 12. };
            dock.layout.padding = Inset {
                left: pad,
                right: pad,
                ..Default::default()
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
        if self.request.handle(cx, &mut self.view, event, scope) {
            return;
        }
        // Give the overlay buttons first refusal before starting a drag.
        self.view.handle_event(cx, event, scope);
        let area = self.view(cx, ids!(speaker)).area();
        match event.hits(cx, area) {
            Hit::FingerHoverIn(_) => self.set_controls_hovered(cx, true),
            Hit::FingerHoverOut(e) => self.set_controls_hovered(cx, area.rect(cx).contains(e.abs)),
            Hit::FingerDown(e) if self.draggable => self.placement.down(e.abs),
            Hit::FingerMove(e) => {
                if !e.device.is_touch() {
                    self.set_controls_hovered(cx, true);
                }
                if self.draggable {
                    self.placement.motion(e.abs);
                    self.redraw(cx);
                }
            }
            Hit::FingerUp(e) => {
                if self.draggable {
                    self.placement.up(e.abs);
                    self.redraw(cx);
                }
                if !e.cancelled
                    && (MOBILE || e.device.is_touch())
                    && (e.abs - e.abs_start).length() < 8.
                {
                    self.set_controls_hovered(cx, !self.hovered);
                }
            }
            _ => {}
        }
        match event {
            Event::MouseLeave(_) => self.set_controls_hovered(cx, false),
            Event::MouseMove(e) if self.placement.drag.is_none() => {
                self.set_controls_hovered(cx, area.rect(cx).contains(e.abs))
            }
            _ => {}
        }
        if let Event::Actions(a) = event {
            if self.screen_sharing && self.button(cx, ids!(stop_share)).clicked(a) {
                cx.action(MeetUiAction::SetScreenSharing(false));
            }
            if !self.hovered {
                return;
            }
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
