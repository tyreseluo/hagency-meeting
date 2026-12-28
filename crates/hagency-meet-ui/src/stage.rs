mod advisor;
mod members;
mod sources;
mod telemetry;
mod whisper;
use crate::{
    board::MeetBoard, common::*, video::tile, FrameError, MeetUiAction, ScreenShareQualityMode,
    ScreenShareQualityTier, ScreenShareSource, VideoTexture,
};
use hagency_meet_proto::{
    HostControlCommand as Command, MeetingInfo, ParticipantRole, ParticipantSummary,
};
use hagency_rtc::{AudioOutputRoute, DecodedVideoFrame};
use makepad_widgets::*;
use std::collections::{HashMap, VecDeque};

script_mod! {
    use mod.prelude.widgets.*
    use mod.widgets.*
    let Key = StageButton{width: Fill height: 36 padding: 0 draw_text +: {text_style +: {font_size: 9.5}}}
    let Caption = Label{padding: 0 draw_text +: {color: #xEDF2FA text_style +: {font_size: 11}}}
    let Quality = PersonalAgentChip{width: Fill height: 34 padding: 0}
    let EndButton = MeetDanger{
        width: 84 height: 40 padding: 0
        draw_text +: {text_style: theme.font_bold{font_size: 11.5}}
        draw_bg +: {color: #xC43245 color_default: #xC43245 color_hover: #xD93D52 color_down: #xA3182C color_focus: #xA3182C border_radius: 3.0}
    }
    let StageBody = View{width: Fill height: Fill flow: Down spacing: 10
            whisper_banner := RoundedView{
                visible: false width: Fill height: Fit flow: Down padding: 9 spacing: 6
                draw_bg +: {color: #x102A33 border_color: #x72D3DF border_size: 1 border_radius: 4.0}
                whisper_text := StageNote{flow: Flow.Right{wrap: true} draw_text +: {color: #xA5F3FC}}
                whisper_controls := View{width: Fill height: Fit align: Align{y: 0.5} spacing: 12
                    whisper_meter := View{width: Fill height: 8 show_bg: true
                        draw_bg +: {
                            level: instance(0.)
                            pixel: fn(){
                                let g = Sdf2d.viewport(self.pos*self.rect_size)
                                g.box(0.,0.,self.rect_size.x,8.,2.)
                                g.fill(#x25505D)
                                if self.level > 0. {
                                    g.box(0.,0.,max(4.,self.rect_size.x*self.level),8.,2.)
                                    g.fill(#x67E8F9)
                                }
                                return g.result
                            }
                        }
                    }
                    finish_whisper_btn := StagePrimary{width: 94 height: 34 text: "完成授意"}
                }
            }
            share_banner := RoundedView{
                visible: false width: Fill height: 44 padding: Inset{left: 14 right: 8} align: Align{y: 0.5} spacing: 8
                draw_bg +: {color: #x064E3B border_color: #x10B981 border_size: 1 border_radius: 5.0}
                sharing_dot := RoundedView{width: 8 height: 8 draw_bg +: {color: #x34D399 border_radius: 2.0}}
                sharing_label := Caption{width: Fill text: "您正在共享屏幕（参会成员均可实时查看）"}
                share_audio_btn := StageButton{text: "电脑声音: 未采集" padding: Inset{left: 5 right: 5}}
                share_quality_btn := StageButton{text: "自动 · 1080p60" padding: Inset{left: 8 right: 8} draw_text +: {color: #x72D3DF}}
                stop_share_banner_btn := EndButton{height: 30 text: "停止共享"}
            }
            center := View{
                width: Fill height: Fill spacing: 6
                canvas := View {
                    width: Fill height: Fill flow: Down
                    connecting_layer := View{visible: false width: Fill height: Fill align: Center
                        connecting_card := MeetPanel{visible: false width: 340 height: Fit align: Align{x: 0.5} padding: 18 spacing: 10
                            draw_bg +: {color: #x1B2636 border_color: #x334257 border_radius: 5.0}
                            spinner := StageSpinner{}
                            connecting_title := MeetTitle{width: Fit text: "正在加入会议" draw_text +: {color: #xEDF2FA}}
                            connecting_code := Caption{visible: false draw_text +: {color: #x72D3DF text_style: theme.font_code{font_size: 11}}}
                            connecting_detail := StageNote{width: Fit max_lines: 2 flow: Flow.Right{wrap: true} text_overflow: TextOverflow.Ellipsis}
                        }
                    }
                    empty_stage := View{width: Fill height: Fill align: Center
                        Caption{text: "等待成员加入"}
                    }
                    board := MeetBoard{}
                    pager := View{visible: false height: Fit align: Center spacing: 12
                        previous := StageButton{text: "上一页"}
                        page := Caption{text: "1 / 1"}
                        next := StageButton{text: "下一页"}
                    }
                }
                drawer := MeetPanel{
                    visible: false height: Fill width: 308 padding: 14
                    draw_bg +: {color: #x1B2636 border_color: #x334257}
                    View{height: Fit align: Align{y: 0.5}
                        panel_title := MeetTitle{text: "参会成员 (0)" draw_text +: {color: #xEDF2FA text_style +: {font_size: 13}}}
                        close_panel := StageButton{text: "收起"}
                    }
                    members_panel := View{
                        width: Fill height: Fill flow: Down spacing: 6
                        member_search := StageInput{empty_text: "搜索参会成员..."}
                        roster := ScrollYView{
                            width: Fill height: Fill flow: Down spacing: 6
                            waiting_section := View{visible: false height: Fit flow: Down spacing: 4
                                View{height: Fit align: Align{y: 0.5}
                                    waiting_title := StageNote{text: "等候室 (0)"}
                                    admit_all := StageButton{text: "全部准入" draw_text +: {color: #x72D3DF}}
                                }
                                waiting_list := View{height: Fit flow: Down spacing: 4}
                            }
                            people := View{height: Fit flow: Down spacing: 4}
                            no_matches := StageNote{visible: false text: "未找到匹配的参会成员"}
                        }
                        host_controls := View{height: Fit flow: Down spacing: 4 visible: false
                            View{height: Fit spacing: 4
                                mute_all := Key{text: "全员静音"}
                                forbid_all_mic := Key{text: "全员禁麦"}
                            }
                            View{height: Fit spacing: 4
                                lock := Key{text: "锁定会议"}
                                guest_share := Key{text: "允许访客共享"}
                            }
                        }
                        host_pin_bar := RoundedView{visible: false height: Fit padding: 5 spacing: 4 align: Align{y: 0.5}
                            draw_bg +: {color: #x163B44 border_radius: 3.0}
                            host_pin := StageNote{draw_text +: {color: #xEDF2FA}}
                            copy_host_pin := StageButton{text: "复制"}
                        }
                        claim_host_open := Key{text: "申请成为主持人" draw_text +: {color: #x72D3DF}}
                        claim_host_box := View{visible: false height: Fit flow: Down spacing: 6
                            claim_host_input := StageInput{is_password: true input_mode: mod.ime.InputMode.Numeric empty_text: "输入 6 位主持人密码"}
                            View{height: Fit spacing: 6
                                claim_host_cancel := Key{text: "取消"}
                                claim_host_submit := StagePrimary{width: Fill height: 36 text: "确认接管"}
                            }
                        }
                    }
                    advisor_panel := View{
                        visible: false width: Fill height: Fill flow: Down spacing: 10
                        StagePill{width: Fill height: 32 draw_bg +: {color: #x163B44}
                            advisor_light := View{width: 12 height: 12 show_bg: true
                                draw_bg +: {
                                    pulse: instance(0.)
                                    pixel: fn(){
                                        let g = Sdf2d.viewport(self.pos*self.rect_size)
                                        g.circle(6.,6.,3.5+self.pulse*2.)
                                        g.fill(#x10B981.mix(#x67E8F9,self.pulse))
                                        return g.result
                                    }
                                }
                            }
                            advisor_presence := StageNote{text: "静默旁听中 · 不抢话速记" draw_text +: {color: #xA7F3D0}}
                            advisor_pause := StageButton{width: 48 height: 26 padding: 0 text: "暂停"}
                        }
                        advisor_scroll := ScrollYView{width: Fill height: Fill flow: Down spacing: 8
                            personal_card := RoundedView{visible: false width: Fill height: Fit flow: Down padding: 10 spacing: 8
                                draw_bg +: {color: #x101F30 border_color: #x334257 border_size: 1 border_radius: 4.0}
                                StageNote{text: "随行个人 Agent（静默参会）" draw_text +: {color: #xEDF2FA}}
                                personal_chips := View{width: Fill height: Fit flow: Flow.Right{wrap: true} spacing: 6}
                                personal_summary := StageNote{draw_text +: {color: #x72D3DF}}
                            }
                            View{width: Fill height: Fit spacing: 6
                                ask_advisor_btn := StageButton{height: 38 width: Fill padding: 0 text: "请参谋给建议"}
                                catch_up_btn := StageButton{height: 38 width: Fill padding: 0 text: "迟到 10 秒补课"}
                            }
                            advisor_topic := StageNote{visible: false flow: Flow.Right{wrap: true}}
                            advisor_feed := View{height: Fit width: Fill flow: Down spacing: 8}
                            task_heading := StageNote{visible: false text: "待确认派单" draw_text +: {color: #xFBBF24}}
                            proposal_list := View{height: Fit width: Fill flow: Down spacing: 8}
                        }
                        View{width: Fill height: Fit spacing: 6
                            advisor_input := StageInput{empty_text: "点名 @Claude 提问，或输入议题请参谋分析…"}
                            advisor_send := StagePrimary{height: 36 width: 62 text: "提问"}
                        }
                    }
                    chat_panel := View{
                        visible: false width: Fill height: Fill flow: Down spacing: 8
                        messages_scroll := ScrollYView{width: Fill height: Fill flow: Down
                            chat_empty := StageNote{text: "暂无聊天消息，发送消息与参会者交流"}
                            messages := View{width: Fill height: Fit spacing: 8 flow: Down}
                        }
                        View{height: Fit spacing: 4
                            draft := StageInput{empty_text: "发送消息"}
                            send := StagePrimary{height: 36 text: "发送"}
                        }
                    }
                    leave_panel := View{visible: false height: Fit flow: Down spacing: 10
                        end_all := MeetDanger{width: Fill text: "结束全员会议"}
                        leave_only := StageButton{width: Fill text: "仅自己离开"}
                    }
                }
            }
            footer := View{width: Fill height: Fit align: Center
                dock := RoundedView{
                    width: Fit height: 64 align: Center padding: Inset{left: 14 right: 14 top: 6 bottom: 6} spacing: 6
                    draw_bg +: {color: #x1B2636F2 border_color: #x334257 border_size: 1 border_radius: 5.0}
                    media := View{width: Fit height: 50 spacing: 6 align: Center
                        mute := StageToolBtn{text: "对外麦" draw_icon +: {svg: MeetGlyph.mic_off color: #xF87171} draw_bg +: {off_state: 1.}}
                        whisper_btn := StageToolBtn{visible: false text: "对内说" draw_icon +: {svg: MeetGlyph.sparkles} draw_bg +: {highlight: 1.}}
                        camera := StageToolBtn{text: "开启视频" draw_icon +: {svg: MeetGlyph.video_off color: #xF87171} draw_bg +: {off_state: 1.}}
                        share := StageToolBtn{text: "共享屏幕" draw_icon +: {svg: MeetGlyph.monitor_up} draw_bg +: {highlight: 1.}}
                        record_btn := StageToolBtn{text: "录制" draw_icon +: {svg: MeetGlyph.disc} draw_bg +: {highlight: 1.}}
                        hand := StageToolBtn{text: "举手" draw_icon +: {svg: MeetGlyph.hand} draw_bg +: {highlight: 1.}}
                    }
                    divider := StageRule{}
                    session := View{width: Fit height: 50 spacing: 6 align: Center
                        View{width: Fit height: Fit flow: Overlay align: Align{x: 1.}
                            advisor_btn := StageToolBtn{text: "AI 参谋" draw_icon +: {svg: MeetGlyph.sparkles color: #x72D3DF}}
                            advisor_dot := StageIndicator{draw_bg +: {color: #xFBBF24}}
                        }
                        invite := StageToolBtn{text: "邀请" draw_icon +: {svg: MeetGlyph.user_plus}}
                        View{width: Fit height: Fit flow: Overlay align: Align{x: 1.}
                            members := StageToolBtn{text: "成员(0)" draw_icon +: {svg: MeetGlyph.users}}
                            waiting_dot := StageIndicator{draw_bg +: {color: #xFBBF24}}
                        }
                        View{width: Fit height: Fit flow: Overlay align: Align{x: 1.}
                            chat := StageToolBtn{text: "聊天" draw_icon +: {svg: MeetGlyph.message_square}}
                            unread_dot := StageIndicator{}
                        }
                        StageRule{}
                        leave := EndButton{text: "离开"}
                    }
                }
            }
    }
    mod.widgets.MeetingStageViewBase = #(MeetingStageView::register_widget(vm))
    mod.widgets.MeetingStageView = set_type_default() do mod.widgets.MeetingStageViewBase {
        width: Fill height: Fill flow: Overlay padding: 12 show_bg: true
        draw_bg +: {pixel: fn(){return #x101722}}
        stage_content := View{width: Fill height: Fill flow: Down spacing: 10
            header := RoundedView{
                width: Fill height: 44 padding: Inset{left: 14 right: 14} align: Align{y: 0.5} spacing: 8
                draw_bg +: {
                    color: #x1B2636 border_radius: 5.0
                    pixel: fn(){
                        let p = self.pos*self.rect_size
                        if self.border_radius < 0.5 {
                            if p.y >= self.rect_size.y-1. {return #x27364B}
                            return self.color
                        }
                        let g = Sdf2d.viewport(p)
                        g.box(0.,0.,self.rect_size.x,self.rect_size.y,self.border_radius)
                        g.fill(self.color)
                        return g.result
                    }
                }
                info := View{
                    width: Fill height: Fit spacing: 10 align: Align{y: 0.5}
                    title_group := View{width: Fit height: Fit align: Align{y: 0.5} spacing: 8
                        shield := Icon{visible: false icon_walk: Walk{width: 22 height: 22} draw_icon +: {svg: MeetGlyph.shield_check color: #x34D399}}
                        subject := MeetTitle{width: Fit text: "会议" draw_text +: {color: #xEDF2FA text_style +: {font_size: 14}}}
                        rec_pill := StagePill{visible: false draw_bg +: {color: #x7F1D1D}
                            RoundedView{width: 7 height: 7 draw_bg +: {color: #xEF4444 border_radius: 2.0}}
                            rec_text := Caption{text: "录制中" max_lines: 1 text_overflow: TextOverflow.Ellipsis}
                        }
                    }
                    metadata := View{width: Fit height: Fit spacing: 10 align: Align{y: 0.5}
                        code_pill := StagePill {
                            code := Caption{text: "连接中" draw_text +: {color: #x94A3B8}}
                        }
                        time_pill := StagePill {
                            RoundedView{width: 7 height: 7 draw_bg +: {color: #x10B981 border_radius: 2.0}}
                            clock := Caption{text: "00:00"}
                        }
                        net_pill := StageSignal{}
                        copy := StageButton{height: 28 padding: Inset{left: 10 right: 10} text: "复制邀请"}
                    }
                }
                tools := View {
                    width: Fit height: Fit spacing: 8 align: Align{y: 0.5}
                    mode := StageIconBtn{draw_icon +: {svg: MeetGlyph.speaker_view}}
                    route := StageButton{text: "扬声器" visible: false}
                    flip := StageButton{text: "翻转镜头" visible: false}
                    mini := StageIconBtn{draw_icon +: {svg: MeetGlyph.picture_in_picture}}
                }
            }
            stage_body := StageBody{}
        }
        net_anchor := View{width: Fill height: Fit align: Align{x: 0.5} visible: false
            net_popover := MeetPanel{width: 312 height: Fit padding: 14 spacing: 10 visible: false
                draw_bg +: {color: #x1B2636 border_color: #x45546B border_radius: 5.}
                View{height: Fit align: Align{y: 0.5} spacing: 6
                    MeetTitle{text: "网络与媒体质量" draw_text +: {color: #xEDF2FA text_style +: {font_size: 13}}}
                    net_close := StageButton{text: "收起"}
                }
                SolidView{width: Fill height: 1 draw_bg +: {color: #x334257}}
                View{height: Fit align: Align{y: 0.5}
                    StageNote{text: "网络状态"}
                    net_status := Caption{text: "测速中"}
                }
                View{height: Fit align: Align{y: 0.5}
                    StageNote{text: "往返延迟"}
                    net_latency := Caption{text: "—  ·  抖动 —"}
                }
                View{height: Fit align: Align{y: 0.5}
                    StageNote{text: "丢包率"}
                    net_loss := Caption{text: "—"}
                }
                View{height: Fit align: Align{y: 0.5}
                    StageNote{text: "实时码率"}
                    net_rate := Caption{text: "—"}
                }
                StageNote{text: "画面规格 / 通道"}
                net_media := Caption{width: Fill max_lines: 1 text_overflow: TextOverflow.Ellipsis text: "—"}
            }
        }
        sources_backdrop := SolidView{visible: false width: Fill height: Fill align: Center draw_bg +: {color: #x050B16BF}
            sources_panel := MeetPanel{
                visible: false width: 788 height: 646 padding: 14 spacing: 12
                draw_bg +: {color: #x1B2636 border_color: #x45546B border_radius: 5.}
                View{width: Fill height: Fit spacing: 6 align: Align{y: 0.5}
                    source_heading := Caption{width: Fill text: "选择要共享的内容" max_lines: 1 text_overflow: TextOverflow.Ellipsis draw_text +: {text_style: theme.font_bold{font_size: 13}}}
                    refresh_sources := StageButton{height: 34 text: "刷新预览"}
                    close_sources := StageButton{height: 34 text: "关闭"}
                }
                ScrollYView{width: Fill height: Fill flow: Down spacing: 10
                    displays_title := StageNote{text: "桌面屏幕"}
                    displays := View{width: Fill height: Fit flow: Flow.Right{wrap: true} spacing: 12}
                    windows_title := StageNote{text: "应用窗口"}
                    windows := View{width: Fill height: Fit flow: Flow.Right{wrap: true} spacing: 12}
                }
                SolidView{height: 1 width: Fill draw_bg +: {color: #x334257}}
                quality_options := View{width: Fill height: Fit spacing: 6
                    View{width: Fill height: Fit spacing: 6
                        quality_auto := Quality{text: "自动"}
                        quality_2k := Quality{text: "超清 2K"}
                    }
                    View{width: Fill height: Fit spacing: 6
                        quality_1080p := Quality{text: "高清 1080p"}
                        quality_720p := Quality{text: "流畅 720p"}
                    }
                }
                View{width: Fill height: Fit spacing: 8 align: Align{y: 0.5}
                    share_audio_toggle := MeetToggle{
                        text: "共享电脑声音"
                        animator +: {active +: {default: @on}}
                        draw_text +: {color: #xEDF2FA color_active: #x72D3DF color_hover: #fff color_focus: #fff}
                    }
                    View{width: Fill height: Fit
                        source_hint := StageNote{width: Fill text: "双击预览可直接共享"}
                    }
                    start_share := StagePrimary{width: 114 height: 42 text: "开始共享"}
                }
            }
        }
        toast := MeetToast{}
        takeover := SolidView{visible: false width: Fill height: Fill align: Center draw_bg +: {color: #x050B16AA}
            request_card := MeetPanel{width: 380 padding: 20 spacing: 16
                draw_bg +: {color: #x1B2636 border_radius: 5.0 border_color: #x334257}
                MeetTitle{text: "共享屏幕申请" draw_text +: {color: #xEDF2FA}}
                request_message := StageNote{max_lines: 4 text_overflow: TextOverflow.Ellipsis}
                View{height: Fit spacing: 8 align: Align{x: 1.}
                    reject := StageButton{height: 38 width: 84 text: "拒绝"}
                    approve := StagePrimary{height: 38 width: 110 text: "同意让出"}
                }
            }
        }
    }
}

#[derive(Default, PartialEq, Clone, Copy)]
enum Drawer {
    #[default]
    Closed,
    Members,
    Chat,
    Advisor,
    Sources,
    Leave,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum MeetingSecurity {
    #[default]
    Unknown,
    Tls,
    EndToEnd,
}

struct Stage {
    meeting: Option<MeetingInfo>,
    security: MeetingSecurity,
    participants: Vec<ParticipantSummary>,
    early_share: Option<(ParticipantSummary, f64)>,
    early_cameras: HashMap<String, f64>,
    waiting: Vec<(String, String)>,
    local_peer: Option<String>,
    local_role: ParticipantRole,
    host_passcode: Option<String>,
    self_unmute_blocked: bool,
    locked: bool,
    guest_share_allowed: bool,
    hand_raised: bool,
    search: String,
    microphone: bool,
    whispering: bool,
    whisper_key: bool,
    whisper_count: usize,
    local_media_set: bool,
    camera: bool,
    sharing: bool,
    flip: bool,
    route: AudioOutputRoute,
    gallery: bool,
    landscape_fullscreen: bool,
    mode_icon_gallery: Option<bool>,
    compact: bool,
    page: usize,
    drawer: Drawer,
    advisor: advisor::Advisor,
    messages: VecDeque<WidgetRef>,
    sources: Vec<ScreenShareSource>,
    source_rows: Vec<(String, WidgetRef)>,
    selected_source: Option<String>,
    source_click: Option<f64>,
    source_textures: HashMap<String, VideoTexture>,
    share_audio: bool,
    share_audio_active: bool,
    share_quality_mode: ScreenShareQualityMode,
    share_quality_tier: ScreenShareQualityTier,
    dock_layout: Option<(u8, u8, bool, bool)>,
    member_views: HashMap<String, WidgetRef>,
    waiting_views: HashMap<String, WidgetRef>,
    start: Option<f64>,
    elapsed: u64,
    timer: Timer,
    frames: HashMap<(String, bool), VideoTexture>,
    levels: HashMap<String, f32>,
    animation: NextFrame,
    connecting_since: Option<f64>,
    spotlight: Option<(String, bool)>,
}

impl Default for Stage {
    fn default() -> Self {
        Self {
            meeting: Default::default(),
            security: Default::default(),
            participants: Default::default(),
            early_share: None,
            early_cameras: HashMap::new(),
            waiting: Default::default(),
            local_peer: Default::default(),
            local_role: ParticipantRole::Member,
            host_passcode: None,
            self_unmute_blocked: false,
            locked: Default::default(),
            guest_share_allowed: false,
            hand_raised: false,
            search: String::new(),
            microphone: Default::default(),
            whispering: false,
            whisper_key: false,
            whisper_count: 0,
            local_media_set: false,
            camera: Default::default(),
            sharing: Default::default(),
            flip: Default::default(),
            route: Default::default(),
            gallery: true,
            landscape_fullscreen: false,
            mode_icon_gallery: None,
            compact: Default::default(),
            page: Default::default(),
            drawer: Default::default(),
            advisor: Default::default(),
            messages: Default::default(),
            sources: Default::default(),
            source_rows: Default::default(),
            selected_source: None,
            source_click: None,
            source_textures: HashMap::new(),
            share_audio: true,
            share_audio_active: false,
            share_quality_mode: Default::default(),
            share_quality_tier: Default::default(),
            dock_layout: Default::default(),
            member_views: HashMap::new(),
            waiting_views: HashMap::new(),
            start: Default::default(),
            elapsed: Default::default(),
            timer: Default::default(),
            frames: Default::default(),
            levels: Default::default(),
            animation: Default::default(),
            connecting_since: None,
            spotlight: Default::default(),
        }
    }
}

#[derive(Script, ScriptHook, Widget)]
pub struct MeetingStageView {
    #[source]
    source: ScriptObjectRef,
    #[deref]
    view: View,
    #[rust]
    state: Stage,
    #[rust]
    integrated_titlebar: (bool, f64, f64),
    #[rust]
    toast: ToastState,
    #[rust]
    request: Takeover,
    #[rust]
    local_recording: bool,
    #[rust]
    recording: Option<String>,
}

impl MeetingStageViewRef {
    pub fn set_external_video_frame(
        &self,
        cx: &mut Cx,
        stream_key: &str,
        frame: Option<(Texture, u32, u32)>,
    ) {
        if let Some(mut stage) = self.borrow_mut() {
            stage.set_external_video_frame(cx, stream_key, frame);
        }
    }

    pub fn clear_video_frame(&self, cx: &mut Cx, stream_key: &str) {
        if let Some(mut stage) = self.borrow_mut() {
            stage.clear_video_frame(cx, stream_key);
        }
    }
}

impl MeetingStageView {
    /// Reserve the host window controls while keeping the meeting body inset.
    pub fn set_integrated_titlebar(
        &mut self,
        cx: &mut Cx,
        active: bool,
        left_inset: f64,
        right_inset: f64,
    ) {
        let next = (active, left_inset.max(0.), right_inset.max(0.));
        if self.integrated_titlebar == next {
            return;
        }
        self.integrated_titlebar = next;
        self.view(cx, ids!(header)).set_uniform(
            cx,
            id!(border_radius),
            &[if active { 0. } else { 5. }],
        );
        self.redraw(cx);
    }

    /// Outside a live header the host decides. Buttons and overlays own their hits.
    pub fn is_header_drag_point(&self, cx: &Cx, abs: Vec2d) -> Option<bool> {
        if !self.view.visible() || !self.widget(cx, ids!(stage_content)).visible() {
            return None;
        }
        let hit = |widget: &WidgetRef| {
            let area = widget.area();
            if !widget.visible() || !area.is_valid(cx) {
                return false;
            }
            let rect = area.rect(cx);
            rect.size.x > 0. && rect.size.y > 0. && rect.contains(abs)
        };
        let header = self.widget(cx, ids!(header));
        if !hit(&header) {
            return None;
        }
        // Match exclusive event routing even before a newly opened modal draws.
        // The network popover only intercepts points within its own bounds.
        if self.is_source_picker_open()
            || self.widget(cx, ids!(sources_backdrop)).visible()
            || self.widget(cx, ids!(takeover)).visible()
            || hit(&self.widget(cx, ids!(net_popover)))
        {
            return Some(false);
        }
        for id in [
            id!(net_pill),
            id!(copy),
            id!(mode),
            id!(route),
            id!(flip),
            id!(mini),
        ] {
            if hit(&header.widget(cx, &[id])) {
                return Some(false);
            }
        }
        Some(true)
    }

    pub fn show_toast(&mut self, cx: &mut Cx, message: &str, is_error: bool) {
        self.toast.show(cx, &mut self.view, message, is_error);
    }
    pub fn set_screen_share_request(&mut self, cx: &mut Cx, request: Option<(String, String)>) {
        self.request.set(cx, &mut self.view, request, false);
    }
    pub fn set_recording_state(
        &mut self,
        cx: &mut Cx,
        local_recording: bool,
        room_recording_active: bool,
        recorder_name: Option<&str>,
    ) {
        if self.local_recording != local_recording {
            let mut button = self.widget(cx, ids!(record_btn));
            if local_recording {
                script_apply_eval!(cx,button,{draw_icon +: {svg: mod.widgets.MeetGlyph.square color: #xEF4444}});
            } else {
                script_apply_eval!(cx,button,{draw_icon +: {svg: mod.widgets.MeetGlyph.disc color: #xEDF2FA}});
            }
        }
        self.local_recording = local_recording;
        self.recording = (local_recording || room_recording_active).then(|| {
            match recorder_name.map(str::trim).filter(|n| !n.is_empty()) {
                Some(name) if !local_recording => format!("录制中 · {name}"),
                _ => "录制中".to_owned(),
            }
        });
        self.widget(cx, ids!(rec_pill))
            .set_visible(cx, self.recording.is_some());
        self.widget(cx, ids!(record_btn)).set_text(
            cx,
            if local_recording {
                "停止录制"
            } else {
                "录制"
            },
        );
        if let Some(mut b) = self.button(cx, ids!(record_btn)).borrow_mut() {
            b.draw_bg.set_dyn_instance(
                cx,
                id!(off_state),
                &[if local_recording { 1. } else { 0. }],
            );
        }
        self.redraw(cx);
    }
    pub fn is_landscape_fullscreen(&self) -> bool {
        self.state.landscape_fullscreen
    }

    fn reset_zoom(&self, cx: &mut Cx) {
        if let Some(mut board) = self.widget(cx, ids!(board)).borrow_mut::<MeetBoard>() {
            board.reset_zoom(cx);
        }
    }

    /// Apply a host change without echoing a browser fullscreen event back to it.
    pub fn set_landscape_fullscreen(&mut self, cx: &mut Cx, active: bool) {
        if active == self.state.landscape_fullscreen || (active && self.presenter().is_none()) {
            return;
        }
        self.state.landscape_fullscreen = active;
        if active {
            self.state.gallery = false;
            self.show_drawer(cx, Drawer::Closed);
            self.show_network(cx, false);
        }
        self.reset_zoom(cx);
        self.redraw(cx);
    }

    fn request_fullscreen(&mut self, cx: &mut Cx, active: bool) {
        let was = self.state.landscape_fullscreen;
        self.set_landscape_fullscreen(cx, active);
        if was != self.state.landscape_fullscreen {
            cx.action(MeetUiAction::SetLandscapeFullscreen(active));
        }
    }

    fn check_presenter(&mut self, cx: &mut Cx) {
        if self.state.landscape_fullscreen && self.presenter().is_none() {
            self.request_fullscreen(cx, false);
        }
    }

    pub fn set_meeting(&mut self, cx: &mut Cx, mut meeting: MeetingInfo) {
        if self
            .state
            .meeting
            .as_ref()
            .is_none_or(|m| m.meeting_id != meeting.meeting_id)
        {
            if self.state.meeting.is_some() {
                if self.state.timer.0 != 0 {
                    cx.stop_timer(self.state.timer);
                }
                self.set_screen_share_request(cx, None);
                self.show_toast(cx, "", false);
                self.set_recording_state(cx, false, false, None);
                self.set_private_whisper(cx, false, 0., 0);
                self.show_drawer(cx, Drawer::Closed);
                self.request_fullscreen(cx, false);
                self.state = Stage {
                    flip: self.state.flip,
                    share_audio: self.state.share_audio,
                    share_quality_mode: self.state.share_quality_mode,
                    share_quality_tier: self.state.share_quality_tier,
                    ..Default::default()
                };
                self.reset_advisor(cx);
                self.show_network(cx, false);
                self.set_network_quality(cx, Default::default());
                self.set_connecting_state(cx, false, "");
                replace_rows(cx, self.view(cx, ids!(messages)), vec![]);
                self.widget(cx, ids!(draft)).set_text(cx, "");
                self.widget(cx, ids!(member_search)).set_text(cx, "");
                self.widget(cx, ids!(unread_dot)).set_visible(cx, false);
                self.widget(cx, ids!(chat_empty)).set_visible(cx, true);
                self.set_hand_raised(cx, false);
                self.set_participants(cx, vec![]);
                self.set_host(cx, false);
                self.set_media(cx, false, false, false);
                self.set_audio_route(cx, AudioOutputRoute::Speaker);
            }
            let elapsed = meeting
                .server_now_ms
                .zip(meeting.live_started_at_ms)
                .map_or(0, |(now, start)| {
                    (now.saturating_sub(start).max(0) / 1000) as u64
                });
            self.set_elapsed(cx, elapsed);
        }
        self.widget(cx, ids!(subject)).set_text(cx, &meeting.title);
        self.set_locked(cx, meeting.locked);
        self.set_guest_screen_share_allowed(cx, meeting.guest_screen_share_allowed);
        self.set_recording_state(
            cx,
            self.local_recording,
            meeting.recording_active,
            meeting.recording_by_name.as_deref(),
        );
        // Keep the private credential out of the MeetingInfo used for invitations.
        if let Some(pin) = meeting.host_passcode.take() {
            self.set_host_passcode(cx, Some(&pin));
        }
        self.widget(cx, ids!(connecting_title))
            .set_text(cx, &meeting.title);
        self.widget(cx, ids!(connecting_code))
            .set_text(cx, &meeting.formatted_code);
        self.widget(cx, ids!(connecting_code))
            .set_visible(cx, !meeting.formatted_code.is_empty());
        self.state.meeting = Some(meeting);
        self.set_security(cx, self.state.security);
    }
    /// Show a security badge only for the transport verified by the session.
    pub fn set_security(&mut self, cx: &mut Cx, security: MeetingSecurity) {
        self.state.security = security;
        self.widget(cx, ids!(shield))
            .set_visible(cx, security != MeetingSecurity::Unknown);
        self.display_code(cx, false);
        self.redraw(cx);
    }
    fn display_code(&self, cx: &mut Cx, short: bool) {
        let prefix = match self.state.security {
            _ if short => "",
            MeetingSecurity::Unknown => "",
            MeetingSecurity::Tls => "TLS · ",
            MeetingSecurity::EndToEnd => "E2E · ",
        };
        if let Some(m) = &self.state.meeting {
            self.widget(cx, ids!(code))
                .set_text(cx, &format!("{prefix}{}", m.formatted_code));
        }
    }
    pub fn set_elapsed(&mut self, cx: &mut Cx, seconds: u64) {
        self.state.start = Some(Cx::monotonic_now());
        self.state.elapsed = seconds;
        self.redraw(cx);
    }
    pub fn set_supports_camera_flip(&mut self, cx: &mut Cx, enabled: bool) {
        self.state.flip = enabled;
        self.redraw(cx);
    }
    pub fn set_local_peer(&mut self, cx: &mut Cx, peer_id: &str) {
        self.state.local_peer = Some(peer_id.into());
        if let Some((role, blocked)) = self.local_permissions() {
            self.set_local_role(cx, role);
            self.set_self_unmute_blocked(cx, blocked);
        }
        self.sync_local_hand(cx);
    }
    fn sync_local_hand(&mut self, cx: &mut Cx) {
        let raised = self
            .state
            .participants
            .iter()
            .find(|p| Some(&p.peer_id) == self.state.local_peer.as_ref())
            .map(|p| p.hand_raised);
        if let Some(raised) = raised.filter(|raised| *raised != self.state.hand_raised) {
            self.set_hand_raised(cx, raised);
        } else {
            self.refresh_members(cx);
        }
    }
    fn local_permissions(&self) -> Option<(ParticipantRole, bool)> {
        let id = self.state.local_peer.as_ref()?;
        self.state
            .participants
            .iter()
            .find(|p| &p.peer_id == id)
            .map(|p| (p.role, p.unmute_blocked))
    }
    fn is_host(&self) -> bool {
        self.state.local_role == ParticipantRole::Host
    }
    fn is_moderator(&self) -> bool {
        matches!(
            self.state.local_role,
            ParticipantRole::Host | ParticipantRole::CoHost
        )
    }
    pub fn set_host(&mut self, cx: &mut Cx, host: bool) {
        let role = if !host {
            ParticipantRole::Member
        } else if self.is_moderator() {
            self.state.local_role
        } else {
            ParticipantRole::Host
        };
        self.set_local_role(cx, role);
    }
    pub fn set_local_role(&mut self, cx: &mut Cx, role: ParticipantRole) {
        if self.is_host() && role != ParticipantRole::Host {
            self.state.host_passcode = None;
        }
        self.state.local_role = role;
        self.widget(cx, ids!(leave))
            .set_text(cx, if self.is_host() { "结束" } else { "离开" });
        if !self.is_host() && self.state.drawer == Drawer::Leave {
            self.show_drawer(cx, Drawer::Closed);
        }
        self.sync_host_controls(cx);
        self.refresh_members(cx);
        self.redraw(cx);
    }
    pub fn set_host_passcode(&mut self, cx: &mut Cx, host_passcode: Option<&str>) {
        self.state.host_passcode = host_passcode
            .filter(|pin| !pin.is_empty())
            .map(str::to_owned);
        self.sync_host_controls(cx);
        self.redraw(cx);
    }
    pub fn set_self_unmute_blocked(&mut self, cx: &mut Cx, blocked: bool) {
        if self.state.self_unmute_blocked != blocked {
            self.state.self_unmute_blocked = blocked;
            self.refresh_members(cx);
        }
    }
    pub fn set_locked(&mut self, cx: &mut Cx, locked: bool) {
        self.state.locked = locked;
        self.widget(cx, ids!(lock))
            .set_text(cx, if locked { "已锁定" } else { "锁定会议" });
    }
    pub fn set_guest_screen_share_allowed(&mut self, cx: &mut Cx, allowed: bool) {
        self.state.guest_share_allowed = allowed;
        self.widget(cx, ids!(guest_share)).set_text(
            cx,
            if allowed {
                "禁止访客共享"
            } else {
                "允许访客共享"
            },
        );
    }
    pub fn set_hand_raised(&mut self, cx: &mut Cx, raised: bool) {
        let mut hand = self.widget(cx, ids!(hand));
        if raised {
            script_apply_eval!(cx,hand,{draw_icon +: {color: #xFBBF24}});
        } else {
            script_apply_eval!(cx,hand,{draw_icon +: {color: #xEDF2FA}});
        }
        self.state.hand_raised = raised;
        self.widget(cx, ids!(hand))
            .set_text(cx, if raised { "手放下" } else { "举手" });
        if let Some(mut button) = self.button(cx, ids!(hand)).borrow_mut() {
            button
                .draw_bg
                .set_dyn_instance(cx, id!(off_state), &[if raised { 1. } else { 0. }]);
        }
        if let Some(peer) = self
            .state
            .participants
            .iter_mut()
            .find(|p| Some(&p.peer_id) == self.state.local_peer.as_ref())
        {
            peer.hand_raised = raised;
        }
        self.refresh_members(cx);
        self.redraw(cx);
    }
    pub fn set_media(&mut self, cx: &mut Cx, microphone: bool, camera: bool, sharing: bool) {
        crate::icons::media(cx, self.widget(cx, ids!(mute)), false, !microphone);
        crate::icons::media(cx, self.widget(cx, ids!(camera)), true, !camera);
        let mut share = self.widget(cx, ids!(share));
        if sharing {
            script_apply_eval!(cx,share,{draw_icon +: {svg: mod.widgets.MeetGlyph.monitor_off color: #x34D399}});
        } else {
            script_apply_eval!(cx,share,{draw_icon +: {svg: mod.widgets.MeetGlyph.monitor_up color: #xEDF2FA}});
        }
        self.state.microphone = microphone;
        self.state.local_media_set = true;
        for (stream, enabled) in [("local", camera), ("local-screen", sharing)] {
            if !enabled
                && self
                    .state
                    .frames
                    .get(&self.stream_key(stream))
                    .is_some_and(VideoTexture::is_external)
            {
                self.clear_video_frame(cx, stream);
            }
        }
        self.state.camera = camera;
        self.state.sharing = sharing;
        if !sharing {
            self.set_screen_share_audio(cx, self.state.share_audio, false);
        }
        self.widget(cx, ids!(share_banner))
            .set_visible(cx, sharing && !self.state.landscape_fullscreen);
        if sharing && self.state.drawer == Drawer::Sources {
            self.show_drawer(cx, Drawer::Closed);
        }
        for (id, off) in [
            (id!(mute), !microphone),
            (id!(camera), !camera),
            (id!(share), sharing),
        ] {
            if let Some(mut b) = self.button(cx, &[id]).borrow_mut() {
                b.draw_bg
                    .set_dyn_instance(cx, id!(off_state), &[if off { 1. } else { 0. }]);
            }
        }
        self.redraw(cx);
        self.widget(cx, ids!(camera)).set_text(
            cx,
            if camera {
                "停止视频"
            } else {
                "开启视频"
            },
        );
        self.widget(cx, ids!(share)).set_text(
            cx,
            if sharing {
                "停止共享"
            } else {
                "共享屏幕"
            },
        );
    }
    pub fn is_source_picker_open(&self) -> bool {
        self.state.drawer == Drawer::Sources
    }

    pub fn screen_share_quality_mode(&self) -> ScreenShareQualityMode {
        self.state.share_quality_mode
    }

    pub fn set_screen_share_quality(
        &mut self,
        cx: &mut Cx,
        mode: ScreenShareQualityMode,
        active_tier: ScreenShareQualityTier,
    ) {
        self.state.share_quality_mode = mode;
        self.state.share_quality_tier = active_tier;
        self.highlight_quality(cx);
    }

    /// Refresh the offered targets by opaque ID. If a selected window goes
    /// away, require another explicit selection before accepting the picker.
    pub fn set_screen_share_sources(&mut self, cx: &mut Cx, mut sources: Vec<ScreenShareSource>) {
        if !self.is_source_picker_open() {
            sources::discard_previews(&mut sources);
        }
        if self.state.sources == sources {
            return;
        }
        self.state.sources = sources;
        if !self
            .state
            .sources
            .iter()
            .any(|s| Some(&s.id) == self.state.selected_source.as_ref())
        {
            self.state.selected_source = None;
            self.state.source_click = None;
        }
        if self.state.drawer == Drawer::Sources {
            if self.state.sources.is_empty() {
                self.show_drawer(cx, Drawer::Closed);
            } else {
                self.refresh_sources(cx);
            }
        }
    }
    fn refresh_sources(&mut self, cx: &mut Cx) {
        self.state.source_rows.clear();
        let mut previous = std::mem::take(&mut self.state.source_textures);
        self.highlight_quality(cx);
        let mut displays = Vec::new();
        let mut windows = Vec::new();
        for source in &self.state.sources {
            let row = cx.with_vm(|vm| {
                let value = script_eval!(vm,{use mod.widgets.* StageSource{}});
                WidgetRef::script_from_value(vm, value)
            });
            row.widget(cx, ids!(source_title))
                .set_text(cx, &source.title);
            if let Some(texture) = sources::thumbnail(cx, &row, source, previous.remove(&source.id))
            {
                self.state
                    .source_textures
                    .insert(source.id.clone(), texture);
            }
            self.state
                .source_rows
                .push((source.id.clone(), row.clone()));
            if source.is_display {
                displays.push(row)
            } else {
                windows.push(row)
            }
        }
        self.widget(cx, ids!(displays_title))
            .set_visible(cx, !displays.is_empty());
        self.widget(cx, ids!(windows_title))
            .set_visible(cx, !windows.is_empty());
        replace_rows(cx, self.view(cx, ids!(displays)), displays);
        replace_rows(cx, self.view(cx, ids!(windows)), windows);
        self.highlight_source(cx);
    }
    fn highlight_source(&mut self, cx: &mut Cx) {
        for (id, row) in &self.state.source_rows {
            if let Some(mut button) = row.button(cx, ids!(pick_source)).borrow_mut() {
                let checked = Some(id) == self.state.selected_source.as_ref();
                row.widget(cx, ids!(selected_icon)).set_visible(cx, checked);
                row.widget(cx, ids!(unselected_icon))
                    .set_visible(cx, !checked);
                button
                    .draw_bg
                    .set_dyn_instance(cx, id!(chosen), &[if checked { 1. } else { 0. }]);
            }
        }
        self.button(cx, ids!(start_share))
            .set_enabled(cx, self.state.selected_source.is_some());
        self.redraw(cx);
    }
    fn request_share(&mut self, cx: &mut Cx, enabled: bool, source: Option<String>) {
        self.set_media(cx, self.state.microphone, self.state.camera, enabled);
        // One request per click. The host confirms or rolls back via set_media.
        cx.action(match source {
            Some(source_id) => MeetUiAction::StartScreenShareWithSource { source_id },
            None => MeetUiAction::SetScreenSharing(enabled),
        });
    }
    pub fn set_audio_route(&mut self, cx: &mut Cx, route: AudioOutputRoute) {
        self.state.route = route;
        self.widget(cx, ids!(route)).set_text(
            cx,
            match route {
                AudioOutputRoute::Speaker => "扬声器",
                AudioOutputRoute::Earpiece => "听筒",
                AudioOutputRoute::Headphones => "耳机",
                AudioOutputRoute::Bluetooth => "蓝牙",
            },
        );
    }
    pub fn set_waiting(&mut self, cx: &mut Cx, waiting: Vec<(String, String)>) {
        if self.state.waiting != waiting {
            self.state.waiting = waiting;
            self.refresh_members(cx);
        }
    }
    pub(super) fn expire_early_cameras(&mut self, now: f64) {
        let frames = &mut self.state.frames;
        self.state.early_cameras.retain(|id, last| {
            if now - *last >= 3. {
                frames.remove(&(id.clone(), false));
                return false;
            }
            true
        });
    }

    pub fn set_participants(&mut self, cx: &mut Cx, peers: Vec<ParticipantSummary>) {
        // An unmute arriving before the next draw must not revive expired pixels.
        self.expire_early_cameras(Cx::monotonic_now());
        let previous = &self.state.participants;
        let changed = previous.len() != peers.len()
            || previous
                .iter()
                .zip(&peers)
                .any(|(a, b)| members::row_changed(a, b));
        let announced = peers.iter().find(|p| p.screen_sharing);
        let old = self.presenter().map(|p| p.peer_id.clone());
        if let Some(active) = announced {
            if old.as_ref() != Some(&active.peer_id) {
                self.state.gallery = false;
                self.state.page = 0;
            }
            self.state.early_share = None;
        } else if let Some((hint, _)) = &mut self.state.early_share {
            if let Some(p) = peers.iter().find(|p| p.peer_id == hint.peer_id) {
                *hint = p.clone();
            } else if previous.iter().any(|p| p.peer_id == hint.peer_id) {
                self.state.early_share = None;
            }
        }
        self.state
            .levels
            .retain(|id, _| peers.iter().any(|p| p.peer_id == *id));
        // Only muted -> muted updates (e.g. speaking levels) keep a pending
        // frame. Unmute promotes it to live video, and a fresh mute discards it.
        self.state.early_cameras.retain(|id, _| {
            previous.iter().any(|p| p.peer_id == *id && p.video_muted)
                && peers.iter().any(|p| p.peer_id == *id && p.video_muted)
        });
        let early = self.state.early_share.as_ref().map(|(p, _)| &p.peer_id);
        self.state.frames.retain(|(id, share), _| {
            (*share && early == Some(id))
                || peers.iter().any(|p| {
                    p.peer_id == *id
                        && if *share {
                            p.screen_sharing
                        } else {
                            !p.video_muted || self.state.early_cameras.contains_key(id)
                        }
                })
        });
        let previous_permissions = if changed {
            self.local_permissions()
        } else {
            None
        };
        self.state.participants = peers;
        self.check_presenter(cx);
        if changed {
            // Level-only updates must not undo a newer explicit role or mute event.
            if let Some((role, blocked)) = self.local_permissions() {
                if previous_permissions.map(|p| p.0) != Some(role) && role != self.state.local_role
                {
                    self.set_local_role(cx, role);
                }
                if previous_permissions.map(|p| p.1) != Some(blocked) {
                    self.state.self_unmute_blocked = blocked;
                }
            }
            self.sync_local_hand(cx);
        }
        self.redraw(cx);
    }

    fn begin_early_share(&mut self, peer_id: &str) {
        let peer = self
            .state
            .participants
            .iter()
            .find(|p| p.peer_id == peer_id)
            .cloned()
            .unwrap_or_else(|| ParticipantSummary {
                peer_id: peer_id.to_owned(),
                user_id: None,
                display_name: "参会者".into(),
                avatar_url: None,
                role: Default::default(),
                audio_muted: true,
                unmute_blocked: false,
                video_muted: true,
                screen_sharing: true,
                hand_raised: false,
                speaking_level: 0.,
                personal_agent_count: 0,
                personal_agents: Vec::new(),
            });
        self.state.early_share = Some((peer, Cx::monotonic_now()));
        self.state.gallery = false;
        self.state.page = 0;
    }

    fn stream_key(&self, stream: &str) -> (String, bool) {
        let (peer, share) = stream
            .strip_suffix("-screen")
            .map_or((stream, false), |id| (id, true));
        let peer = if peer == "local" {
            self.state.local_peer.as_deref().unwrap_or(peer)
        } else {
            peer
        };
        (peer.to_owned(), share)
    }

    /// Attach a host-owned texture for local or remote camera / screen video.
    /// A stable handle can stay bound while the host refreshes its contents.
    pub fn set_external_video_frame(
        &mut self,
        cx: &mut Cx,
        stream_key: &str,
        frame: Option<(Texture, u32, u32)>,
    ) {
        let Some(texture) = frame.and_then(VideoTexture::external) else {
            self.clear_video_frame(cx, stream_key);
            return;
        };
        let key = self.stream_key(stream_key);
        let local = self.state.local_peer.as_deref().unwrap_or("local");
        if self.state.local_media_set && key.0 == local {
            let enabled = if key.1 {
                self.state.sharing
            } else {
                self.state.camera
            };
            if !enabled {
                return;
            }
        }
        if key.1 {
            if !self.state.participants.iter().any(|p| p.screen_sharing) {
                if let Some((_, last)) = self
                    .state
                    .early_share
                    .as_mut()
                    .filter(|(p, _)| p.peer_id == key.0)
                {
                    *last = Cx::monotonic_now();
                } else {
                    self.begin_early_share(&key.0);
                }
            }
        } else if self
            .state
            .participants
            .iter()
            .any(|p| p.peer_id == key.0 && p.video_muted)
        {
            return;
        }
        self.state.frames.insert(key, texture);
        self.redraw(cx);
    }

    pub fn clear_video_frame(&mut self, cx: &mut Cx, stream_key: &str) {
        let key = self.stream_key(stream_key);
        self.state.frames.remove(&key);
        if !key.1 {
            self.state.early_cameras.remove(&key.0);
        } else if self
            .state
            .early_share
            .as_ref()
            .is_some_and(|(p, _)| p.peer_id == key.0)
        {
            self.state.early_share = None;
            self.check_presenter(cx);
        }
        self.redraw(cx);
    }

    pub fn set_frame(&mut self, cx: &mut Cx, frame: &DecodedVideoFrame) -> Result<(), FrameError> {
        let key = (frame.peer_id.clone(), frame.is_screen_share);
        // The first decoded share may arrive ahead of the signaling update.
        // Only a newly observed track may change a user's chosen layout.
        if frame.is_screen_share && !self.state.participants.iter().any(|p| p.screen_sharing) {
            let first = self
                .state
                .early_share
                .as_ref()
                .is_none_or(|(p, _)| p.peer_id != frame.peer_id);
            if first {
                let mut texture = VideoTexture::default();
                texture.upload_nv12(cx, frame)?;
                self.begin_early_share(&frame.peer_id);
                self.state.frames.insert(key, texture);
                self.redraw(cx);
                return Ok(());
            }
            if let Some((_, last)) = &mut self.state.early_share {
                *last = Cx::monotonic_now();
            }
        }
        // An IDR can beat PeerMediaUpdated. Cache it for a visible slot
        // even while muted. The tile still waits for the unmute signal.
        if let Some((peer, share)) = self
            .visible_slots()
            .into_iter()
            .find(|(peer, share)| peer.peer_id == frame.peer_id && *share == frame.is_screen_share)
        {
            let early = !share && peer.video_muted;
            self.state
                .frames
                .entry(key)
                .or_default()
                .upload_nv12(cx, frame)?;
            if early {
                self.state
                    .early_cameras
                    .insert(frame.peer_id.clone(), Cx::monotonic_now());
            }
            self.redraw(cx);
        }
        Ok(())
    }

    /// The host can use this list for SFU video subscriptions. The boolean
    /// distinguishes a shared screen from that peer's camera.
    pub fn visible_tracks(&self) -> Vec<(String, bool)> {
        self.visible_slots()
            .into_iter()
            .filter(|(p, share)| {
                *share || !p.video_muted || self.state.early_cameras.contains_key(&p.peer_id)
            })
            .map(|(p, share)| (p.peer_id.clone(), share))
            .collect()
    }
    fn presenter(&self) -> Option<&ParticipantSummary> {
        self.state
            .participants
            .iter()
            .find(|p| p.screen_sharing)
            .or_else(|| self.state.early_share.as_ref().map(|(peer, _)| peer))
    }
    fn page_size(&self) -> usize {
        if self.state.gallery {
            9
        } else if self.state.compact {
            3
        } else {
            5
        }
    }
    fn pages(&self) -> usize {
        let count = self.state.participants.len();
        if self.state.gallery {
            (count + usize::from(self.presenter().is_some()))
                .div_ceil(9)
                .max(1)
        } else {
            let has_share = self.presenter().is_some();
            count
                .saturating_sub(usize::from(!has_share))
                .div_ceil(self.page_size())
                .max(1)
        }
    }
    fn visible_slots(&self) -> Vec<(&ParticipantSummary, bool)> {
        let peers = &self.state.participants;
        let page = self.state.page.min(self.pages() - 1);
        if self.state.gallery {
            return self
                .presenter()
                .into_iter()
                .map(|p| (p, true))
                .chain(peers.iter().map(|p| (p, false)))
                .skip(page * 9)
                .take(9)
                .collect();
        }
        let share = self.presenter();
        let primary = share.or_else(|| {
            peers
                .iter()
                .enumerate()
                .max_by_key(|(i, p)| {
                    let level = if p.audio_muted {
                        0
                    } else {
                        (p.speaking_level * 100.) as i32
                    };
                    (level, std::cmp::Reverse(*i))
                })
                .map(|(_, p)| p)
        });
        let Some(primary) = primary else {
            return vec![];
        };
        let mut slots = vec![(primary, share.is_some())];
        slots.extend(
            peers
                .iter()
                .filter(|p| share.is_some() || p.peer_id != primary.peer_id)
                .skip(page * self.page_size())
                .take(self.page_size())
                .map(|p| (p, false)),
        );
        slots
    }
    pub fn push_chat(&mut self, cx: &mut Cx, sender: &str, text: &str) {
        // The current RTC event supplies a name only. Avoid attributing an
        // ambiguous name to the local user when two peers share a nickname.
        let mut senders = self
            .state
            .participants
            .iter()
            .filter(|p| p.display_name == sender);
        let local = senders
            .next()
            .is_some_and(|p| self.state.local_peer.as_ref() == Some(&p.peer_id))
            && senders.next().is_none();
        self.widget(cx, ids!(chat_empty)).set_visible(cx, false);
        if self.state.drawer != Drawer::Chat {
            self.widget(cx, ids!(unread_dot)).set_visible(cx, true);
        }
        let chat = &mut self.state.messages;
        if chat.len() == 200 {
            chat.pop_front();
        }
        let mut bubble = cx.with_vm(|vm| {
            let value = script_eval!(vm,{use mod.widgets.* StageBubble{}});
            WidgetRef::script_from_value(vm, value)
        });
        if local {
            script_apply_eval!(cx, bubble, {draw_bg +: {color: #x163B44}});
        }
        bubble.widget(cx, ids!(author)).set_text(cx, sender);
        bubble.widget(cx, ids!(body)).set_text(cx, text);
        chat.push_back(bubble);
        let rows = chat.iter().cloned().collect();
        replace_rows(cx, self.view(cx, ids!(messages)), rows);
        self.view(cx, ids!(messages_scroll))
            .set_scroll_pos(cx, dvec2(0., 1e7));
        self.redraw(cx);
    }
    fn show_drawer(&mut self, cx: &mut Cx, drawer: Drawer) {
        if self.state.drawer == Drawer::Sources {
            self.state.selected_source = None;
            self.state.source_rows.clear();
            self.state.source_click = None;
            self.state.source_textures.clear();
            sources::discard_previews(&mut self.state.sources);
            replace_rows(cx, self.view(cx, ids!(displays)), vec![]);
            replace_rows(cx, self.view(cx, ids!(windows)), vec![]);
        }
        let drawer = if self.state.drawer == drawer {
            Drawer::Closed
        } else {
            drawer
        };
        self.state.drawer = drawer;
        if drawer != Drawer::Members {
            self.clear_claim(cx);
        }
        if drawer == Drawer::Chat {
            self.widget(cx, ids!(unread_dot)).set_visible(cx, false);
        }
        self.widget(cx, ids!(sources_backdrop))
            .set_visible(cx, drawer == Drawer::Sources);
        self.widget(cx, ids!(drawer))
            .set_visible(cx, !matches!(drawer, Drawer::Closed | Drawer::Sources));
        self.widget(cx, ids!(members_panel))
            .set_visible(cx, drawer == Drawer::Members);
        self.widget(cx, ids!(advisor_panel))
            .set_visible(cx, drawer == Drawer::Advisor);
        self.widget(cx, ids!(chat_panel))
            .set_visible(cx, drawer == Drawer::Chat);
        self.widget(cx, ids!(sources_panel))
            .set_visible(cx, drawer == Drawer::Sources);
        self.widget(cx, ids!(leave_panel))
            .set_visible(cx, drawer == Drawer::Leave);
        self.widget(cx, ids!(panel_title)).set_text(
            cx,
            match drawer {
                Drawer::Members => "参会成员 (0)",
                Drawer::Advisor => "AI 会议参谋",
                Drawer::Chat => "会中聊天",
                Drawer::Sources => "选择要共享的内容",
                _ => "结束或离开会议",
            },
        );
        self.refresh_members(cx);
        self.redraw(cx);
    }
}

impl MeetingStageView {
    fn change_page(&mut self, cx: &mut Cx, forward: bool) {
        self.state.page = if forward {
            (self.state.page + 1).min(self.pages() - 1)
        } else {
            self.state.page.saturating_sub(1)
        };
        self.redraw(cx);
    }

    fn actions(&mut self, cx: &mut Cx, a: &Actions) {
        let clicked = |id| self.button(cx, &[id]).clicked(a);
        if clicked(id!(landscape_btn)) {
            self.request_fullscreen(cx, !self.state.landscape_fullscreen);
        } else if clicked(id!(zoom_reset_btn)) {
            self.reset_zoom(cx);
        } else if clicked(id!(net_pill)) || clicked(id!(net_close)) {
            let open = clicked(id!(net_pill)) && !self.widget(cx, ids!(net_popover)).visible();
            self.show_network(cx, open);
        } else if clicked(id!(mini)) {
            cx.action(MeetUiAction::MinimizeToPiP);
        } else if clicked(id!(mode)) {
            self.state.gallery = !self.state.gallery;
            self.state.page = 0;
            self.redraw(cx);
        } else if clicked(id!(previous)) {
            self.change_page(cx, false);
        } else if clicked(id!(next)) {
            self.change_page(cx, true);
        } else if clicked(id!(copy)) {
            if let Some(m) = &self.state.meeting {
                copy_invite(cx, m);
                self.show_toast(cx, "会议邀请已复制到剪贴板。", false);
            }
        } else if clicked(id!(invite)) {
            if let Some(m) = &self.state.meeting {
                cx.action(MeetUiAction::ShareInviteToMatrixRoom { meeting: m.clone() });
            }
        } else if clicked(id!(flip)) {
            cx.action(MeetUiAction::FlipCamera);
        } else if clicked(id!(route)) {
            let route = match self.state.route {
                AudioOutputRoute::Speaker => AudioOutputRoute::Earpiece,
                AudioOutputRoute::Earpiece => AudioOutputRoute::Bluetooth,
                _ => AudioOutputRoute::Speaker,
            };
            self.set_audio_route(cx, route);
            cx.action(MeetUiAction::SetAudioRoute(route));
        } else if clicked(id!(finish_whisper_btn))
            || (clicked(id!(whisper_btn)) && !self.state.advisor.personal.is_empty())
        {
            let start = !clicked(id!(finish_whisper_btn))
                && !self.state.whispering
                && !self.state.whisper_key;
            if start && !self.require_whisper_recipient(cx) {
                return;
            }
            self.state.whisper_key = false;
            cx.action(MeetUiAction::SetPrivateWhisper(start));
        } else if clicked(id!(mute))
            || (self.state.landscape_fullscreen && clicked(id!(immersive_mic_btn)))
        {
            if !self.state.microphone && self.state.self_unmute_blocked {
                self.show_toast(cx, "主持人已禁止您自行开麦", true);
                cx.action(MeetUiAction::SetMicrophone(true));
                return;
            }
            self.set_media(
                cx,
                !self.state.microphone,
                self.state.camera,
                self.state.sharing,
            );
            cx.action(MeetUiAction::SetMicrophone(self.state.microphone));
        } else if clicked(id!(camera)) {
            self.set_media(
                cx,
                self.state.microphone,
                !self.state.camera,
                self.state.sharing,
            );
            cx.action(MeetUiAction::SetCamera(self.state.camera));
        } else if self.state.sharing && clicked(id!(share_audio_btn)) {
            self.choose_share_audio(cx, !self.state.share_audio);
        } else if self.state.sharing && clicked(id!(share_quality_btn)) {
            self.cycle_quality(cx);
        } else if self.state.sharing && (clicked(id!(share)) || clicked(id!(stop_share_banner_btn)))
        {
            self.request_share(cx, false, None);
        } else if clicked(id!(share)) {
            match self.state.sources.as_slice() {
                [] => self.request_share(cx, true, None),
                [source] => self.request_share(cx, true, Some(source.id.clone())),
                _ => {
                    self.show_drawer(cx, Drawer::Sources);
                    if self.state.drawer == Drawer::Sources {
                        self.state.selected_source = None;
                        self.refresh_sources(cx);
                    }
                }
            }
        } else if clicked(id!(record_btn)) {
            cx.action(MeetUiAction::ToggleRecording);
        } else if clicked(id!(hand)) {
            self.set_hand_raised(cx, !self.state.hand_raised);
            cx.action(MeetUiAction::SetHandRaised(self.state.hand_raised));
        } else if clicked(id!(members)) {
            self.show_drawer(cx, Drawer::Members);
        } else if clicked(id!(advisor_btn)) {
            self.show_drawer(cx, Drawer::Advisor);
        } else if clicked(id!(chat)) {
            self.show_drawer(cx, Drawer::Chat);
        } else if clicked(id!(close_panel)) {
            self.show_drawer(cx, Drawer::Closed);
        } else if clicked(id!(leave)) {
            self.request_fullscreen(cx, false);
            if self.is_host() && self.state.participants.len() > 1 {
                self.show_drawer(cx, Drawer::Leave);
            } else {
                cx.action(MeetUiAction::LeaveOrEndMeeting {
                    end_for_all: self.is_host(),
                });
            }
        } else if self.state.drawer == Drawer::Leave && self.is_host() {
            if clicked(id!(leave_only)) || clicked(id!(end_all)) {
                let end_for_all = clicked(id!(end_all));
                self.request_fullscreen(cx, false);
                cx.action(MeetUiAction::LeaveOrEndMeeting { end_for_all });
                self.show_drawer(cx, Drawer::Closed);
            }
        } else if self.state.drawer == Drawer::Chat && clicked(id!(send)) {
            let draft = self.widget(cx, ids!(draft));
            let text = draft.text();
            if !text.trim().is_empty() {
                cx.action(MeetUiAction::SendChat(text.trim().to_owned()));
                draft.set_text(cx, "");
            }
        } else if self.state.drawer == Drawer::Members {
            self.member_actions(cx, a);
        } else if self.state.drawer == Drawer::Advisor {
            self.advisor_actions(cx, a);
        }
    }

    fn layout_stage(&mut self, cx: &mut Cx2d, walk: Walk) {
        let size = cx.peek_walk_turtle(walk).size;
        let safe = cx.display_context.safe_area_insets;
        let (integrated, left, right) = self.integrated_titlebar;
        let immersive = self.state.landscape_fullscreen;
        let w = size.x - safe.left - safe.right;
        let h = size.y - safe.top - safe.bottom;
        let show_mini = w >= 600. && h >= 500.;
        let small = !integrated && !show_mini;
        let pad = if small { 6. } else { 12. };
        let spacing = if immersive {
            0.
        } else if small {
            6.
        } else {
            10.
        };
        let outer = Inset {
            left: pad + safe.left,
            right: pad + safe.right,
            top: pad + safe.top,
            bottom: pad + safe.bottom,
        };
        self.view.layout.padding = if integrated || immersive {
            Inset::default()
        } else {
            outer
        };
        if let Some(mut content) = self.view(cx, ids!(stage_content)).borrow_mut() {
            content.layout.spacing = spacing;
        }
        for id in [id!(header), id!(footer), id!(dock)] {
            self.widget(cx, &[id]).set_visible(cx, !immersive);
        }
        self.widget(cx, ids!(share_banner))
            .set_visible(cx, !immersive && self.state.sharing);
        self.widget(cx, ids!(whisper_banner))
            .set_visible(cx, !immersive && self.state.whispering);
        let mobile = is_mobile_width(w.min(h));
        self.widget(cx, ids!(landscape_btn)).set_text(
            cx,
            match (immersive, mobile) {
                (true, true) => "退出横屏",
                (true, false) => "退出全屏",
                (false, true) => "横屏全屏",
                (false, false) => "全屏观看",
            },
        );
        self.widget(cx, ids!(immersive_mic_btn)).set_text(
            cx,
            if self.state.microphone {
                "静音"
            } else {
                "开麦"
            },
        );
        if let Some(mut board) = self.widget(cx, ids!(board)).borrow_mut::<MeetBoard>() {
            board.immersive = immersive;
            board.rotate_90 = immersive && size.y > size.x;
        }
        if let Some(mut body) = self.view(cx, ids!(stage_body)).borrow_mut() {
            body.layout.spacing = spacing;
            body.layout.padding = if integrated && !immersive {
                Inset { top: 0., ..outer }
            } else {
                Inset::default()
            };
        }
        let (left, right) = if integrated { (left, right) } else { (0., 0.) };
        // Header breakpoints and title reserves include the two standalone 12pt margins.
        let header_w = if integrated {
            size.x - left - right + 24.
        } else {
            w
        };
        self.toast.layout(cx, &self.view, w - 24.);
        self.widget(cx, ids!(sharing_label))
            .set_visible(cx, w >= 480.);
        self.widget(cx, ids!(sharing_dot))
            .set_visible(cx, w >= 360.);
        if self.is_source_picker_open() {
            self.layout_sources(cx, w, h);
        }
        if let Some(mut card) = self.view(cx, ids!(request_card)).borrow_mut() {
            card.walk.width = Size::Fixed((w - 24.).clamp(0., 380.));
        }
        let compact = w < WIDE;
        if self.state.compact != compact {
            self.state.compact = compact;
            self.update_share_audio_label(cx);
        }
        let landscape = h < 500. && header_w >= 560.;
        let route = is_mobile_width(w) || landscape;
        self.widget(cx, ids!(route)).set_visible(cx, route);
        self.widget(cx, ids!(mini)).set_visible(cx, show_mini);
        self.widget(cx, ids!(flip)).set_visible(cx, self.state.flip);
        let narrow = header_w < 680. && !landscape;
        let tight = header_w < 510. || landscape;
        self.display_code(cx, header_w < 440. || landscape);
        if let Some(text) = &self.recording {
            self.widget(cx, ids!(rec_text))
                .set_text(cx, if header_w < 980. { "录制中" } else { text });
            if let Some(mut label) = self.label(cx, ids!(rec_text)).borrow_mut() {
                label.walk.max_width = Some(FitBound::Abs(130.));
            }
        }
        for key in [id!(code_pill), id!(time_pill), id!(rec_pill)] {
            if let Some(mut pill) = self.view(cx, &[key]).borrow_mut() {
                let pad = if tight { 3. } else { 10. };
                pill.layout.padding = Inset {
                    left: pad,
                    right: pad,
                    ..Default::default()
                };
                pill.layout.spacing = if tight { 3. } else { 6. };
            }
        }
        self.widget(cx, ids!(copy))
            .set_text(cx, if tight { "复制" } else { "复制邀请" });
        let expand_metadata = integrated && header_w < 350.;
        if let Some(mut meta) = self.view(cx, ids!(metadata)).borrow_mut() {
            meta.layout.spacing = if tight { 3. } else { 10. };
            // The second row is below the native buttons. On very narrow
            // windows it needs the full width for the code, RTT and copy.
            meta.walk.margin = if expand_metadata {
                Inset {
                    left: -left,
                    right: -right,
                    ..Default::default()
                }
            } else {
                Inset::default()
            };
        }
        if let Some(mut tools) = self.view(cx, ids!(tools)).borrow_mut() {
            tools.layout.spacing = if tight { 3. } else { 8. };
            // Align the controls with the title above the full-width metadata.
            tools.walk.margin.bottom = if narrow { 32. } else { 0. };
        }
        let reserve = 580.
            + if self.recording.is_some() { 165. } else { 0. }
            + if self.state.flip { 90. } else { 0. }
            + if MOBILE { 76. } else { 0. };
        let stack_info = !landscape && (narrow || compact || header_w < reserve + 90.);
        let header_height = if landscape {
            40.
        } else if narrow {
            72.
        } else if stack_info {
            82.
        } else {
            44.
        };
        self.layout_telemetry(cx, w, h, header_height);
        if let Some(mut toast) = self.view(cx, ids!(toast)).borrow_mut() {
            toast.layout.padding.top = if integrated { header_height + 6. } else { 12. };
        }
        if let Some(mut header) = self.view(cx, ids!(header)).borrow_mut() {
            header.layout.flow = if narrow { Flow::Overlay } else { Flow::right() };
            header.layout.align = Align {
                x: if narrow { 1. } else { 0. },
                y: 0.5,
            };
            header.layout.spacing = if narrow { 0. } else { 8. };
            let side = if narrow || landscape { 6. } else { 14. };
            header.layout.padding = Inset {
                left: side + left,
                right: side + right,
                ..Default::default()
            };
            header.walk.height = Size::Fixed(header_height);
        }
        if let Some(mut info) = self.view(cx, ids!(info)).borrow_mut() {
            info.layout.clip_x = !expand_metadata;
            info.layout.flow = if stack_info {
                Flow::Down
            } else {
                Flow::right()
            };
            info.layout.spacing = if stack_info { 4. } else { 10. };
            info.layout.align = Align {
                x: if narrow { 0.5 } else { 0. },
                y: 0.5,
            };
        }
        if let Some(mut title) = self.view(cx, ids!(title_group)).borrow_mut() {
            title.walk.width = if narrow || landscape {
                Size::fill()
            } else {
                Size::fit()
            };
            title.walk.height = if narrow {
                Size::Fixed(30.)
            } else {
                Size::fit()
            };
            title.layout.spacing = if tight { 4. } else { 8. };
            title.walk.margin.right = if narrow {
                44. + if route { 64. } else { 0. }
                    + if self.state.flip { 82. } else { 0. }
                    + if show_mini { 40. } else { 0. }
            } else {
                0.
            };
        }
        if let Some(mut label) = self.label(cx, ids!(subject)).borrow_mut() {
            label.walk.width = if narrow || landscape {
                Size::fill()
            } else {
                Size::fit()
            };
            let reserve = if stack_info {
                if self.recording.is_some() {
                    500.
                } else {
                    370.
                }
            } else {
                reserve
            };
            label.walk.max_width = if narrow || landscape {
                None
            } else {
                Some(FitBound::Abs((header_w - reserve).max(62.)))
            };
        }
        let two_rows = w < 560.;
        let slim = two_rows || landscape;
        if let Some(mut v) = self.view(cx, ids!(whisper_banner)).borrow_mut() {
            v.layout.flow = if w < 840. { Flow::Down } else { Flow::right() };
            v.layout.align = Align { x: 0., y: 0.5 };
        }
        if let Some(mut v) = self.view(cx, ids!(whisper_controls)).borrow_mut() {
            v.walk.width = if w < 840. {
                Size::fill()
            } else {
                Size::Fixed(230.)
            };
        }
        if let Some(mut v) = self.view(cx, ids!(dock)).borrow_mut() {
            v.layout.flow = if two_rows { Flow::Down } else { Flow::right() };
            v.walk.height = Size::Fixed(if two_rows {
                98.
            } else if landscape {
                54.
            } else {
                64.
            });
            v.layout.spacing = if two_rows {
                4.
            } else if compact {
                2.
            } else {
                6.
            };
            let side = if compact { 4. } else { 14. };
            let vertical = if two_rows { 5. } else { 6. };
            v.layout.padding = Inset {
                left: side,
                right: side,
                top: vertical,
                bottom: vertical,
            };
        }
        self.widget(cx, ids!(divider)).set_visible(cx, !two_rows);
        // Reserve room for all ten tools (including whisper), leave and dividers.
        let tight_row = !two_rows && w - 2. * pad < 648.;
        let width = if !two_rows && w < 610. {
            43
        } else if w < 365. || tight_row {
            48
        } else if compact {
            52
        } else if w < 900. {
            58
        } else {
            68
        };
        let leave_width = if w < 365. || tight_row { 62 } else { 84 };
        let dock_layout = (width, leave_width, slim, landscape);
        if self.state.dock_layout != Some(dock_layout) {
            self.state.dock_layout = Some(dock_layout);
            let height = if slim { 42. } else { 50. };
            let width = f64::from(width);
            let leave_width = f64::from(leave_width);
            let mut leave = self.widget(cx, ids!(leave));
            script_apply_eval!(cx,leave,{width: #(leave_width)});
            let font = if compact { 9. } else { 10. };
            for row in [id!(media), id!(session)] {
                if let Some(mut v) = self.view(cx, &[row]).borrow_mut() {
                    v.walk.height = Size::Fixed(height);
                    v.layout.spacing = if (w < 365. && row == id!(media)) || (!two_rows && w < 610.)
                    {
                        0.
                    } else if w < 900. {
                        3.
                    } else {
                        6.
                    };
                }
            }
            for id in [id!(route), id!(flip)] {
                let mut b = self.widget(cx, &[id]);
                let side = if compact || landscape { 6. } else { 12. };
                script_apply_eval!(cx,b,{padding: mod.turtle.Inset{left: #(side) right: #(side)}});
            }
            for id in [
                id!(mute),
                id!(whisper_btn),
                id!(camera),
                id!(share),
                id!(record_btn),
                id!(advisor_btn),
                id!(invite),
                id!(members),
                id!(chat),
                id!(hand),
            ] {
                let mut b = self.widget(cx, &[id]);
                script_apply_eval!(cx,b,{width: #(width) height: #(height) draw_text +: {text_style +: {font_size: #(font)}}});
            }
        }
        self.widget(cx, ids!(sharing_label)).set_text(
            cx,
            if narrow {
                "您正在共享屏幕"
            } else {
                "您正在共享屏幕（参会成员均可实时查看）"
            },
        );
        if let Some(mut v) = self.view(cx, ids!(center)).borrow_mut() {
            v.layout.flow = if compact { Flow::Down } else { Flow::right() };
        }
        let drawer = !matches!(self.state.drawer, Drawer::Closed | Drawer::Sources);
        let replace = drawer
            && (narrow
                || compact
                    && (h < 650.
                        || matches!(self.state.drawer, Drawer::Members | Drawer::Advisor)));
        self.widget(cx, ids!(canvas)).set_visible(cx, !replace);
        let empty = self.state.participants.is_empty() && self.state.early_share.is_none();
        let loading = self.state.connecting_since.is_some();
        self.widget(cx, ids!(empty_stage))
            .set_visible(cx, empty && !loading);
        self.widget(cx, ids!(board))
            .set_visible(cx, !empty && !loading);
        if let Some(mut panel) = self.view(cx, ids!(drawer)).borrow_mut() {
            panel.walk.width = if compact {
                Size::fill()
            } else {
                Size::Fixed(308.)
            };
            panel.walk.height = if compact && !replace {
                Size::Fixed(if self.state.drawer == Drawer::Leave {
                    202.
                } else {
                    (h * 0.4).min(330.)
                })
            } else {
                Size::fill()
            };
        }
        let pages = self.pages();
        self.state.page = self.state.page.min(pages - 1);
        if self.state.mode_icon_gallery != Some(self.state.gallery) {
            let mut mode = self.widget(cx, ids!(mode));
            if self.state.gallery {
                script_apply_eval!(cx,mode,{draw_icon +: {svg: mod.widgets.MeetGlyph.speaker_view}});
            } else {
                script_apply_eval!(cx,mode,{draw_icon +: {svg: mod.widgets.MeetGlyph.layout_grid}});
            }
            self.state.mode_icon_gallery = Some(self.state.gallery);
        }
        self.widget(cx, ids!(pager)).set_visible(
            cx,
            !immersive
                && !loading
                && pages > 1
                && (self.state.gallery || self.presenter().is_none() || h >= 680.),
        );
        self.widget(cx, ids!(page))
            .set_text(cx, &format!("{} / {pages}", self.state.page + 1));
        self.button(cx, ids!(next))
            .set_enabled(cx, self.state.page + 1 < pages);
        self.button(cx, ids!(previous))
            .set_enabled(cx, self.state.page > 0);
    }
    fn update_board(&mut self, cx: &mut Cx) {
        let board = self.widget(cx, ids!(board));
        let Some(mut board) = board.borrow_mut::<MeetBoard>() else {
            return;
        };
        let tracks = self.visible_tracks();
        // The host may bind an external texture once for the track lifetime.
        // Keep it across page switches. Participant updates release muted/left tracks.
        self.state
            .frames
            .retain(|key, frame| frame.is_external() || tracks.contains(key));
        self.state
            .early_cameras
            .retain(|id, _| tracks.iter().any(|(peer, share)| !share && peer == id));
        let slots: Vec<_> = self
            .visible_slots()
            .into_iter()
            .map(|(p, s)| (p.clone(), s))
            .collect();
        let main = slots
            .first()
            .map(|(peer, share)| (peer.peer_id.clone(), *share));
        if main != self.state.spotlight || board.gallery != self.state.gallery {
            board.reset_zoom(cx);
        }
        self.state.spotlight = main;
        board.gallery = self.state.gallery;
        board.count = slots.len();
        board.main_is_share = slots.first().is_some_and(|(_, share)| *share);
        board.main_aspect = 0.;
        let mut animate = false;
        for (i, (mut peer, share)) in slots.into_iter().enumerate() {
            if self.state.local_peer.as_ref() == Some(&peer.peer_id) {
                peer.role = self.state.local_role;
            }
            let key = (peer.peer_id.clone(), share);
            let level = self.state.levels.entry(peer.peer_id.clone()).or_default();
            let target = if peer.audio_muted {
                0.
            } else {
                peer.speaking_level.clamp(0., 1.)
            };
            *level += (target - *level) * 0.35;
            if (target - *level).abs() > 0.01 {
                animate = true;
            } else {
                *level = target;
            }
            peer.speaking_level = *level;
            let view = board.view.children[i].1.as_view();
            let aspect = tile(
                cx,
                &view,
                Some(&peer),
                self.state.frames.get(&key),
                share,
                i == 0 && board.rotate_90,
                i == 0 && board.immersive,
            );
            if i == 0 {
                board.main_aspect = aspect;
                if share {
                    board.share_name.clone_from(&peer.display_name);
                }
            }
        }
        if animate && !cx.next_frame_is_pending(self.state.animation) {
            self.state.animation = cx.new_next_frame();
        }
    }
}

impl Widget for MeetingStageView {
    fn handle_event(&mut self, cx: &mut Cx, event: &Event, scope: &mut Scope) {
        self.toast.event(cx, &mut self.view, event);
        if self.state.timer.is_event(event).is_some() {
            self.state.timer = Timer::default();
            self.redraw(cx);
        }
        if self.release_whisper(cx, event) {
            return;
        }
        if self.request.handle(cx, &mut self.view, event, scope) {
            return;
        }
        if self.is_source_picker_open() {
            self.widget(cx, ids!(sources_backdrop))
                .handle_event(cx, event, scope);
            if let Event::Actions(actions) = event {
                self.source_actions(cx, actions);
            } else if matches!(event,Event::KeyDown(key) if key.key_code==KeyCode::Escape) {
                self.show_drawer(cx, Drawer::Closed);
            }
            return;
        }
        if self.state.landscape_fullscreen
            && matches!(event, Event::KeyDown(key) if key.key_code == KeyCode::Escape)
        {
            self.request_fullscreen(cx, false);
            return;
        }
        if self.start_whisper(cx, event) {
            return;
        }
        if self.state.gallery && self.widget(cx, ids!(canvas)).visible() {
            let board = self.widget(cx, ids!(board)).area();
            if let Hit::FingerUp(e) = event.hits(cx, board) {
                let delta = e.abs - e.abs_start;
                if !e.cancelled && delta.x.abs() > 48. && delta.x.abs() > delta.y.abs() * 1.5 {
                    self.change_page(cx, delta.x < 0.);
                } else if !e.cancelled
                    && delta.length() <= 12.
                    && self.state.page == 0
                    && self.presenter().is_some()
                {
                    // The share leads the first page, ahead of the presenter's camera.
                    let tile = self.widget(cx, ids!(board.main_tile)).area().rect(cx);
                    if tile.contains(e.abs_start) && tile.contains(e.abs) {
                        self.state.gallery = false;
                        self.state.page = 0;
                        self.redraw(cx);
                    }
                }
            }
        }
        self.view.handle_event(cx, event, scope);
        if self.state.animation.is_event(event).is_some()
            || matches!(event, Event::WindowGeomChange(_))
        {
            self.redraw(cx);
        }
        if let Event::Actions(a) = event {
            self.actions(cx, a);
        }
    }
    fn draw_walk(&mut self, cx: &mut Cx2d, scope: &mut Scope, walk: Walk) -> DrawStep {
        if self
            .state
            .early_share
            .as_ref()
            .is_some_and(|(_, last)| Cx::monotonic_now() - *last >= 3.)
        {
            if let Some((peer, _)) = self.state.early_share.take() {
                self.state.frames.remove(&(peer.peer_id, true));
            }
        }
        self.expire_early_cameras(Cx::monotonic_now());
        if (self.state.early_share.is_some() || !self.state.early_cameras.is_empty())
            && self.state.timer.0 == 0
        {
            self.state.timer = cx.start_timeout(1.);
        }
        if let Some(start) = self.state.start {
            let seconds = self
                .state
                .elapsed
                .saturating_add((Cx::monotonic_now() - start) as u64);
            self.widget(cx, ids!(clock))
                .set_text(cx, &format!("{:02}:{:02}", seconds / 60, seconds % 60));
            if self.state.timer.0 == 0 {
                self.state.timer = cx.start_timeout(1.);
            }
        }
        self.check_presenter(cx);
        self.layout_stage(cx, walk);
        self.animate_advisor(cx);
        self.update_board(cx);
        self.view.draw_walk(cx, scope, walk)
    }
}
