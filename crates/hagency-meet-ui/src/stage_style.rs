use makepad_widgets::*;

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*

    mod.widgets.StagePill = RoundedView {
        width: Fit height: 28 padding: Inset{left: 10 right: 10}
        align: Align{y: 0.5} spacing: 6
        draw_bg +: {border_radius: 10 color: #x1E293B}
    }

    mod.widgets.StageButton = ButtonFlat {
        width: Fit height: 30 padding: Inset{left: 12 right: 12} margin: 0
        draw_text +: {
            color: #xE2E8F0 color_hover: #fff color_down: #fff color_focus: #fff
            text_style +: {font_size: 10.5}
        }
        draw_bg +: {
            pixel: fn(){
                let g = Sdf2d.viewport(self.pos * self.rect_size)
                g.box(0.,0.,self.rect_size.x,self.rect_size.y,10.)
                g.fill(#x1E293B.mix(#x334155,max(self.hover,self.focus)).mix(#x475569,self.down))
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
            pixel: fn(){
                let s = self.rect_size
                let p = self.pos*s
                let bg = Sdf2d.viewport(p)
                bg.box(0.,0.,s.x,s.y,12.)
                bg.fill(#x24324700.mix(#x243247,max(self.hover,self.focus)).mix(#x334155,self.down))
                let g = Sdf2d.viewport(p-vec2(s.x*0.5,16.))
                let ink = #xE2E8F0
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
                    let screen = ink.mix(#x34D399,self.off_state)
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
                } else {
                    g.move_to(-9.,10.) g.line_to(-9.,-6.) g.line_to(-7.,-8.) g.line_to(7.,-8.)
                    g.line_to(9.,-6.) g.line_to(9.,4.) g.line_to(7.,6.) g.line_to(-4.,6.)
                    g.close_path() g.stroke(ink,1.8)
                    g.circle(-4.,-1.,1.) g.fill(ink)
                    g.circle(0.,-1.,1.) g.fill(ink)
                    g.circle(4.,-1.,1.) g.fill(ink)
                }
                if self.kind < 1.5 && self.off_state > 0.5 {
                    g.move_to(-10.,-10.) g.line_to(10.,10.) g.stroke(#x151F32,4.5)
                    g.move_to(-10.,-10.) g.line_to(10.,10.) g.stroke(#xF87171,2.)
                }
                return g.result + bg.result*(1.-g.result.a)
            }
        }
    }

    mod.widgets.StageRule = SolidView{width: 1 height: 30 draw_bg +: {color: #x29384E}}
    mod.widgets.StageNote = MeetNote{draw_text +: {color: #x94A3B8}}
    mod.widgets.StageBubble = RoundedView{
        width: Fill height: Fit padding: 10 flow: Down spacing: 4
        draw_bg +: {color: #x1E293B border_radius: 10}
        author := mod.widgets.StageNote{draw_text +: {color: #x5EEAD4}}
        body := Label{width: Fill padding: 0 draw_text +: {color: #xF1F5F9}}
    }
    mod.widgets.MeetControlRow = RoundedView {
        height: Fit spacing: 4 align: Align{y: 0.5} padding: Inset{left: 10 right: 6 top: 6 bottom: 6}
        draw_bg +: {color: #x1E293B border_radius: 10}
        person := Label{width: Fill padding: 0 max_lines: 2 text_overflow: TextOverflow.Ellipsis draw_text +: {color: #xF1F5F9}}
        first := mod.widgets.StageButton{text: "静音" width: 52 padding: 0 draw_text +: {color: #x5EEAD4}}
        second := mod.widgets.StageButton{text: "移出" width: 52 padding: 0 draw_text +: {color: #xFDA4AF}}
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
                    let tint = #x94A3B8.mix(#x34D399,self.chosen)
                    g.box(0.5,0.5,s.x-1.,s.y-1.,10.)
                    g.fill_keep(#x1E293B.mix(#x334155,self.hover).mix(#x123D39,self.chosen))
                    g.stroke(#x334155.mix(#x10B981,self.chosen),1.)
                    g.box(12.,17.,22.,15.,3.) g.stroke(tint,1.6)
                    if self.display > 0.5 {
                        g.move_to(18.,36.) g.line_to(28.,36.) g.stroke(tint,1.6)
                    } else {
                        g.move_to(12.,22.) g.line_to(34.,22.) g.stroke(tint,1.6)
                    }
                    g.circle(s.x-18.,26.,7.) g.stroke(tint,1.4)
                    if self.chosen > 0.5 {g.circle(s.x-18.,26.,4.) g.fill(tint)}
                    return g.result
                }
            }
        }
        View{align: Align{y: 0.5} padding: Inset{left: 46 right: 34}
            source_title := Label{padding: 0 width: Fill max_lines: 1 flow: Right text_overflow: TextOverflow.Ellipsis draw_text +: {color: #xF8FAFC}}
        }
    }
}
