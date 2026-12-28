//! Bounded mailboxes shared between platform callbacks, RTC and the renderer.
use crate::{audio::AudioIo, DecodedVideoFrame};
use arc_swap::ArcSwapOption;
use crossbeam_queue::ArrayQueue;
use std::collections::VecDeque;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};
use tokio::sync::Notify;

#[derive(Debug, Clone)]
pub struct VideoAccessUnit {
    pub peer_id: String,
    pub is_screen_share: bool,
    pub pts_us: u64,
    pub annex_b: Vec<u8>,
}

/// Implement with a platform VideoStreamEncoder/Decoder. Asynchronous
/// implementations can return None and post the result to MediaBridge later.
pub trait HardwareVideoCodec: Send + Sync {
    fn encode(&self, frame: &DecodedVideoFrame, force_idr: bool) -> Option<Vec<u8>>;
    fn decode(&self, frame: &VideoAccessUnit) -> Option<DecodedVideoFrame>;
}

struct Wake(Arc<dyn Fn() + Send + Sync>);

#[derive(Default)]
struct Callback(ArcSwapOption<Wake>);

impl Callback {
    fn set(&self, wake: Arc<dyn Fn() + Send + Sync>) {
        self.0.store(Some(Arc::new(Wake(wake))));
    }

    fn notify(&self) {
        if let Some(wake) = self.0.load().as_ref() {
            (wake.0)();
        }
    }
}

pub struct MediaBridge {
    pub audio: AudioIo,
    // A new queue on each opt-in isolates late callbacks from an old share.
    pub(crate) screen_audio: ArcSwapOption<ArrayQueue<f32>>,
    pub(crate) outgoing: [ArrayQueue<VideoAccessUnit>; 2],
    incoming: ArrayQueue<VideoAccessUnit>,
    // One pending frame per SSRC-equivalent track. Replacing a frame keeps
    // its position in the ready list, so busy producers can't starve others.
    frames: Mutex<VecDeque<DecodedVideoFrame>>,
    encoded_wake: Callback,
    decoded_wake: Callback,
    pub(crate) video_ready: Notify,
    pub(crate) recovery_ready: Notify,
    recovery: ArrayQueue<(String, bool)>,
    pub(crate) need_refresh: [AtomicBool; 2],
    pub(crate) idr: [AtomicBool; 2],
    codec: Option<Arc<dyn HardwareVideoCodec>>,
}

impl Default for MediaBridge {
    fn default() -> Self {
        Self::new(None)
    }
}
impl MediaBridge {
    pub fn new(codec: Option<Arc<dyn HardwareVideoCodec>>) -> Self {
        Self {
            audio: AudioIo::default(),
            screen_audio: ArcSwapOption::empty(),
            // Absorb up to 200 ms of 60 fps video without breaking the prediction chain.
            outgoing: std::array::from_fn(|_| ArrayQueue::new(12)),
            incoming: ArrayQueue::new(64),
            frames: Mutex::default(),
            encoded_wake: Callback::default(),
            decoded_wake: Callback::default(),
            video_ready: Notify::new(),
            recovery_ready: Notify::new(),
            recovery: ArrayQueue::new(64),
            need_refresh: std::array::from_fn(|_| AtomicBool::new(true)),
            idr: std::array::from_fn(|_| AtomicBool::new(true)),
            codec,
        }
    }
    /// System capture is opt-in and independent of the microphone/whisper route.
    pub fn set_screen_audio_enabled(&self, enabled: bool) {
        if !enabled {
            self.screen_audio.store(None);
        } else if self.screen_audio.load().is_none() {
            self.screen_audio
                .store(Some(Arc::new(ArrayQueue::new(6 * crate::audio::SAMPLES))));
        }
    }

    /// Feed mono 48 kHz system PCM. The RTC thread drains 20 ms per tick.
    pub fn push_screen_audio_frame(&self, pcm: &[f32]) {
        if let Some(queue) = self.screen_audio.load().as_ref() {
            for &sample in pcm {
                queue.force_push(sample);
            }
        }
    }

