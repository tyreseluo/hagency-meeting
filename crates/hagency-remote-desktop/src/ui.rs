//! Register after makepad_widgets::script_mod. Host code owns all grants.
use crate::{
    AgentTelemetryEvent, BrakeDecision, DoubleEscape, KeyModifiersMask, MobilePointerMode,
    PointerButton, RemoteControlMode, RemoteInputEvent as Input, ViewportTransform,
};
use makepad_widgets::{makepad_draw::event::finger::TouchState, *};
use std::time::Instant;
mod touch;

#[derive(Clone, Debug, Default, PartialEq)]
pub enum RemoteCopilotUiAction {
    #[default]
    None,
    Input(Input),
    RequestMode(RemoteControlMode),
    Start {
        goal: String,
        dry_run: bool,
    },
    EmergencyStop,
    Decide {
        approval_id: String,
        decision: BrakeDecision,
    },
    ResumeAutopilot,
}

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*
    let Note = Label{width: Fill padding: 0 max_lines: 1 text_overflow: TextOverflow.Ellipsis draw_text +: {color: #xDCE6F5 text_style +: {font_size: 10.5}}}
    let Chip = ButtonFlat{
        width: Fill height: 42 margin: 0 padding: 0
        draw_text +: {color: #xEDF2FA color_hover: #fff color_down: #fff color_focus: #fff text_style +: {font_size: 10.}}
        draw_bg +: {
            selected: instance(0.)
            pixel: fn(){
                let g = Sdf2d.viewport(self.pos*self.rect_size)
                g.box(0.5,0.5,self.rect_size.x-1.,self.rect_size.y-1.,7.)
                g.fill_keep(#x253348.mix(#x334862,self.hover).mix(#x09616F,max(self.selected,self.down)))
                g.stroke(#x253348.mix(#x72D3DF,self.selected),1.)
                return g.result
            }
        }
    }
    let Go = ButtonPrimary{
        width: Fill height: 42 margin: 0 padding: 0
        draw_text +: {color: #xEDF2FA color_hover: #fff color_down: #fff color_focus: #fff text_style +: {font_size: 10.5}}
        draw_bg +: {border_radius: 7.0 border_size: 0 color: #x09616F color_default: #x09616F color_hover: #x0B7987 color_down: #x075260 color_focus: #x09616F}
    }
    let Stop = Go{draw_bg +: {color: #xB32940 color_default: #xB32940 color_hover: #xD34151 color_focus: #xA3182C color_down: #xA3182C}}
    let Field = TextInputFlat{width: Fill height: 42 margin: 0 padding: 10
        draw_text +: {color: #xEDF2FA color_focus: #fff color_empty: #xACBBD0 color_empty_focus: #xACBBD0 text_style +: {font_size: 10.5}}
        draw_bg +: {pixel: fn(){
            let g = Sdf2d.viewport(self.pos*self.rect_size)
            g.box(0.5,0.5,self.rect_size.x-1.,self.rect_size.y-1.,7.)
            g.fill_keep(#x253348)
            g.stroke(#x46576E.mix(#x72D3DF,self.focus),1.)
            return g.result
        }}
    }
    let Row = View{height: Fit width: Fill flow: Right spacing: 4}
    let Sheet = RoundedView{width: Fill height: Fit padding: 6 spacing: 5 flow: Down draw_bg +: {color: #x1B2636 border_radius: 12.}}
    mod.widgets.RemoteDesktopCopilotViewBase = #(RemoteDesktopCopilotView::register_widget(vm))
    mod.widgets.RemoteDesktopCopilotView = set_type_default() do mod.widgets.RemoteDesktopCopilotViewBase {
        width: Fill height: Fill flow: Down padding: 3 spacing: 2 show_bg: true draw_bg +: {color: #x101722}
        desktop_bar := Sheet{flow: Right
            watch := Chip{text: "仅观看"}
            human := Chip{text: "键鼠远控"}
            agent := Chip{text: "Freefall 代操作"}
            stop := Stop{width: 166 text: "紧急刹停 (Esc×2)"}
        }
        mobile_bar := Sheet{visible: false flow: Right spacing: 3 padding: 2 draw_bg +: {border_radius: 8.}
            mobile_watch := Chip{width: 40 height: 36 text: "观看"}
            mobile_human := Chip{height: 36 text: "触控远控"}
            mobile_agent := Chip{height: 36 text: "Freefall"}
            toggle_sheet := Chip{height: 36 text: "收起面板"}
            mobile_stop := Stop{width: 44 height: 36 text: "急停"}
        }
        stage := SolidView{flow: Overlay width: Fill height: Fill draw_bg +: {color: #x080F18}
            screen := Image{width: Fill height: Fill}
            pointer_layer := View{visible: false width: Fill height: Fill margin: -9
                marker := RoundedView{width: 18 height: 18 align: Center
                    draw_bg +: {color: #x09616FCC border_size: 2. border_color: #x72D3DF border_radius: 9.}
                    RoundedView{width: 5 height: 5 draw_bg +: {color: #fff border_radius: 2.5}}
                }
            }
            brake := SolidView{visible: false width: Fill height: Fill align: Center padding: 4 draw_bg +: {color: #x070D18AC}
                brake_card := Sheet{padding: 10 spacing: 8
                    draw_bg +: {color: #x1B2636 border_color: #xEA6571 border_size: 1. border_radius: 12.}
                    danger := Note{max_lines: 2 draw_text +: {color: #xFFBAC2}}
                    reason := Note{}
                    decisions := Row{spacing: 6
                        approve := Go{height: 44 text: "批准继续执行"}
                        takeover := Chip{height: 44 text: "我来接管"}
                        abort := Stop{height: 44 text: "中止任务"}
                    }
                }
            }
        }
        mobile_sheet := Sheet{
            status := Note{text: "仅观看" draw_text +: {color: #x72D3DF}}
            resume := Go{visible: false text: "交回 Agent 继续"}
            zoom_row := Row{visible: false
                pointer_mode := Chip{width: 82 text: "触控板"}
                one := Chip{text: "1x"}
                two := Chip{text: "2x"}
                minus := Chip{text: "−"}
                plus := Chip{text: "+"}
            }
            human_tools := View{visible: false height: Fit width: Fill flow: Down spacing: 5
                Row{
                    left := Chip{text: "左键"}
                    right := Chip{text: "右键"}
                    double := Chip{text: "双击"}
                    wheel_up := Chip{text: "滚轮↑"}
                    wheel_down := Chip{text: "滚轮↓"}
                }
                Row{
                    esc := Chip{text: "Esc"}
                    tab := Chip{text: "Tab"}
                    modifier := Chip{text: "⌘/Ctrl"}
                    enter := Chip{text: "⏎ Enter"}
                    back := Chip{text: "⌫"}
                }
                Row{
                    remote_text := Field{empty_text: "远程输入或语音听写"}
                    send_text := Go{width: 82 text: "发送文字"}
                }
            }
            agent_tools := View{height: Fit width: Fill flow: Down spacing: 5
                Row{
                    prompt_error := Chip{text: "检查当前报错"}
                    prompt_test := Chip{text: "运行测试并汇报"}
                    prompt_tidy := Chip{text: "整理桌面窗口"}
                }
                goal := Field{empty_text: "输入让 Freefall 帮你操作的桌面指令…"}
                Row{
                    preview := Chip{text: "预演 Dry-Run"}
                    run_agent := Go{text: "开始代驾"}
                    sheet_stop := Stop{visible: false text: "紧急刹停"}
                }
            }
        }
    }
}

#[derive(Script, ScriptHook, Widget)]
pub struct RemoteDesktopCopilotView {
    #[source]
    source: ScriptObjectRef,
    #[deref]
    view: View,
    #[rust]
    mobile: Option<bool>,
    #[rust]
    collapsed: bool,
    #[rust]
    mode: RemoteControlMode,
    #[rust]
    approval: Option<String>,
    #[rust]
    target: Option<(f32, f32)>,
    #[rust]
    takeover: bool,
    #[rust]
    escape: DoubleEscape,
    #[rust]
    viewport: ViewportTransform,
    #[rust]
    pointer: MobilePointerMode,
    #[rust]
    position: Option<(f32, f32)>,
    #[rust]
    drag: Option<(Vec2d, bool)>,
    #[rust]
    pinch: Option<(Vec2d, f64)>,
    #[rust]
    sticky: bool,
    #[rust]
    control: bool,
}

impl RemoteDesktopCopilotView {
    pub fn set_screen(&self, cx: &mut Cx, texture: Texture) {
        self.image(cx, ids!(screen)).set_texture(cx, Some(texture))
    }
    pub fn screen_rect(&self, cx: &Cx) -> Rect {
        self.widget(cx, ids!(screen)).area().rect(cx)
    }
    pub fn is_mobile_layout(&self) -> bool {
        self.mobile == Some(true)
    }
    pub fn viewport(&self) -> ViewportTransform {
        self.viewport
    }
    pub fn virtual_cursor(&self) -> (f32, f32) {
        self.position.unwrap_or((0.5, 0.5))
    }
    pub fn pointer_mode(&self) -> MobilePointerMode {
        self.pointer
    }
    pub fn set_primary_is_control(&mut self, control: bool) {
        self.control = control
    }
    pub fn set_viewport_width(&mut self, cx: &mut Cx, width: f64) {
        let mobile = width < 720.;
        if self.mobile != Some(mobile) {
            self.mobile = Some(mobile);
            self.collapsed = false;
            self.pointer = if mobile {
                MobilePointerMode::Trackpad
            } else {
                MobilePointerMode::DirectTouch
            };
            self.sync(cx);
        }
    }
    pub fn set_mode(&mut self, cx: &mut Cx, mode: RemoteControlMode, takeover: bool) {
        self.mode = mode;
        self.takeover = takeover && mode == RemoteControlMode::HumanRemote;
        self.sticky = false;
        self.drag = None;
        self.pinch = None;
        if mode != RemoteControlMode::FreefallAutopilot {
            self.approval = None
        }
        if mode == RemoteControlMode::ViewOnly {
            self.position = None
        }
        if self.takeover {
            // Preserve the focused dialog in short landscape windows. The top
            // bar still exposes both the sheet toggle and the emergency stop.
            let height = self.area().rect(cx).size.y;
            self.collapsed = self.is_mobile_layout() && height > 0. && height < 440.;
        }
        self.widget(cx, ids!(status)).set_text(
            cx,
            match mode {
                RemoteControlMode::ViewOnly => "仅观看",
                RemoteControlMode::HumanRemote => "键鼠远控",
                RemoteControlMode::FreefallAutopilot => "Freefall 代操作",
            },
        );
        self.sync(cx);
    }
    fn sync(&mut self, cx: &mut Cx) {
        let mobile = self.is_mobile_layout();
        let brake = self.approval.is_some();
        let human = self.mode == RemoteControlMode::HumanRemote;
        for (id, show) in [
            (id!(desktop_bar), !mobile),
            (id!(mobile_bar), mobile),
            (id!(brake), brake),
            (id!(mobile_sheet), !mobile || (!self.collapsed && !brake)),
            (id!(resume), self.takeover),
            (id!(zoom_row), mobile),
            (id!(pointer_mode), human),
            (id!(human_tools), human && mobile),
            (id!(agent_tools), !human),
            (id!(sheet_stop), mobile),
        ] {
            self.widget(cx, &[id]).set_visible(cx, show);
        }
        self.widget(cx, ids!(toggle_sheet)).set_text(
            cx,
            if self.collapsed {
                "展开面板"
            } else {
                "收起面板"
            },
        );
        self.widget(cx, ids!(takeover)).set_text(
            cx,
            if mobile {
                "我用手机接管"
            } else {
                "我来接管"
            },
        );
        self.widget(cx, ids!(pointer_mode)).set_text(
            cx,
            if self.pointer == MobilePointerMode::Trackpad {
                "触控板"
            } else {
                "直点"
            },
        );
        for (id, active) in [
            (id!(watch), self.mode == RemoteControlMode::ViewOnly),
            (id!(mobile_watch), self.mode == RemoteControlMode::ViewOnly),
            (id!(human), human),
            (id!(mobile_human), human),
            (
                id!(agent),
                self.mode == RemoteControlMode::FreefallAutopilot,
            ),
            (
                id!(mobile_agent),
                self.mode == RemoteControlMode::FreefallAutopilot,
            ),
            (id!(modifier), self.sticky),
        ] {
            if let Some(mut button) = self.button(cx, &[id]).borrow_mut() {
                button
                    .draw_bg
                    .set_dyn_instance(cx, id!(selected), &[if active { 1. } else { 0. }]);
            }
        }
        if let Some(mut panel) = self.view(cx, ids!(brake)).borrow_mut() {
            panel.layout.align.y = if mobile { 1. } else { 0.5 };
        }
        if let Some(mut row) = self.view(cx, ids!(decisions)).borrow_mut() {
            row.layout.flow = if mobile { Flow::Down } else { Flow::right() };
        }
        if let Some(mut card) = self.view(cx, ids!(brake_card)).borrow_mut() {
            card.walk.width = if mobile {
                Size::fill()
            } else {
                Size::Fixed(560.)
            };
        }
        self.refresh_cursor(cx);
    }
    fn refresh_cursor(&mut self, cx: &mut Cx) {
        let (x, y) = self.viewport.to_view(self.virtual_cursor());
        let visible = (self.mode == RemoteControlMode::HumanRemote || self.position.is_some())
            && (0.0..=1.).contains(&x)
            && (0.0..=1.).contains(&y);
        self.widget(cx, ids!(pointer_layer))
            .set_visible(cx, visible);
        if let Some(mut view) = self.view(cx, ids!(pointer_layer)).borrow_mut() {
            view.layout.align.x = x.clamp(0., 1.);
            view.layout.align.y = y.clamp(0., 1.);
        }
        if let Some(mut screen) = self.image(cx, ids!(screen)).borrow_mut() {
            let scale = 1. / self.viewport.zoom as f32;
            screen.draw_bg.image_scale = vec2(scale, scale);
            screen.draw_bg.image_pan = vec2(self.viewport.pan_x as f32, self.viewport.pan_y as f32);
        }
        self.redraw(cx);
    }
    fn mark(&mut self, cx: &mut Cx, x: f32, y: f32) {
        if x.is_finite() && y.is_finite() {
            self.position = Some((x.clamp(0., 1.), y.clamp(0., 1.)));
            self.refresh_cursor(cx);
        }
    }
    pub fn telemetry(&mut self, cx: &mut Cx, event: &AgentTelemetryEvent) {
        let status = self.widget(cx, ids!(status));
        match event {
            AgentTelemetryEvent::CursorTarget { x_norm, y_norm, .. } => {
                self.mark(cx, *x_norm, *y_norm)
            }
            AgentTelemetryEvent::StepProgress {
                step_index,
                total_steps,
                summary,
                dry_run,
            } => {
                let total = total_steps.map(|n| format!("/{n}")).unwrap_or_default();
                let mode = if *dry_run { "预演" } else { "Freefall" };
                status.set_text(cx, &format!("{mode}  ·  {step_index}{total}  {summary}"))
            }
            AgentTelemetryEvent::BrakeTriggered {
                approval_id,
                action_summary,
                risk_reason,
                target_norm,
                ..
            } => {
                self.target = *target_norm;
                if let Some((x, y)) = target_norm {
                    self.mark(cx, *x, *y)
                }
                self.approval = Some(approval_id.clone());
                self.widget(cx, ids!(danger))
                    .set_text(cx, &format!("⚠️ 高危操作刹停：{action_summary}"));
                self.widget(cx, ids!(reason)).set_text(cx, risk_reason);
                self.sync(cx);
            }
            AgentTelemetryEvent::TaskFinished { summary, .. } => {
                self.approval = None;
                self.takeover = false;
                self.position = None;
                self.sync(cx);
                status.set_text(cx, summary)
            }
        }
    }
}
impl Widget for RemoteDesktopCopilotView {
    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        let width = cx.peek_walk_turtle(walk).size.x;
        if width > 0. {
            self.set_viewport_width(cx, width);
        }
        self.view.draw_walk(cx, scope, walk)
    }
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        use RemoteCopilotUiAction as Action;
        if let Event::KeyDown(k) = event {
            if k.key_code == KeyCode::Escape && !k.is_repeat && self.escape.press(Instant::now()) {
                cx.action(Action::EmergencyStop);
                return;
            }
        }
        if self.approval.is_none() {
            self.stage_event(cx, event);
        }
        self.view.handle_event(cx, event, scope);
        let Event::Actions(actions) = event else {
            return;
        };
        let clicked = |id| self.button(cx, &[id]).clicked(actions);
        let action = if clicked(id!(stop)) || clicked(id!(mobile_stop)) || clicked(id!(sheet_stop))
        {
            Action::EmergencyStop
        } else if let Some(approval_id) = self.approval.clone() {
            let decision = if clicked(id!(abort)) {
                BrakeDecision::Abort
            } else if clicked(id!(takeover)) {
                BrakeDecision::HumanTakeover
            } else if clicked(id!(approve)) {
                BrakeDecision::ApproveOnce
            } else {
                return;
            };
            if decision == BrakeDecision::HumanTakeover && self.is_mobile_layout() {
                if let Some(target) = self.target {
                    self.viewport.center_on(target, self.viewport.zoom.max(2.5));
                    self.position = Some(target);
                }
            }
            self.approval = None;
            self.sync(cx);
            Action::Decide {
                approval_id,
                decision,
            }
        } else if clicked(id!(toggle_sheet)) {
            self.collapsed = !self.collapsed;
            self.sync(cx);
            return;
        } else if clicked(id!(watch)) || clicked(id!(mobile_watch)) {
            Action::RequestMode(RemoteControlMode::ViewOnly)
        } else if clicked(id!(human)) || clicked(id!(mobile_human)) {
            Action::RequestMode(RemoteControlMode::HumanRemote)
        } else if clicked(id!(agent)) || clicked(id!(mobile_agent)) {
            Action::RequestMode(RemoteControlMode::FreefallAutopilot)
        } else if self.takeover && clicked(id!(resume)) {
            Action::ResumeAutopilot
        } else if clicked(id!(preview)) || clicked(id!(run_agent)) {
            let goal = self.widget(cx, ids!(goal)).text();
            if goal.trim().is_empty() {
                return;
            }
            Action::Start {
                goal,
                dry_run: clicked(id!(preview)),
            }
        } else {
            for (id, prompt) in [
                (id!(prompt_error), "检查当前报错"),
                (id!(prompt_test), "运行测试并汇报"),
                (id!(prompt_tidy), "整理桌面窗口"),
            ] {
                if clicked(id) {
                    self.widget(cx, ids!(goal)).set_text(cx, prompt);
                    return;
                }
            }
            self.shortcuts(cx, actions);
            return;
        };
        cx.action(action)
    }
}
