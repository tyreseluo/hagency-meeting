use super::*;
use ScreenShareQualityMode as Mode;
use ScreenShareQualityTier as Tier;

fn choices() -> [(LiveId, Mode); 4] {
    [
        (id!(quality_auto), Mode::Auto),
        (id!(quality_2k), Mode::Ultra2K),
        (id!(quality_1080p), Mode::Fhd1080p60),
        (id!(quality_720p), Mode::Hd720p30),
    ]
}

// Closed pickers keep only the metadata needed to decide whether to open.
pub(super) fn discard_previews(sources: &mut [ScreenShareSource]) {
    for source in sources {
        source.thumbnail_rgba = None;
        source.thumbnail_width = 0;
        source.thumbnail_height = 0;
    }
}

pub(super) fn thumbnail(
    cx: &mut Cx,
    row: &WidgetRef,
    source: &ScreenShareSource,
    previous: Option<VideoTexture>,
) -> Option<VideoTexture> {
    let texture = source.thumbnail_rgba.as_deref().and_then(|rgba| {
        let (w, h) = (
            usize::from(source.thumbnail_width),
            usize::from(source.thumbnail_height),
        );
        let mut texture = previous.unwrap_or_default();
        texture.upload_rgba(cx, w, h, rgba).ok()?;
        let view = row.view(cx, ids!(thumb));
        let mut thumb = view.borrow_mut()?;
        thumb.draw_bg.set_texture(0, texture.texture()?);
        thumb
            .draw_bg
            .set_dyn_instance(cx, id!(aspect), &[w as f32 / h as f32]);
        Some(texture)
    });
    row.widget(cx, ids!(display_icon))
        .set_visible(cx, texture.is_none() && source.is_display);
    row.widget(cx, ids!(window_icon))
        .set_visible(cx, texture.is_none() && !source.is_display);
    texture
}

impl MeetingStageView {
    /// The requested setting and the capture backend's actual audio track can
    /// differ, for example when the browser picker omits system audio.
    pub fn set_screen_share_audio(&mut self, cx: &mut Cx, enabled: bool, active: bool) {
        self.state.share_audio = enabled;
        self.state.share_audio_active = active;
        self.check_box(cx, ids!(share_audio_toggle))
            .set_active(cx, enabled, Animate::No);
        self.update_share_audio_label(cx);
    }

    pub(super) fn update_share_audio_label(&self, cx: &mut Cx) {
        let label = match (
            self.state.share_audio_active,
            self.state.share_audio,
            self.state.compact,
        ) {
            (true, _, false) => "电脑声音: 开",
            (true, _, true) => "声音开",
            (_, false, false) => "电脑声音: 关",
            (_, false, true) => "声音关",
            (_, true, false) => "电脑声音: 未采集",
            (_, true, true) => "无音轨",
        };
        self.widget(cx, ids!(share_audio_btn)).set_text(cx, label);
    }

    pub(super) fn choose_share_audio(&mut self, cx: &mut Cx, enabled: bool) {
        self.set_screen_share_audio(cx, enabled, false);
        cx.action(MeetUiAction::SetScreenShareAudio(enabled));
    }

    pub(super) fn highlight_quality(&mut self, cx: &mut Cx) {
        let mode = self.state.share_quality_mode;
        let label = match mode {
            Mode::Auto => match self.state.share_quality_tier {
                Tier::Ultra2K => "自动 · 超清 2K",
                Tier::Fhd1080p60 => "自动 · 1080p60",
                Tier::Hd720p30 => "自动 · 弱网 720p",
            },
            Mode::Ultra2K => "超清 2K 60fps",
            Mode::Fhd1080p60 => "高清 1080p60",
            Mode::Hd720p30 => "流畅 720p30",
        };
        self.widget(cx, ids!(share_quality_btn)).set_text(cx, label);
        for (id, choice) in choices() {
            if let Some(mut btn) = self.button(cx, &[id]).borrow_mut() {
                btn.draw_bg.set_dyn_instance(
                    cx,
                    id!(selected),
                    &[if mode == choice { 1. } else { 0. }],
                );
            }
        }
        self.redraw(cx);
    }

