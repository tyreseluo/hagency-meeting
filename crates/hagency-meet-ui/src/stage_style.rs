use makepad_widgets::*;

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    mod.widgets.StageInput = MeetInput {
        height: 36 padding: Inset{left: 10 right: 10 top: 8 bottom: 6}
        draw_text +: {
            color: #xEDF2FA color_hover: #xEDF2FA color_focus: #xEDF2FA color_down: #xEDF2FA
            color_empty: #x94A3B8 color_empty_focus: #x94A3B8 color_empty_hover: #x94A3B8
        }
        draw_bg +: {pixel: fn(){
            let g = Sdf2d.viewport(self.pos*self.rect_size)
            g.box(0.5,0.5,self.rect_size.x-1.,self.rect_size.y-1.,3.)
            g.fill_keep(#x253348.mix(#x2F415A,self.hover))
            g.stroke(#x45546B.mix(#x72D3DF,self.focus),1.)
            return g.result
        }}
    }
    mod.widgets.StagePrimary = MeetPrimary {draw_bg +: {color_hover: #x0B7485}}
    mod.widgets.StageIndicator = RoundedView {
        width: 8 height: 8 visible: false margin: Inset{right: 9 top: 3}
        draw_bg +: {border_radius: 2.0 color: #xD93D52}
    }
    mod.widgets.StagePill = RoundedView {
        width: Fit height: 28 padding: Inset{left: 10 right: 10}
        align: Align{y: 0.5} spacing: 6
        draw_bg +: {border_radius: 3.0 color: #x253348}
    }

    mod.widgets.StageButton = ButtonFlat {
        width: Fit height: 30 padding: Inset{left: 12 right: 12} margin: 0
        draw_text +: {
            color: #xEDF2FA color_hover: #fff color_down: #fff color_focus: #fff
            text_style +: {font_size: 10.5}
        }
        draw_bg +: {
            pixel: fn(){
                let g = Sdf2d.viewport(self.pos * self.rect_size)
                g.box(0.,0.,self.rect_size.x,self.rect_size.y,3.)
                g.fill(#x253348.mix(#x2F415A,max(self.hover,self.focus)).mix(#x163B44,self.down))
                return g.result
            }
        }
    }
    mod.widgets.StageToolBtn = mod.widgets.StageButton {
        width: 68 height: 50 padding: Inset{top: 28}
        draw_text +: {text_style +: {font_size: 10}}
        draw_bg +: {
            kind: instance(0.)
            off_state: instance(0.)
            preview: instance(0.)
            pixel: fn(){
                let s = self.rect_size
                let p = self.pos*s
                let bg = Sdf2d.viewport(p)
                let mut tint = #x25334800.mix(#x2F415A,max(self.hover,self.focus)).mix(#x163B44,self.down)
                if self.kind > 1.5 && self.off_state > 0.5 {tint = #x163B44}
                if self.preview > 0.5 {
                    bg.box(0.5,0.5,s.x-1.,s.y-1.,3.)
                    bg.fill_keep(#x101722D9.mix(#x253348,max(self.hover,self.down)))
                    bg.stroke(#x45546B,1.)
                } else {
                    bg.box(0.,0.,s.x,s.y,3.)
                    bg.fill(tint)
                }
                let g = Sdf2d.viewport(p-vec2(s.x*0.5,16.+2.*self.preview))
                let ink = #xEDF2FA
                let device = ink.mix(#xF87171,self.off_state)
                if self.kind < 0.5 {
                    g.box(-3.5,-10.,7.,13.,3.5) g.stroke(device,1.8)
                    g.move_to(-7.,-1.) g.line_to(-6.5,2.5) g.line_to(-4.,5.5)
                    g.line_to(0.,7.) g.line_to(4.,5.5) g.line_to(6.5,2.5) g.line_to(7.,-1.)
                    g.stroke(device,1.8)
                    g.move_to(0.,7.) g.line_to(0.,10.) g.stroke(device,1.8)
                } else if self.kind < 1.5 {
                    g.box(-10.,-7.,14.,14.,3.) g.stroke(device,1.8)
                    g.move_to(4.,-2.) g.line_to(10.,-6.) g.line_to(10.,6.) g.line_to(4.,2.) g.stroke(device,1.8)
                } else if self.kind < 2.5 {
                    let screen = ink.mix(#x72D3DF,self.off_state)
                    g.box(-10.,-8.,20.,14.,2.5) g.stroke(screen,1.7)
                    g.move_to(-5.,10.) g.line_to(5.,10.) g.stroke(screen,1.8)
                    g.move_to(0.,3.) g.line_to(0.,-4.) g.stroke(screen,1.7)
                    g.move_to(-3.5,-1.) g.line_to(0.,-4.5) g.line_to(3.5,-1.) g.stroke(screen,1.7)
                } else if self.kind < 4.5 {
                    g.circle(-3.,-5.,4.) g.stroke(ink,1.8)
                    g.move_to(-10.,9.) g.line_to(-10.,7.) g.line_to(-9.,4.)
                    g.line_to(-6.,2.5) g.line_to(0.,2.5) g.line_to(3.,4.) g.line_to(4.,7.) g.line_to(4.,9.)
                    g.stroke(ink,1.8)
                    if self.kind < 3.5 {
                        g.move_to(7.,-5.) g.line_to(7.,2.) g.stroke(ink,1.8)
                        g.move_to(3.5,-1.5) g.line_to(10.5,-1.5) g.stroke(ink,1.8)
                    } else {
                        g.move_to(4.,-8.5) g.line_to(6.5,-7.) g.line_to(7.5,-5.)
                        g.line_to(6.5,-2.5) g.line_to(4.,-1.) g.stroke(ink,1.8)
                        g.move_to(6.,3.) g.line_to(9.,5.) g.line_to(10.,9.) g.stroke(ink,1.8)
                    }
                } else if self.kind < 5.5 {
                    g.move_to(-9.,10.) g.line_to(-9.,-6.) g.line_to(-7.,-8.) g.line_to(7.,-8.)
                    g.line_to(9.,-6.) g.line_to(9.,4.) g.line_to(7.,6.) g.line_to(-4.,6.)
                    g.close_path() g.stroke(ink,1.8)
                    g.circle(-4.,-1.,1.) g.fill(ink)
                    g.circle(0.,-1.,1.) g.fill(ink)
                    g.circle(4.,-1.,1.) g.fill(ink)
                } else if self.kind < 6.5 {
                    g.move_to(-5.,1.) g.line_to(-5.,-6.) g.line_to(-4.,-8.) g.line_to(-2.,-8.)
                    g.line_to(-2.,-2.) g.line_to(-2.,-10.) g.line_to(1.,-10.) g.line_to(1.,-2.)
                    g.line_to(1.,-9.) g.line_to(4.,-9.) g.line_to(4.,-1.) g.line_to(4.,-6.)
                    g.line_to(7.,-6.) g.line_to(7.,4.) g.line_to(6.,7.) g.line_to(3.,10.)
                    g.line_to(-3.,10.) g.line_to(-10.,1.) g.line_to(-9.,-1.) g.line_to(-7.,-1.)
                    g.close_path() g.stroke(ink.mix(#xFBBF24,self.off_state),1.65)
                } else if self.kind < 7.5 {
                    let record = ink.mix(#xEF4444,self.off_state)
                    g.circle(0.,0.,9.5) g.stroke(record,1.7)
                    if self.off_state > 0.5 {g.box(-4.,-4.,8.,8.,1.)}
                    else {g.circle(0.,0.,4.5)}
                    g.fill(record)
                } else {
                    g.move_to(-2.,-9.) g.line_to(0.5,-1.) g.line_to(8.,1.5)
                    g.line_to(0.5,4.) g.line_to(-2.,11.) g.line_to(-4.5,4.)
                    g.line_to(-11.,1.5) g.line_to(-4.5,-1.) g.close_path()
                    g.stroke(#x72D3DF,1.7)
                    g.move_to(7.,-10.) g.line_to(7.,-4.) g.stroke(ink,1.6)
                    g.move_to(4.,-7.) g.line_to(10.,-7.) g.stroke(ink,1.6)
                }
                if self.kind < 1.5 && self.off_state > 0.5 {
                    g.move_to(-10.,-10.) g.line_to(10.,10.) g.stroke(#x1B2636,4.5)
                    g.move_to(-10.,-10.) g.line_to(10.,10.) g.stroke(#xF87171,2.)
                }
                return g.result + bg.result*(1.-g.result.a)
            }
        }
    }

    mod.widgets.StageRule = SolidView{width: 1 height: 30 draw_bg +: {color: #x334257}}
    mod.widgets.StageNote = MeetNote{draw_text +: {color: #x94A3B8}}
    mod.widgets.StageBubble = RoundedView{
        width: Fill height: Fit padding: 10 flow: Down spacing: 4
        draw_bg +: {color: #x253348 border_radius: 4.0}
        author := mod.widgets.StageNote{draw_text +: {color: #x72D3DF}}
        body := Label{width: Fill padding: 0 draw_text +: {color: #xEDF2FA}}
    }
    let AdvisorLine = mod.widgets.StageNote {
        flow: Flow.Right{wrap: true}
        draw_text +: {color: #xEDF2FA}
    }
    mod.widgets.AdvisorInsight = RoundedView{
        width: Fill height: Fit padding: 12 flow: Down spacing: 6
        draw_bg +: {color: #x253348 border_radius: 4.0}
        insight_label := mod.widgets.StageNote{draw_text +: {color: #x72D3DF}}
        insight_title := AdvisorLine{draw_text +: {text_style: theme.font_bold{font_size: 11}}}
        insight_body := AdvisorLine{}
    }
    mod.widgets.AdvisorTask = RoundedView{
        width: Fill height: Fit padding: 10 flow: Down spacing: 7
        draw_bg +: {color: #x253348 border_radius: 4.0 border_color: #x45546B border_size: 1.}
        RoundedView{width: Fill height: Fit padding: 5 draw_bg +: {color: #x163B44 border_radius: 2.0}
            task_target := AdvisorLine{draw_text +: {color: #x72D3DF}}
        }
        task_title := AdvisorLine{draw_text +: {text_style: theme.font_bold{font_size: 11}}}
        task_detail := AdvisorLine{}
        task_meta := mod.widgets.StageNote{flow: Flow.Right{wrap: true}}
        task_status := AdvisorLine{visible: false draw_text +: {color: #x72D3DF}}
        task_actions := View{width: Fill height: Fit spacing: 6
            approve_task := mod.widgets.StagePrimary{width: Fill height: 36 text: "批准派发"}
            dismiss_task := mod.widgets.StageButton{width: 72 height: 36 text: "忽略"}
        }
    }
    let MiniAvatar = MeetAvatar {
        width: 30 height: 30
        initial +: {draw_text +: {text_style +: {font_size: 11}}}
    }
    let Person = Label{
        width: Fill padding: 0 flow: Right max_lines: 1 text_overflow: TextOverflow.Ellipsis
        draw_text +: {color: #xEDF2FA text_style +: {font_size: 11}}
    }
    let MemberAction = mod.widgets.StageButton{
        height: 28 padding: Inset{left: 5 right: 5}
        draw_text +: {color: #x72D3DF text_style +: {font_size: 9.5}}
        draw_bg +: {pixel: fn(){
            let g = Sdf2d.viewport(self.pos*self.rect_size)
            g.box(0.,0.,self.rect_size.x,self.rect_size.y,3.)
            g.fill(#x1B2636.mix(#x2F415A,self.hover).mix(#x163B44,self.down))
            return g.result
        }}
    }
    let Row = RoundedView {
        width: Fill height: Fit spacing: 6 align: Align{y: 0.5} padding: 8
        draw_bg +: {color: #x253348 border_radius: 3.0}
    }
    mod.widgets.MeetWaitingRow = Row {
        medallion := MiniAvatar{}
        person := Person{}
        first := MemberAction{text: "准入"}
        second := MemberAction{text: "拒绝" draw_text +: {color: #xFDA4AF}}
    }
    mod.widgets.MeetMemberRow = Row {
        flow: Down
        View{height: Fit spacing: 6 align: Align{y: 0.5}
            medallion := MiniAvatar{}
            View{height: Fit flow: Down spacing: 3
                person := Person{}
                View{height: Fit spacing: 5 align: Align{y: 0.5}
                    RoundedView{width: Fit height: 17 align: Center padding: Inset{left: 4 right: 4}
                        draw_bg +: {color: #x163B44 border_radius: 2.0}
                        role := mod.widgets.StageNote{width: Fit draw_text +: {color: #x72D3DF text_style +: {font_size: 9}}}
                    }
                    activity := mod.widgets.StageNote{visible: false draw_text +: {text_style +: {font_size: 9}}}
                }
            }
            hand_signal := MeetHand{}
            screen_signal := View{width: 16 height: 16 show_bg: true visible: false
                draw_bg +: {pixel: fn(){
                    let g = Sdf2d.viewport(self.pos*self.rect_size)
                    g.box(1.,2.,14.,10.,1.) g.stroke(#x72D3DF,1.5)
                    g.move_to(5.,15.) g.line_to(11.,15.) g.stroke(#x72D3DF,1.5)
                    return g.result
                }}
            }
            signals := View{width: 36 height: 18 show_bg: true
                draw_bg +: {
                    muted: instance(0.) camera_off: instance(0.)
                    pixel: fn(){
                        let g = Sdf2d.viewport(self.pos*self.rect_size)
                        let red = #xF87171
                        let mic = #x10B981.mix(red,self.muted)
                        let cam = #xEDF2FA.mix(red,self.camera_off)
                        g.box(5.,1.,5.,10.,1.25) g.stroke(mic,1.5)
                        g.move_to(2.,8.) g.line_to(3.,12.) g.line_to(7.5,14.)
                        g.line_to(12.,12.) g.line_to(13.,8.) g.stroke(mic,1.5)
                        g.move_to(7.5,14.) g.line_to(7.5,17.) g.stroke(mic,1.5)
                        g.box(20.,4.,10.,10.,1.) g.stroke(cam,1.5)
                        g.move_to(30.,8.) g.line_to(35.,5.) g.line_to(35.,13.) g.line_to(30.,10.) g.stroke(cam,1.5)
                        if self.muted > 0.5 {g.move_to(1.,2.) g.line_to(14.,15.) g.stroke(red,1.7)}
                        if self.camera_off > 0.5 {g.move_to(20.,2.) g.line_to(35.,16.) g.stroke(red,1.7)}
                        return g.result
                    }
                }
            }
        }
        member_actions := View{height: Fit spacing: 5 align: Align{x: 1.} visible: false
            first := MemberAction{text: "静音"}
            forbid_mic := MemberAction{text: "禁麦"}
            cohost_btn := MemberAction{text: "设联席" visible: false}
            second := MemberAction{text: "移出" draw_text +: {color: #xFDA4AF}}
        }
    }

    mod.widgets.StageSource = View {
        width: Fill height: 52 flow: Overlay
        pick_source := mod.widgets.StageButton{
            width: Fill height: Fill text: ""
            draw_bg +: {
                chosen: instance(0.)
                display: instance(1.)
                pixel: fn(){
                    let s = self.rect_size
                    let g = Sdf2d.viewport(self.pos*s)
                    let tint = #x94A3B8.mix(#x72D3DF,self.chosen)
                    g.box(0.5,0.5,s.x-1.,s.y-1.,3.)
                    g.fill_keep(#x253348.mix(#x2F415A,self.hover).mix(#x163B44,self.chosen))
                    g.stroke(#x45546B.mix(#x72D3DF,self.chosen),1.)
                    g.box(12.,17.,22.,15.,3.) g.stroke(tint,1.6)
                    if self.display > 0.5 {
                        g.move_to(18.,36.) g.line_to(28.,36.) g.stroke(tint,1.6)
                    } else {
                        g.move_to(12.,22.) g.line_to(34.,22.) g.stroke(tint,1.6)
                    }
                    g.box(s.x-25.,19.,14.,14.,2.) g.stroke(tint,1.4)
                    if self.chosen > 0.5 {
                        g.move_to(s.x-22.,26.) g.line_to(s.x-19.,29.) g.line_to(s.x-14.,23.) g.stroke(tint,1.6)
                    }
                    return g.result
                }
            }
        }
        View{align: Align{y: 0.5} padding: Inset{left: 46 right: 34}
            source_title := Label{padding: 0 width: Fill max_lines: 1 flow: Right text_overflow: TextOverflow.Ellipsis draw_text +: {color: #xEDF2FA}}
        }
    }
}
