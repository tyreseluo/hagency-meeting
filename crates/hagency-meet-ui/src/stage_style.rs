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
    mod.widgets.StageIconBtn = mod.widgets.StageButton {
        width: 32 height: 28 padding: 0 spacing: 0 align: Center text: ""
        icon_walk: Walk{width: 16 height: 16}
        draw_icon +: {color: #xEDF2FA}
    }
    mod.widgets.StageSignal = mod.widgets.StageButton {
        height: 28 width: 78 text: "检测中" padding: Inset{left: 26 right: 4}
        draw_text +: {text_style +: {font_size: 9.5}}
        draw_bg +: {
            bars: instance(0.)
            pixel: fn(){
                let g = Sdf2d.viewport(self.pos*self.rect_size)
                g.box(0.,0.,self.rect_size.x,self.rect_size.y,3.)
                g.fill(#x253348.mix(#x2F415A,max(self.hover,self.down)))
                let dim = #x64748B
                let mut tint = dim
                if self.bars >= 3. { tint = #x10B981 }
                else if self.bars >= 2. { tint = #xF59E0B }
                else if self.bars >= 1. { tint = #xEF4444 }
                g.box(6.,16.,3.,4.,0.5) g.fill(tint)
                g.box(11.,13.,3.,7.,0.5) g.fill(dim.mix(tint,clamp(self.bars-1.,0.,1.)))
                g.box(16.,10.,3.,10.,0.5) g.fill(dim.mix(tint,clamp(self.bars-2.,0.,1.)))
                g.box(21.,7.,3.,13.,0.5) g.fill(dim.mix(tint,clamp(self.bars-3.,0.,1.)))
                return g.result
            }
        }
    }
    mod.widgets.StageSpinner = View {
        width: 44 height: 44 show_bg: true
        draw_bg +: {
            phase: instance(0.)
            pixel: fn(){
                let p = self.pos*self.rect_size - vec2(22.,22.)
                let g = Sdf2d.viewport(p)
                let axis = vec2(cos(self.phase),sin(self.phase))
                let arc = smoothstep(-0.65,0.95,dot(p,axis)/17.)
                g.circle(0.,0.,17.) g.stroke(#x334257.mix(#x72D3DF,arc),3.)
                g.circle(axis.x*17.,axis.y*17.,2.) g.fill(#xA7F3D0)
                return g.result
            }
        }
    }
    mod.widgets.StageToolBtn = mod.widgets.StageButton {
        width: 68 height: 50 padding: 0 flow: Down spacing: 3 align: Center
        icon_walk: Walk{width: 20 height: 20}
        draw_icon +: {color: #xEDF2FA}
        draw_text +: {text_style +: {font_size: 10}}
        draw_bg +: {
            off_state: instance(0.)
            preview: instance(0.)
            highlight: instance(0.)
            pixel: fn(){
                let s = self.rect_size
                let bg = Sdf2d.viewport(self.pos*s)
                let tint = #x25334800.mix(#x2F415A,max(self.hover,self.focus)).mix(#x163B44,max(self.down,self.highlight*self.off_state))
                if self.preview > 0.5 {
                    bg.box(0.5,0.5,s.x-1.,s.y-1.,3.)
                    bg.fill_keep(#x101722D9.mix(#x253348,max(self.hover,self.down)))
                    bg.stroke(#x45546B,1.)
                } else {
                    bg.box(0.,0.,s.x,s.y,3.)
                    bg.fill(tint)
                }
                return bg.result
            }
        }
    }

    mod.widgets.PersonalAgentChip = mod.widgets.StageButton{
        width: 110 height: 32 padding: Inset{left: 8 right: 8}
        label_walk: Walk{width: Fill height: Fit}
        label_align: Align{x: 0.5 y: 0.5}
        draw_text +: {max_lines: 1 text_overflow: TextOverflow.Ellipsis}
        draw_bg +: {
            selected: instance(0.)
            pixel: fn(){
                let g = Sdf2d.viewport(self.pos*self.rect_size)
                g.box(0.5,0.5,self.rect_size.x-1.,self.rect_size.y-1.,3.)
                g.fill_keep(#x253348.mix(#x09616F,self.selected).mix(#x2F415A,self.hover*0.35))
                g.stroke(#x45546B.mix(#x72D3DF,self.selected),1.)
                return g.result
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
            screen_signal := Icon{visible: false icon_walk: Walk{width: 16 height: 16} draw_icon +: {svg: MeetGlyph.monitor_up color: #x72D3DF}}
            signals := View{width: Fit height: Fit spacing: 4
                mic_live := Icon{icon_walk: Walk{width: 16 height: 16} draw_icon +: {svg: MeetGlyph.mic color: #x10B981}}
                mic_off := Icon{icon_walk: Walk{width: 16 height: 16} draw_icon +: {svg: MeetGlyph.mic_off color: #xF87171}}
                cam_live := Icon{icon_walk: Walk{width: 16 height: 16} draw_icon +: {svg: MeetGlyph.video color: #xEDF2FA}}
                cam_off := Icon{icon_walk: Walk{width: 16 height: 16} draw_icon +: {svg: MeetGlyph.video_off color: #xF87171}}
            }
        }
        member_agents := mod.widgets.StageNote{visible: false flow: Flow.Right{wrap: true} draw_text +: {color: #x72D3DF text_style +: {font_size: 9.5}}}
        member_actions := View{height: Fit spacing: 5 align: Align{x: 1.} visible: false
            first := MemberAction{text: "静音"}
            forbid_mic := MemberAction{text: "禁麦"}
            cohost_btn := MemberAction{text: "设联席" visible: false}
            second := MemberAction{text: "移出" draw_text +: {color: #xFDA4AF}}
        }
    }

    mod.widgets.StageSource = View {
        width: 238 height: 174 flow: Overlay
        pick_source := mod.widgets.StageButton{
            width: Fill height: Fill text: ""
            draw_bg +: {
                chosen: instance(0.)
                pixel: fn(){
                    let s = self.rect_size
                    let g = Sdf2d.viewport(self.pos*s)
                    g.box(1.,1.,s.x-2.,s.y-2.,4.)
                    g.fill_keep(#x253348.mix(#x2F415A,self.hover).mix(#x163B44,self.chosen))
                    g.stroke(#x45546B.mix(#x72D3DF,self.chosen),1.+self.chosen)
                    return g.result
                }
            }
        }
        View{width: Fill height: Fill flow: Down padding: 5 spacing: 4
            thumb := View{
                width: Fill height: 128 show_bg: true align: Center
                draw_bg +: {
                    thumb_tex: texture_2d(float)
                    aspect: instance(0.)
                    pixel: fn(){
                        let s = self.rect_size
                        let g = Sdf2d.viewport(self.pos*s)
                        let mut ink = #x070B14
                        if self.aspect > 0. {
                            let ratio = s.x / max(1.,s.y) / self.aspect
                            let uv = (self.pos - 0.5) * vec2(max(1.,ratio),max(1.,1./ratio)) + 0.5
                            if uv.x >= 0. && uv.x <= 1. && uv.y >= 0. && uv.y <= 1. {
                                ink = self.thumb_tex.sample(uv)
                            }
                        }
                        g.box(0.,0.,s.x,s.y,3.)
                        g.fill(ink)
                        return g.result
                    }
                }
                display_icon := Icon{icon_walk: Walk{width: 32 height: 32} draw_icon +: {svg: MeetGlyph.monitor color: #x72D3DF}}
                window_icon := Icon{icon_walk: Walk{width: 32 height: 32} draw_icon +: {svg: MeetGlyph.app_window color: #x72D3DF}}
            }
            View{width: Fill height: Fill align: Align{y: 0.5} padding: Inset{left: 6 right: 6} spacing: 6
                source_title := Label{padding: 0 width: Fill max_lines: 1 flow: Right text_overflow: TextOverflow.Ellipsis draw_text +: {color: #xEDF2FA}}
                selected_icon := Icon{icon_walk: Walk{width: 16 height: 16} draw_icon +: {svg: MeetGlyph.square_check color: #x72D3DF}}
                unselected_icon := Icon{icon_walk: Walk{width: 16 height: 16} draw_icon +: {svg: MeetGlyph.square color: #x94A3B8}}
            }
        }
    }
}