    pub fn capture(&self, frame: DecodedVideoFrame) -> bool {
        if !frame.valid_nv12() {
            return false;
        }
        if let Some(codec) = &self.codec {
            let key = self.take_keyframe_request(frame.is_screen_share);
            if let Some(annex_b) = codec.encode(&frame, key) {
                self.push_encoded(VideoAccessUnit {
                    peer_id: frame.peer_id.clone(),
                    is_screen_share: frame.is_screen_share,
                    pts_us: frame.pts_us,
                    annex_b,
                });
            }
        }
        self.push_decoded(frame)
    }
    pub fn push_encoded(&self, unit: VideoAccessUnit) {
        let i = unit.is_screen_share as usize;
        if self.outgoing[i].force_push(unit).is_some() {
            self.need_refresh[i].store(true, Ordering::Release);
            self.idr[i].store(true, Ordering::Release);
        }
        self.video_ready.notify_one();
    }
    pub(crate) fn restart_video(&self, i: usize) {
        for _ in 0..self.outgoing[i].capacity() {
            if self.outgoing[i].pop().is_none() {
                break;
            }
        }
        self.need_refresh[i].store(true, Ordering::Release);
        self.idr[i].store(true, Ordering::Release);
    }
    /// Install a nonblocking notifier. Drain pop_encoded on a decoder worker.
    /// Use a weak bridge reference if the callback needs to refer back to it.
    pub fn set_encoded_wake(&self, wake: Arc<dyn Fn() + Send + Sync>) {
        self.encoded_wake.set(wake);
        if !self.incoming.is_empty() {
            self.encoded_wake.notify();
        }
    }
    /// Install a nonblocking UI notifier. Drain pop_frame on the UI thread.
    pub fn set_decoded_wake(&self, wake: Arc<dyn Fn() + Send + Sync>) {
        self.decoded_wake.set(wake);
        if !self.frames.lock().unwrap().is_empty() {
            self.decoded_wake.notify();
        }
    }
    /// Report a lost reference or decoder error. The RTC thread coalesces
    /// requests and enforces the per-SSRC feedback cooldown.
    pub fn request_remote_pli(&self, peer_id: &str, is_screen_share: bool) {
        self.recovery
            .force_push((peer_id.to_owned(), is_screen_share));
        self.recovery_ready.notify_one();
    }
    pub(crate) fn next_recovery(&self) -> Option<(String, bool)> {
        self.recovery.pop()
    }
    pub fn take_keyframe_request(&self, screen: bool) -> bool {
        self.idr[screen as usize].swap(false, Ordering::AcqRel)
    }
    /// Return false on pre-decode overflow. Caller owns the SSRC and can
    /// immediately invalidate its reference chain before the next RTP packet.
    pub(crate) fn receive(&self, unit: VideoAccessUnit) -> bool {
        if let Some(codec) = &self.codec {
            if let Some(frame) = codec.decode(&unit) {
                self.push_decoded(frame);
            }
        } else {
            if self.incoming.push(unit).is_err() {
                return false;
            }
            self.encoded_wake.notify();
        }
        true
    }
    /// Host-managed decoder input when no synchronous codec was installed.
    pub fn pop_encoded(&self) -> Option<VideoAccessUnit> {
        self.incoming.pop()
    }
    pub fn push_decoded(&self, frame: DecodedVideoFrame) -> bool {
        if !frame.valid_nv12() {
            return false;
        }
        let old = {
            let mut frames = self.frames.lock().unwrap();
            if let Some(slot) = frames
                .iter_mut()
                .find(|f| f.peer_id == frame.peer_id && f.is_screen_share == frame.is_screen_share)
            {
                Some(std::mem::replace(slot, frame))
            } else {
                // 64 remote SSRCs and two local previews.
                if frames.len() >= 66 {
                    return false;
                }
                frames.push_back(frame);
                None
            }
        };
        drop(old);
        self.decoded_wake.notify();
        true
    }
    pub fn pop_frame(&self) -> Option<DecodedVideoFrame> {
        self.frames.lock().unwrap().pop_front()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::synthetic::pattern;
    use std::sync::atomic::AtomicUsize;

    fn unit(n: u64) -> VideoAccessUnit {
        VideoAccessUnit {
            peer_id: "alice".into(),
            is_screen_share: true,
            pts_us: n,
            annex_b: vec![0, 0, 1, 1],
        }
    }

    #[test]
    fn outgoing_video_absorbs_twelve_frames_before_requesting_refresh() {
        let bridge = MediaBridge::default();
        for track in 0..2 {
            let screen = track == 1;
            bridge.need_refresh[track].store(false, Ordering::Release);
            bridge.take_keyframe_request(screen);
            for n in 0..12 {
                bridge.push_encoded(VideoAccessUnit {
                    is_screen_share: screen,
                    ..unit(n)
                });
            }
            assert!(!bridge.need_refresh[track].load(Ordering::Acquire));
            assert!(!bridge.take_keyframe_request(screen));
            bridge.push_encoded(VideoAccessUnit {
                is_screen_share: screen,
                ..unit(12)
            });
            assert!(bridge.need_refresh[track].load(Ordering::Acquire));
            assert!(bridge.take_keyframe_request(screen));
            assert_eq!(bridge.outgoing[track].pop().unwrap().pts_us, 1);
        }
    }

    #[test]
    fn latest_per_peer_and_source_preserves_fairness() {
        let bridge = MediaBridge::default();
        let wakes = Arc::new(AtomicUsize::default());
        let count = wakes.clone();
        bridge.set_decoded_wake(Arc::new(move || {
            count.fetch_add(1, Ordering::Relaxed);
        }));
        bridge.push_decoded(pattern(1));
        let mut screen = pattern(2);
        screen.is_screen_share = true;
        bridge.push_decoded(screen);
        let mut other = pattern(3);
        other.peer_id = "bob".into();
        bridge.push_decoded(other);
        for i in 4..100 {
            bridge.push_decoded(pattern(i));
        }
        assert_eq!(wakes.load(Ordering::Relaxed), 99);
        for pts in [99, 2, 3] {
            assert_eq!(bridge.pop_frame().unwrap().pts_us, pts);
        }
        assert!(bridge.pop_frame().is_none());
    }
    #[tokio::test]
    async fn encoded_wake_and_overflow_preserve_the_valid_prefix() {
        let bridge = MediaBridge::default();
        let wakes = Arc::new(AtomicUsize::default());
        let count = wakes.clone();
        bridge.set_encoded_wake(Arc::new(move || {
            count.fetch_add(1, Ordering::Relaxed);
        }));
        for i in 0..65 {
            assert_eq!(bridge.receive(unit(i)), i < 64);
        }
        assert_eq!(wakes.load(Ordering::Relaxed), 64);

        for i in 0..64 {
            assert_eq!(bridge.pop_encoded().unwrap().pts_us, i);
        }
        bridge.push_encoded(unit(42));
        tokio::time::timeout(
            std::time::Duration::from_millis(100),
            bridge.video_ready.notified(),
        )
        .await
        .unwrap();
    }
}
