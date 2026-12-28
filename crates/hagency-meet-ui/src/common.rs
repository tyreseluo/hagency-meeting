use hagency_meet_proto::{MeetingInfo, MeetingStatus};
use makepad_widgets::*;

pub const WIDE: f64 = 760.0;
pub const MOBILE: bool = cfg!(any(
    target_os = "android",
    target_os = "ios",
    target_env = "ohos"
));

pub fn is_mobile_width(width: f64) -> bool {
    MOBILE || width < 640.
}

script_mod! {
    use mod.prelude.widgets.*
    mod.widgets.MeetToast = View {
        width: Fill height: Fill visible: false align: Align{x: 0.5} padding: Inset{top: 12 left: 12 right: 12}
        RoundedView{width: Fit height: Fit padding: 12 spacing: 8 align: Align{y: 0.5}
            draw_bg +: {color: #x1B2636F5 border_radius: 3.0 border_size: 1 border_color: #x45546B}
            success := mod.widgets.Icon{icon_walk: Walk{width: 16 height: 16} draw_icon +: {svg: mod.widgets.MeetGlyph.check color: #x34D399}}
            warning := Label{padding: 0 text: "!" visible: false draw_text +: {color: #xFBBF24}}
            toast_text := Label{padding: 0 max_lines: 3 text_overflow: TextOverflow.Ellipsis draw_text +: {color: #xEDF2FA text_style +: {font_size: 11}}}
        }
    }
    mod.widgets.MeetButton = ButtonFlat{
        height: 48 margin: 0 padding: Inset{left: 8 right: 8}
        draw_text +: {
            text_style +: {font_size: 11}
            color: #x202B3C color_hover: #x09616F color_focus: #x09616F color_down: #x074E59
        }
        draw_bg +: {
            border_radius: 3.0
            pixel: fn() {
                let s = self.rect_size
                let g = Sdf2d.viewport(self.pos * s)
                g.box(0.5,0.5,s.x-1.,s.y-1.,self.border_radius)
                g.fill_keep(#xE3EAF3.mix(#xD7E0EC,self.hover).mix(#xDDF0F2,self.down))
                g.stroke(#xC9D3E0.mix(#x09616F,max(self.hover,self.focus)),1.)
                return g.result
            }
        }
    }
    mod.widgets.MeetPrimary = ButtonPrimary{
        height: 48 margin: 0 padding: Inset{left: 10 right: 10}
        draw_text +: {color: #fff color_hover: #fff color_down: #fff color_focus: #fff text_style: theme.font_bold {font_size: 11}}
        draw_bg +: {
            border_radius: 3.0 border_size: 0
            color: #x09616F color_default: #x09616F color_hover: #x0B7282 color_down: #x074E59 color_focus: #x074E59
        }
    }
    mod.widgets.MeetDanger = mod.widgets.MeetPrimary {
        draw_bg +: {color: #xC43245 color_default: #xC43245 color_hover: #xD93D52 color_down: #xA3182C color_focus: #xA3182C}
    }
    mod.widgets.MeetToggle = Toggle {
        margin: 0
        draw_text +: {color: #x202B3C color_hover: #x09616F color_active: #x09616F color_focus: #x09616F text_style +: {font_size: 11}}
        draw_bg +: {color_active: #x09616F border_color_active: #x09616F mark_color_active: #fff}
    }
    mod.widgets.MeetInput = TextInputFlat {
        draw_text +: {
            color: #x202B3C color_hover: #x202B3C color_focus: #x202B3C color_down: #x202B3C
            color_empty: #x5A677A color_empty_hover: #x5A677A color_empty_focus: #x5A677A
        }
        draw_bg +: {
            pixel: fn() {
                let s = self.rect_size
                let g = Sdf2d.viewport(self.pos * s)
                g.box(0.75,0.75,s.x-1.5,s.y-1.5,3.)
                g.fill_keep(#xE3EAF3.mix(#xD7E0EC,self.hover).mix(#fff,self.focus))
                g.stroke(#xC9D3E0.mix(#x09616F,max(self.hover,self.focus)),1.+0.5*self.focus)
                return g.result
            }
        }
        width: Fill height: 46 margin: 0
        padding: Inset{left: 12 right: 12 top: 12 bottom: 8}
    }
    mod.widgets.MeetTitle = Label {
        width: Fill padding: 0 max_lines: 1 flow: Right text_overflow: TextOverflow.Ellipsis
        draw_text +: {color: #x202B3C text_style: theme.font_bold{font_size: 15}}
    }
    mod.widgets.MeetNote = Label {
        width: Fill padding: 0
        draw_text +: {text_style +: {font_size: 10.5} color: #x5A677A}
    }
    mod.widgets.MeetPanel = RoundedView{
        width: Fill height: Fit flow: Down padding: 18 spacing: 10
        draw_bg +: {color: #fff border_radius: 4.0 border_size: 1 border_color: #xC9D3E0}
    }
    mod.widgets.MeetStatus = RoundedView {
        width: Fit height: 26 padding: Inset{left: 10 right: 10} spacing: 7
        draw_bg +: {color: #xDDF0F2 border_radius: 3.0} align: Align{y: 0.5}
        dot := RoundedView{width: 8 height: 8 draw_bg +: {color: #x3B82F6 border_radius: 2.0}}
        status := mod.widgets.MeetNote{width: Fit text: "待开始" draw_text +: {color: #x202B3C}}
    }
}

pub fn status(cx: &mut Cx, row: &WidgetRef, state: MeetingStatus, count: usize) {
    let (caption, color) = match state {
        MeetingStatus::Live => (
            format!("进行中 · {count} 人在会"),
            vec4(0.05, 0.74, 0.46, 1.0),
        ),
        MeetingStatus::Scheduled => ("待开始".into(), vec4(0.23, 0.51, 0.96, 1.0)),
        MeetingStatus::Ended => ("已结束".into(), vec4(0.62, 0.65, 0.69, 1.0)),
    };
    let mut dot = row.widget(cx, ids!(dot));
    script_apply_eval!(cx, dot, {draw_bg +: {color: #(color)}});
    row.widget(cx, ids!(status)).set_text(cx, &caption);
}

pub fn invite_text(meeting: &MeetingInfo) -> String {
    let mut text = format!(
        "{}\n会议号 {}\n{}",
        meeting.title,
        meeting.formatted_code,
        hagency_meet_proto::strip_pwd_from_join_url(&meeting.join_url)
    );
    if let Some(pass) = &meeting.passcode {
        text.push_str(&format!("\n入会密码 {pass}"));
    }
    text
}

pub fn copy_invite(cx: &mut Cx, meeting: &MeetingInfo) {
    #[cfg(target_arch = "wasm32")]
    cx.action(crate::CopyMeetingInvitation(invite_text(meeting)));
    #[cfg(not(target_arch = "wasm32"))]
    cx.copy_to_clipboard(&invite_text(meeting));
}

pub fn replace_rows(cx: &mut Cx, parent: ViewRef, rows: Vec<WidgetRef>) {
    if let Some(mut v) = parent.borrow_mut() {
        v.children.clear();
        v.children.extend(
            rows.into_iter()
                .enumerate()
                .map(|(i, row)| (LiveId(i as u64 + 1), row)),
        );
        cx.widget_tree_mark_dirty(v.widget_uid());
        v.redraw(cx);
    }
}

#[derive(Default)]
pub(crate) struct ToastState {
    timer: Timer,
}
impl ToastState {
    pub fn show(&mut self, cx: &mut Cx, view: &mut View, message: &str, error: bool) {
        if self.timer.0 != 0 {
            cx.stop_timer(self.timer);
            self.timer = Timer::default();
        }
        let toast = view.widget(cx, ids!(toast));
        toast.set_visible(cx, !message.is_empty());
        toast.widget(cx, ids!(toast_text)).set_text(cx, message);
        toast.widget(cx, ids!(warning)).set_visible(cx, error);
        toast.widget(cx, ids!(success)).set_visible(cx, !error);
        if !message.is_empty() {
            self.timer = cx.start_timeout(3.2);
        }
        view.redraw(cx);
    }
    pub fn event(&mut self, cx: &mut Cx, view: &mut View, event: &Event) {
        if self.timer.is_event(event).is_some() {
            self.timer = Timer::default();
            view.widget(cx, ids!(toast)).set_visible(cx, false);
            view.redraw(cx);
        }
    }
    pub fn layout(&self, cx: &Cx, view: &View, width: f64) {
        if let Some(mut label) = view.label(cx, ids!(toast_text)).borrow_mut() {
            label.walk.max_width = Some(FitBound::Abs((width - 80.).clamp(80., 460.)));
        }
    }
}

/// Both window sizes must answer exactly the currently displayed request.
/// Dispatch pointer and keyboard events only to the modal while it is open.
#[derive(Default)]
pub(crate) struct Takeover(Option<String>);
impl Takeover {
    pub fn set(
        &mut self,
        cx: &mut Cx,
        view: &mut View,
        request: Option<(String, String)>,
        mini: bool,
    ) {
        self.0 = request.map(|(id, name)| {
            let prompt = if mini {
                format!("{name} 申请共享")
            } else {
                format!("「{name}」申请共享屏幕，是否让出当前共享？")
            };
            view.widget(cx, ids!(request_message)).set_text(cx, &prompt);
            id
        });
        view.widget(cx, ids!(takeover))
            .set_visible(cx, self.0.is_some());
        view.redraw(cx);
    }
    pub fn handle(
        &mut self,
        cx: &mut Cx,
        view: &mut View,
        event: &Event,
        scope: &mut Scope,
    ) -> bool {
        if self.0.is_none() {
            return false;
        }
        let modal = view.widget(cx, ids!(takeover));
        modal.handle_event(cx, event, scope);
        if let Event::Actions(a) = event {
            let approved = modal.button(cx, ids!(approve)).clicked(a);
            if approved || modal.button(cx, ids!(reject)).clicked(a) {
                if let Some(request_id) = self.0.take() {
                    cx.action(crate::MeetUiAction::RespondScreenShareTakeover {
                        request_id,
                        approved,
                    });
                    modal.set_visible(cx, false);
                    view.redraw(cx);
                }
            }
        }
        true
    }
}
