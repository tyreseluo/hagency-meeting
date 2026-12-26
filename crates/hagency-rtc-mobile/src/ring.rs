//! Nonblocking callback queues. A control transition replaces the affected
//! queue atomically, so a late writer cannot repopulate a muted queue.
use crate::rotation::{normalize_rotation, plane_size, Orientation};
use arc_swap::ArcSwapOption;
pub use bytes::Bytes;
use crossbeam_queue::ArrayQueue;
use hagency_rtc::CameraFacing;
use std::sync::Arc;

pub const SAMPLE_RATE: usize = 48_000;
pub const MAX_H264: usize = 4 * 1024 * 1024;
pub const MAX_NV12: usize = 4096 * 2160 * 3 / 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Source {
    Camera,
    Screen,
}

#[derive(Debug, Clone)]
pub struct Nv12Frame {
    pub bytes: Bytes,
    pub width: u32,
    pub height: u32,
    pub pts_us: u64,
    pub orientation: Orientation,
    pub source: Source,
    /// Local capture uses 0. Remote IDs identify independent decoder streams.
    pub stream_id: u32,
}

impl Nv12Frame {
    pub fn planes(&self) -> (&[u8], &[u8]) {
        self.bytes.split_at(self.bytes.len() * 2 / 3)
    }
}

#[derive(Debug, Clone)]
pub struct H264Packet {
    pub bytes: Bytes,
    pub pts_us: u64,
    pub source: Source,
    pub stream_id: u32,
}

impl H264Packet {
    pub fn valid(&self) -> bool {
        let data = self.bytes.as_ref();
        data.len() <= MAX_H264
            && data
                .strip_prefix(&[0, 0, 0, 1])
                .or_else(|| data.strip_prefix(&[0, 0, 1]))
                .and_then(|nal| nal.first())
                .is_some_and(|&b| crate::codec::valid_header(b))
    }
}

struct Video {
    frames: ArrayQueue<Nv12Frame>,
    packets: ArrayQueue<H264Packet>,
    mirror: bool,
}

impl Video {
    fn new(mirror: bool, remote: bool) -> Arc<Self> {
        Arc::new(Self {
            frames: ArrayQueue::new(if remote { 9 } else { 2 }),
            packets: ArrayQueue::new(if remote { 32 } else { 8 }),
            mirror,
        })
    }
}

/// PCM queues use samples rather than fixed 10ms blocks so irregular hardware
/// periods never truncate a block. One hardware writer per direction.
#[derive(Default)]
pub struct MediaRings {
    camera: ArcSwapOption<Video>,
    screen: ArcSwapOption<Video>,
    remote: ArcSwapOption<Video>,
    mic: ArcSwapOption<ArrayQueue<i16>>,
    speaker: ArcSwapOption<ArrayQueue<i16>>,
}

impl MediaRings {
    fn local(&self, source: Source) -> &ArcSwapOption<Video> {
        match source {
            Source::Camera => &self.camera,
            Source::Screen => &self.screen,
        }
    }

    pub(crate) fn capture(&self, source: Source, enabled: bool, facing: CameraFacing) {
        let mirror = source == Source::Camera && facing == CameraFacing::Front;
        self.local(source)
            .store(enabled.then(|| Video::new(mirror, false)));
    }

    pub(crate) fn decoding(&self, active: bool) {
        self.remote.store(active.then(|| Video::new(false, true)));
    }

    pub(crate) fn audio(&self, input: bool, active: bool) {
        let slot = if input { &self.mic } else { &self.speaker };
        slot.store(active.then(|| Arc::new(ArrayQueue::new(SAMPLE_RATE / 10))));
    }

    /// Pass Bytes::from_owner for a retained native mapping. The release runs
    /// only after the last frame reference is gone, including overflow eviction.
    pub fn push_nv12(&self, frame: Nv12Frame) -> bool {
        let slot = if frame.stream_id == 0 {
            self.local(frame.source)
        } else {
            &self.remote
        };
        let guard = slot.load();
        let Some(queue) = guard.as_ref() else {
            return false;
        };
        let Some(size) = plane_size(frame.width, frame.height) else {
            return false;
        };
        if frame.bytes.len() != size + size / 2 {
            return false;
        }
        let mut frame = frame;
        frame.orientation.mirror_preview = queue.mirror;
        frame.orientation.rotation_deg = normalize_rotation(frame.orientation.rotation_deg.into());
        queue.frames.force_push(frame);
        true
    }

    pub fn pop_nv12(&self, source: Source) -> Option<Nv12Frame> {
        self.local(source).load().as_ref()?.frames.pop()
    }

    pub fn pop_decoded_nv12(&self) -> Option<Nv12Frame> {
        self.remote.load().as_ref()?.frames.pop()
    }

    /// Reject congestion explicitly so a caller can request a new keyframe.
    pub fn push_h264(&self, packet: H264Packet) -> bool {
        if !packet.valid() {
            return false;
        }
        let slot = if packet.stream_id == 0 {
            self.local(packet.source)
        } else {
            &self.remote
        };
        slot.load()
            .as_ref()
            .is_some_and(|v| v.packets.push(packet).is_ok())
    }

    pub fn pop_encoded_h264(&self, source: Source) -> Option<H264Packet> {
        self.local(source).load().as_ref()?.packets.pop()
    }

    pub fn pop_remote_h264(&self) -> Option<H264Packet> {
        self.remote.load().as_ref()?.packets.pop()
    }

    fn write(slot: &ArcSwapOption<ArrayQueue<i16>>, samples: &[i16]) -> bool {
        let guard = slot.load();
        let Some(queue) = guard.as_ref() else {
            return false;
        };
        if samples.is_empty() || samples.len() > queue.capacity() {
            return false;
        }
        for &s in samples {
            queue.force_push(s);
        }
        true
    }

    fn read(slot: &ArcSwapOption<ArrayQueue<i16>>, out: &mut [i16]) -> usize {
        let guard = slot.load();
        let mut count = 0;
        if let Some(queue) = guard.as_ref() {
            while count < out.len() {
                let Some(s) = queue.pop() else {
                    break;
                };
                out[count] = s;
                count += 1;
            }
        }
        out[count..].fill(0);
        count
    }

    pub fn push_mic_pcm16(&self, samples: &[i16]) -> bool {
        Self::write(&self.mic, samples)
    }
    pub fn pop_mic_pcm16(&self, out: &mut [i16]) -> usize {
        Self::read(&self.mic, out)
    }
    pub fn push_speaker_pcm16(&self, samples: &[i16]) -> bool {
        Self::write(&self.speaker, samples)
    }
    pub fn pull_speaker_pcm16(&self, out: &mut [i16]) -> usize {
        Self::read(&self.speaker, out)
    }
}
