use hagency_meet_proto::{MeetingInfo, MeetingStatus};
use makepad_widgets::*;

pub const WIDE: f64 = 760.0;
pub const MOBILE: bool = cfg!(any(
    target_os = "android",
    target_os = "ios",
    target_env = "ohos"
));

script_mod! {
    use mod.prelude.widgets.*
    mod.widgets.MeetButton = ButtonFlat{
        height: 48 margin: 0 padding: Inset{left: 8 right: 8}
        draw_text +: {
            text_style +: {font_size: 11}
            color: #x334155 color_hover: #x0F766E color_focus: #x0F766E color_down: #x115E59
        }
        draw_bg +: {
            border_radius: 10
            pixel: fn() {
                let s = self.rect_size
                let g = Sdf2d.viewport(self.pos * s)
                g.box(0.5,0.5,s.x-1.,s.y-1.,self.border_radius)
                g.fill_keep(#xF1F5F9.mix(#xE6F8F4,self.hover).mix(#xCCFBF1,self.down))
                g.stroke(#xE2E8F0.mix(#x0D9488,max(self.hover,self.focus)),1.)
                return g.result
            }
        }
    }
    mod.widgets.MeetPrimary = ButtonPrimary{
        height: 48 margin: 0 padding: Inset{left: 10 right: 10}
        draw_text +: {color: #fff color_hover: #fff color_down: #fff color_focus: #fff text_style: theme.font_bold {font_size: 11}}
        draw_bg +: {
            border_radius: 10 border_size: 0
            color: #x0F766E color_default: #x0F766E color_hover: #x0d9488 color_down: #x115e59 color_focus: #x115e59
        }
    }
    mod.widgets.MeetDanger = mod.widgets.MeetPrimary {
        draw_bg +: {color: #xc43245 color_default: #xc43245 color_hover: #xda4053 color_down: #xa3182c color_focus: #xa3182c}
    }
    mod.widgets.MeetToggle = Toggle {
        margin: 0
        draw_text +: {color: #x334155 color_hover: #x0F766E color_active: #x0F766E color_focus: #x0F766E text_style +: {font_size: 11}}
        draw_bg +: {color_active: #x0D9488 border_color_active: #x0D9488 mark_color_active: #fff}
    }
    mod.widgets.MeetInput = TextInputFlat {
        draw_text +: {
            color: #x0F172A color_hover: #x0F172A color_focus: #x0F172A color_down: #x0F172A
            color_empty: #x64748B color_empty_hover: #x475569 color_empty_focus: #x64748B
        }
        draw_bg +: {
            pixel: fn() {
                let s = self.rect_size
                let g = Sdf2d.viewport(self.pos * s)
                g.box(0.75,0.75,s.x-1.5,s.y-1.5,10.)
                g.fill_keep(#xF8FAFC.mix(#fff,self.focus))
                g.stroke(#xCBD5E1.mix(#x0D9488,max(self.hover,self.focus)),1.+0.5*self.focus)
                return g.result
            }
        }
        width: Fill height: 46 margin: 0
        padding: Inset{left: 12 right: 12 top: 12 bottom: 8}
    }
    mod.widgets.MeetTitle = Label {
        width: Fill padding: 0 max_lines: 1 flow: Right text_overflow: TextOverflow.Ellipsis
        draw_text +: {color: #x0F172A text_style: theme.font_bold{font_size: 15}}
    }
    mod.widgets.MeetNote = Label {
        width: Fill padding: 0
        draw_text +: {text_style +: {font_size: 10.5} color: #x64748B}
    }
    mod.widgets.MeetPanel = RoundedView{
        width: Fill height: Fit flow: Down padding: 18 spacing: 10
        draw_bg +: {color: #fff border_radius: 16 border_size: 1 border_color: #xE2E8F0}
    }
    mod.widgets.MeetStatus = RoundedView {
        width: Fit height: 26 padding: Inset{left: 10 right: 10} spacing: 7
        draw_bg +: {color: #xF1F5F9 border_radius: 13} align: Align{y: 0.5}
        dot := RoundedView{width: 9 height: 9 draw_bg +: {color: #x3b82f6 border_radius: 4.5}}
        status := mod.widgets.MeetNote{width: Fit text: "待开始" draw_text +: {color: #x334155}}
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

pub fn copy_invite(cx: &mut Cx, meeting: &MeetingInfo) {
    let mut text = format!(
        "{}\n会议号 {}\n{}",
        meeting.title, meeting.formatted_code, meeting.join_url
    );
    if let Some(pass) = &meeting.passcode {
        text.push_str(&format!("\n入会密码 {pass}"));
    }
    cx.copy_to_clipboard(&text);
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
