//! ArkTS polls for commands. Native C callbacks can bypass ArkTS for media.
use crate::{
    control::Profile,
    ffi,
    ring::{Bytes, H264Packet},
};
#[cfg(target_env = "ohos")]
use napi_derive_ohos::napi;

const PROFILE: Profile = Profile {
    name: "openharmony",
    camera: "@kit.CameraKit/OH_Camera",
    screen: "OH_AVScreenCapture",
    codec: "OH_AVCodec",
    audio: "OHAudio",
    processing: "OH_AudioCapturer",
    mode: "AUDIOSTREAM_SOURCE_TYPE_VOICE_COMMUNICATION",
    route: "OH_AudioRenderer",
    background: "KEEP_BACKGROUND_RUNNING",
};
platform_backend!(OhosMediaBackend);

pub use crate::ffi::ohos::*;

#[cfg_attr(target_env = "ohos", napi)]
pub fn ohos_meet_take_command_json() -> String {
    shared().take_command_json()
}

#[cfg_attr(target_env = "ohos", napi)]
pub fn ohos_meet_report_permission_result(id: String, granted: bool) -> bool {
    shared().report_permission_result(&id, granted)
}

#[cfg_attr(target_env = "ohos", napi)]
pub fn ohos_meet_on_fold_display_mode_changed(
    width: u32,
    height: u32,
    posture: u32,
    degrees: i32,
) -> bool {
    ffi::fold(shared(), width, height, posture, degrees)
}

#[cfg_attr(target_env = "ohos", napi)]
pub fn ohos_meet_on_lifecycle(state: u32) -> bool {
    ffi::lifecycle(shared(), state)
}

#[cfg_attr(target_env = "ohos", napi)]
pub fn ohos_meet_on_route_disconnected(bluetooth: bool) {
    ffi::disconnect(shared(), bluetooth)
}

pub fn ohos_meet_push_camera_nv12(bytes: Bytes, w: u32, h: u32, pts: u64, deg: i32) -> bool {
    shared()
        .rings
        .push_nv12(ffi::frame(bytes, w, h, pts, deg, false, 0))
}
pub fn ohos_meet_push_screen_nv12(bytes: Bytes, w: u32, h: u32, pts: u64, deg: i32) -> bool {
    shared()
        .rings
        .push_nv12(ffi::frame(bytes, w, h, pts, deg, true, 0))
}
pub fn ohos_meet_push_encoded_h264(bytes: Bytes, pts_us: u64, screen: bool) -> bool {
    shared().rings.push_h264(H264Packet {
        bytes,
        pts_us,
        source: ffi::source(screen),
        stream_id: 0,
    })
}
pub fn ohos_meet_pop_remote_h264() -> Option<H264Packet> {
    shared().rings.pop_remote_h264()
}
pub fn ohos_meet_push_mic_pcm16(samples: &[i16]) -> bool {
    shared().rings.push_mic_pcm16(samples)
}
pub fn ohos_meet_pull_speaker_pcm16(samples: &mut [i16]) -> usize {
    shared().rings.pull_speaker_pcm16(samples)
}

#[cfg(target_env = "ohos")]
mod ark {
    use super::*;
    use napi_ohos::bindgen_prelude::{Int16Array, Uint8Array};

    #[napi(js_name = "ohosMeetPushCameraNv12")]
    pub fn push_camera(data: Uint8Array, w: u32, h: u32, pts: i64, deg: i32) -> bool {
        pts >= 0
            && data.len() <= crate::ring::MAX_NV12
            && ohos_meet_push_camera_nv12(Bytes::copy_from_slice(&data), w, h, pts as u64, deg)
    }

    #[napi(js_name = "ohosMeetPushScreenNv12")]
    pub fn push_screen(data: Uint8Array, w: u32, h: u32, pts: i64, deg: i32) -> bool {
        pts >= 0
            && data.len() <= crate::ring::MAX_NV12
            && ohos_meet_push_screen_nv12(Bytes::copy_from_slice(&data), w, h, pts as u64, deg)
    }

    #[napi(js_name = "ohosMeetPushEncodedH264")]
    pub fn push_encoded(data: Uint8Array, pts: i64, screen: bool) -> bool {
        pts >= 0
            && data.len() <= crate::ring::MAX_H264
            && ohos_meet_push_encoded_h264(Bytes::copy_from_slice(&data), pts as u64, screen)
    }

    #[napi(object)]
    pub struct RemotePacket {
        pub data: Uint8Array,
        pub pts_us: i64,
        pub stream_id: u32,
        pub screen: bool,
    }

    #[napi(js_name = "ohosMeetPopRemoteH264")]
    pub fn pop_remote() -> Option<RemotePacket> {
        ohos_meet_pop_remote_h264().map(|p| RemotePacket {
            data: p.bytes.to_vec().into(),
            pts_us: p.pts_us as i64,
            stream_id: p.stream_id,
            screen: p.source == crate::ring::Source::Screen,
        })
    }

    #[napi(js_name = "ohosMeetPushMicPcm16")]
    pub fn push_mic(samples: Int16Array) -> bool {
        ohos_meet_push_mic_pcm16(&samples)
    }

    #[napi(js_name = "ohosMeetPullSpeakerPcm16")]
    pub fn pull_speaker(mut samples: Int16Array) -> u32 {
        ohos_meet_pull_speaker_pcm16(&mut samples) as u32
    }
}

#[cfg_attr(target_env = "ohos", napi)]
pub fn ohos_meet_report_capture_stopped(id: String) -> bool {
    shared().report_capture_stopped(&id)
}

#[cfg_attr(target_env = "ohos", napi)]
pub fn ohos_meet_on_power(state: u32, saver: bool) -> bool {
    ffi::power(shared(), state, saver)
}
