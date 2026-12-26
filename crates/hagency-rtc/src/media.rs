//! Bounded mailboxes shared between platform callbacks, RTC and the renderer.
use crate::{audio::AudioIo, DecodedVideoFrame};
use crossbeam_queue::ArrayQueue;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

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

impl DecodedVideoFrame {
    pub fn valid_nv12(&self) -> bool {
        let pixels = u64::from(self.width) * u64::from(self.height);
        pixels > 0
            && self.width.is_multiple_of(2)
            && self.height.is_multiple_of(2)
            && self.y_plane.len() as u64 == pixels
            && self.uv_plane.len() as u64 == pixels / 2
    }
}

pub struct MediaBridge {
    pub audio: AudioIo,
    pub(crate) outgoing: [ArrayQueue<VideoAccessUnit>; 2],
    incoming: ArrayQueue<VideoAccessUnit>,
    frames: ArrayQueue<DecodedVideoFrame>,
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
            outgoing: std::array::from_fn(|_| ArrayQueue::new(3)),
            incoming: ArrayQueue::new(8),
            frames: ArrayQueue::new(8),
            idr: std::array::from_fn(|_| AtomicBool::new(true)),
            codec,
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
            self.idr[i].store(true, Ordering::Release)
        }
    }
    pub fn take_keyframe_request(&self, screen: bool) -> bool {
        self.idr[screen as usize].swap(false, Ordering::AcqRel)
    }
    pub(crate) fn receive(&self, unit: VideoAccessUnit) {
        if let Some(codec) = &self.codec {
            if let Some(frame) = codec.decode(&unit) {
                self.push_decoded(frame);
            }
        } else {
            self.incoming.force_push(unit);
        }
    }
    /// Host-managed decoder input when no synchronous codec was installed.
    pub fn pop_encoded(&self) -> Option<VideoAccessUnit> {
        self.incoming.pop()
    }
    pub fn push_decoded(&self, frame: DecodedVideoFrame) -> bool {
        if !frame.valid_nv12() {
            return false;
        }
        self.frames.force_push(frame);
        true
    }
    pub fn pop_frame(&self) -> Option<DecodedVideoFrame> {
        self.frames.pop()
    }
}
