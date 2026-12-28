use super::*;
use makepad_widgets::makepad_platform::event::{video_playback::CameraPreviewMode, VideoSource};
pub(super) struct Player {
    id: LiveId,
    texture: Texture,
    size: Option<(u32, u32)>,
}

impl App {
    pub(super) fn video(&mut self, cx: &mut Cx, key: &str, size: Option<(u32, u32)>) {
        let player = self.state.videos.entry(key.into()).or_insert_with(|| {
            let texture = Texture::new_with_format(cx, TextureFormat::VideoExternal);
            let id = LiveId::unique();
            cx.prepare_video_playback(
                id,
                VideoSource::Network(format!("rtc:{key}")),
                CameraPreviewMode::Texture,
                0,
                texture.texture_id(),
                false,
                true,
            );
            Player {
                id,
                texture,
                size: None,
            }
        });
        if size.is_some() {
            player.size = size;
            self.bind_video(cx, key);
        }
    }
    fn bind_video(&self, cx: &mut Cx, key: &str) {
        let player = &self.state.videos[key];
        let Some((w, h)) = player.size else { return };
        let frame = Some((player.texture.clone(), w, h));
        if self.state.page == Page::Stage {
            self.stage(cx, |s, cx| s.set_external_video_frame(cx, key, frame));
        } else if key == "local" {
            self.lobby(cx, |v, cx| v.set_local_external_video(cx, frame));
        }
    }
    pub(super) fn bind_videos(&self, cx: &mut Cx) {
        for key in self.state.videos.keys() {
            self.bind_video(cx, key);
        }
    }
    pub(super) fn remove_video(&mut self, cx: &mut Cx, key: &str) {
        if let Some(player) = self.state.videos.remove(key) {
            self.stage(cx, |s, cx| s.set_external_video_frame(cx, key, None));
            if key == "local" {
                self.lobby(cx, |v, cx| v.set_local_external_video(cx, None));
            }
            cx.cleanup_video_playback_resources(player.id);
        }
    }
}
