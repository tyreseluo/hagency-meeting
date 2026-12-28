use super::*;
use crate::UiNetworkQuality;

fn bitrate(kbps: u32) -> String {
    if kbps < 1000 {
        format!("{kbps} kbps")
    } else {
        format!("{:.1} Mbps", kbps as f64 / 1000.)
    }
}
fn latency(ms: Option<u32>) -> String {
    ms.map_or_else(|| "—".into(), |n| format!("{n} ms"))
}
fn loss(pct: f32) -> String {
    if pct.is_finite() {
        format!("{:.1}%", pct.clamp(0., 100.))
    } else {
        "—".into()
    }
}

impl MeetingStageView {
    pub fn set_connecting_state(&mut self, cx: &mut Cx, connecting: bool, detail: &str) {
        if connecting {
            self.state
                .connecting_since
                .get_or_insert_with(Cx::monotonic_now);
        } else {
            self.state.connecting_since = None;
        }
        self.widget(cx, ids!(connecting_layer))
            .set_visible(cx, connecting);
        self.widget(cx, ids!(connecting_card))
            .set_visible(cx, connecting);
        self.widget(cx, ids!(connecting_detail)).set_text(
            cx,
            if detail.trim().is_empty() {
                "正在建立低延迟加密音视频通道…"
            } else {
                detail
            },
        );
        self.redraw(cx);
    }
    pub fn set_network_quality(&mut self, cx: &mut Cx, quality: UiNetworkQuality) {
        let bars = quality.bars.min(4);
        if let Some(mut button) = self.button(cx, ids!(net_pill)).borrow_mut() {
            button
                .draw_bg
                .set_dyn_instance(cx, id!(bars), &[bars as f32]);
        }
        let rtt = latency(quality.rtt_ms);
        self.widget(cx, ids!(net_pill)).set_text(
            cx,
            if quality.rtt_ms.is_some() {
                &rtt
            } else {
                "检测中"
            },
        );
        self.widget(cx, ids!(net_status)).set_text(
            cx,
            match bars {
                4 => "极佳",
                3 => "良好",
                2 => "一般",
                1 => "较差",
                _ => "测速中",
            },
        );
        self.widget(cx, ids!(net_latency)).set_text(
            cx,
            &format!("{rtt}  ·  抖动 {}", latency(quality.jitter_ms)),
        );
        self.widget(cx, ids!(net_loss)).set_text(
            cx,
            &format!(
                "↑ {}  /  ↓ {}",
                loss(quality.loss_up_pct),
                loss(quality.loss_down_pct)
            ),
        );
        self.widget(cx, ids!(net_rate)).set_text(
            cx,
            &format!(
                "↑ {}  /  ↓ {}",
                bitrate(quality.bitrate_up_kbps),
                bitrate(quality.bitrate_down_kbps)
            ),
        );
        let mut media = if quality.width > 0 && quality.height > 0 {
            format!("{}×{} @ {}fps", quality.width, quality.height, quality.fps)
        } else {
            "—".to_string()
        };
        if !quality.transport.trim().is_empty() {
            media.push_str("  ·  ");
            media.push_str(quality.transport.trim());
        }
        self.widget(cx, ids!(net_media)).set_text(cx, &media);
        self.redraw(cx);
    }
    pub(super) fn show_network(&mut self, cx: &mut Cx, open: bool) {
        self.widget(cx, ids!(net_anchor)).set_visible(cx, open);
        self.widget(cx, ids!(net_popover)).set_visible(cx, open);
        self.redraw(cx);
    }
    pub(super) fn layout_telemetry(&mut self, cx: &mut Cx, w: f64, h: f64, header_height: f64) {
        if let Some(mut anchor) = self.view(cx, ids!(net_anchor)).borrow_mut() {
            anchor.layout.padding.top = header_height + 6.;
        }
        if let Some(mut card) = self.view(cx, ids!(net_popover)).borrow_mut() {
            card.walk.width = Size::Fixed((w - 24.).clamp(0., 312.));
            card.layout.spacing = if h - header_height < 290. { 4. } else { 10. };
        }
        let Some(start) = self.state.connecting_since else {
            return;
        };
        if w < 680. && self.state.drawer != Drawer::Closed {
            return;
        }
        let split = w >= WIDE && self.state.drawer != Drawer::Closed;
        let width = (w - 40. - if split { 314. } else { 0. }).clamp(0., 340.);
        if let Some(mut card) = self.view(cx, ids!(connecting_card)).borrow_mut() {
            card.walk.width = Size::Fixed(width);
        }
        for id in [id!(connecting_title), id!(connecting_detail)] {
            if let Some(mut label) = self.label(cx, &[id]).borrow_mut() {
                label.walk.max_width = Some(FitBound::Abs((width - 36.).max(0.)));
            }
        }
        if let Some(mut spinner) = self.view(cx, ids!(spinner)).borrow_mut() {
            spinner.draw_bg.set_dyn_instance(
                cx,
                id!(phase),
                &[(Cx::monotonic_now() - start) as f32 * 5.],
            );
        }
        if !cx.next_frame_is_pending(self.state.animation) {
            self.state.animation = cx.new_next_frame();
        }
    }
}