    fn choose_quality(&mut self, cx: &mut Cx, mode: Mode) {
        self.set_screen_share_quality(cx, mode, self.state.share_quality_tier);
        cx.action(MeetUiAction::SetScreenShareQuality(mode));
    }

    pub(super) fn cycle_quality(&mut self, cx: &mut Cx) {
        let next = match self.state.share_quality_mode {
            Mode::Auto => Mode::Ultra2K,
            Mode::Ultra2K => Mode::Fhd1080p60,
            Mode::Fhd1080p60 => Mode::Hd720p30,
            Mode::Hd720p30 => Mode::Auto,
        };
        self.choose_quality(cx, next);
    }

    pub(super) fn source_actions(&mut self, cx: &mut Cx, a: &Actions) {
        let clicked = |id| self.button(cx, &[id]).clicked(a);
        if let Some(enabled) = self.check_box(cx, ids!(share_audio_toggle)).changed(a) {
            self.choose_share_audio(cx, enabled);
        } else if clicked(id!(close_sources)) {
            self.show_drawer(cx, Drawer::Closed);
        } else if clicked(id!(refresh_sources)) {
            self.state.source_click = None;
            cx.action(MeetUiAction::RefreshScreenShareSources);
        } else if let Some((_, mode)) = choices().into_iter().find(|(id, _)| clicked(*id)) {
            self.choose_quality(cx, mode);
        } else if clicked(id!(start_share)) {
            if let Some(id) = self.state.selected_source.clone() {
                self.request_share(cx, true, Some(id));
            }
        } else if let Some((id, _)) = self
            .state
            .source_rows
            .iter()
            .find(|(_, row)| row.button(cx, ids!(pick_source)).clicked(a))
        {
            if self.state.selected_source.as_ref() == Some(id)
                && self
                    .state
                    .source_click
                    .is_some_and(|at| Cx::monotonic_now() - at < 0.4)
            {
                self.request_share(cx, true, Some(id.clone()));
            } else {
                self.state.source_click = Some(Cx::monotonic_now());
                self.state.selected_source = Some(id.clone());
                self.highlight_source(cx);
            }
        }
    }

    pub(super) fn layout_sources(&self, cx: &mut Cx, w: f64, h: f64) {
        let (columns, max_width) = if w >= 760. {
            (3., 788.)
        } else if w >= 520. {
            (2., 528.)
        } else {
            (1., 380.)
        };
        let width = (w - 24.).clamp(0., max_width);
        if let Some(mut panel) = self.view(cx, ids!(sources_panel)).borrow_mut() {
            panel.walk = Walk::fixed(width, (h - 24.).clamp(0., 670.));
        }
        self.widget(cx, ids!(source_hint))
            .set_visible(cx, width >= 480.);
        self.widget(cx, ids!(source_heading)).set_text(
            cx,
            if w < 440. {
                "共享内容"
            } else {
                "选择要共享的内容"
            },
        );
        if let Some(mut group) = self.view(cx, ids!(quality_options)).borrow_mut() {
            group.layout.flow = if columns == 1. {
                Flow::Down
            } else {
                Flow::right()
            };
        }
        // Reserve a little space at the scroll edge for the scrollbar.
        let card_width = ((width - 36. - 12. * (columns - 1.)) / columns)
            .floor()
            .max(10.);
        let thumb_height = (card_width - 10.) * 9. / 16.;
        for (_, row) in &self.state.source_rows {
            if let Some(mut v) = row.borrow_mut::<View>() {
                v.walk = Walk::fixed(card_width, thumb_height + 46.);
            }
            if let Some(mut v) = row.view(cx, ids!(thumb)).borrow_mut() {
                v.walk.height = Size::Fixed(thumb_height);
            }
        }
    }
}
