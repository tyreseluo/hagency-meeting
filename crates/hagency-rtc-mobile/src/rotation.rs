//! Physical orientation is independent of logical window size and WebRTC tracks.
use hagency_meet_proto::{ClientSignalMsg, MediaTrackKind, VideoQualityLayer};
use hagency_rtc::CameraFacing;

pub fn normalize_rotation(degrees: i32) -> u16 {
    (((degrees.rem_euclid(360) + 45) / 90 % 4) * 90) as u16
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Orientation {
    pub rotation_deg: u16,
    /// Mirror only the local preview, never outbound pixels.
    pub mirror_preview: bool,
}

impl Orientation {
    pub fn sensor(sensor_deg: i32, display_deg: i32, facing: CameraFacing) -> Self {
        let front = facing == CameraFacing::Front;
        let display = display_deg.rem_euclid(360);
        Self {
            rotation_deg: normalize_rotation(
                sensor_deg.rem_euclid(360) + if front { display } else { -display },
            ),
            mirror_preview: front,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum FoldPosture {
    #[default]
    Flat,
    Folded,
    Dual,
    Triple,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Geometry {
    pub width_pt: u32,
    pub height_pt: u32,
    pub posture: FoldPosture,
    pub rotation_deg: u16,
}

impl Default for Geometry {
    fn default() -> Self {
        Self {
            width_pt: 390,
            height_pt: 844,
            posture: FoldPosture::Flat,
            rotation_deg: 0,
        }
    }
}

impl Geometry {
    pub fn aspect_ratio(self) -> f32 {
        self.width_pt as f32 / self.height_pt.max(1) as f32
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Lifecycle {
    #[default]
    Foreground,
    PictureInPicture,
    BackgroundAudio,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ThermalState {
    #[default]
    Nominal,
    Serious,
    Critical,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MobileThermalPolicy {
    pub geometry: Geometry,
    pub lifecycle: Lifecycle,
    pub thermal: ThermalState,
    pub battery_saver: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GalleryBudget {
    pub max_tiles: usize,
    pub layer: VideoQualityLayer,
}

impl MobileThermalPolicy {
    pub fn budget(self) -> GalleryBudget {
        let max_tiles = if self.lifecycle == Lifecycle::BackgroundAudio
            || self.thermal == ThermalState::Critical
        {
            0
        } else if self.lifecycle == Lifecycle::PictureInPicture
            || self.thermal == ThermalState::Serious
        {
            1
        } else if self.geometry.width_pt >= 720 && !self.battery_saver {
            9
        } else {
            4
        };
        GalleryBudget {
            max_tiles,
            layer: if max_tiles > 4 {
                VideoQualityLayer::Medium
            } else {
                VideoQualityLayer::Low
            },
        }
    }

    /// Pass all remote camera peers and the current page in display order.
    /// Explicitly disable off-page peers, including all peers in audio-only mode.
    pub fn subscriptions(self, peers: &[String], visible: &[String]) -> Vec<ClientSignalMsg> {
        let budget = self.budget();
        let page = &visible[..budget.max_tiles.min(visible.len())];
        peers
            .iter()
            .map(|peer_id| ClientSignalMsg::SetSubscription {
                peer_id: peer_id.clone(),
                track_kind: MediaTrackKind::Camera,
                layer: budget.layer,
                enabled: page.contains(peer_id),
            })
            .collect()
    }
}

pub(crate) fn plane_size(width: u32, height: u32) -> Option<usize> {
    if width == 0
        || height == 0
        || !width.is_multiple_of(2)
        || !height.is_multiple_of(2)
        || width > 8192
        || height > 8192
    {
        return None;
    }
    let size = width as usize * height as usize;
    (size <= 4096 * 2160).then_some(size)
}

/// Rotate tightly packed Y and interleaved UV clockwise. For 90/270 degrees
/// the result has height columns and width rows. Prefer metadata for preview.
pub fn rotate_nv12(input: &[u8], width: u32, height: u32, degrees: i32) -> Option<Vec<u8>> {
    let size = plane_size(width, height)?;
    if input.len() != size + size / 2 {
        return None;
    }
    let turn = normalize_rotation(degrees);
    if turn == 0 {
        return Some(input.to_vec());
    }
    let mut out = vec![0; input.len()];
    for (offset, step) in [(0, 1), (size, 2)] {
        let w = width as usize / step;
        let h = height as usize / step;
        for y in 0..h {
            for x in 0..w {
                let src = offset + (y * w + x) * step;
                let dst = offset
                    + step
                        * match turn {
                            90 => x * h + (h - 1 - y),
                            180 => (h - 1 - y) * w + (w - 1 - x),
                            _ => (w - 1 - x) * h + y,
                        };
                out[dst..dst + step].copy_from_slice(&input[src..src + step]);
            }
        }
    }
    Some(out)
}
