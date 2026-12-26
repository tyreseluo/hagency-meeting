use super::*;
use crate::ring::{Bytes, H264Packet, Source, MAX_H264};
use crate::rotation::*;
use hagency_meet_proto::{ClientSignalMsg, VideoQualityLayer};
use serde_json::Value;
use std::sync::atomic::{AtomicUsize, Ordering};

const NV: &[u8] = &[0, 1, 2, 3, 4, 5, 6, 7, 10, 11, 20, 21];
const IDR: &[u8] = &[0, 0, 0, 1, 0x65, 0x42];

fn command(b: &MobileBackend, name: &str) -> Value {
    loop {
        let raw = b.take_command_json();
        assert!(!raw.is_empty(), "missing {name}");
        let cmd: Value = serde_json::from_str(&raw).unwrap();
        if cmd["type"] == name {
            return cmd;
        }
    }
}
fn grant(b: &MobileBackend, name: &str) {
    let p = command(b, "permission");
    assert_eq!(p["permission"], name);
    assert!(b.report_permission_result(p["id"].as_str().unwrap(), true));
    assert_eq!(command(b, name)["enabled"], true);
}
fn camera(b: &MobileBackend) {
    b.set_camera_enabled(true).unwrap();
    grant(b, "camera");
}
fn mic(b: &MobileBackend) {
    b.set_microphone_muted(false).unwrap();
    grant(b, "microphone");
}
fn packet(stream_id: u32) -> H264Packet {
    H264Packet {
        bytes: Bytes::from_static(IDR),
        pts_us: 9001,
        stream_id,
        source: Source::Camera,
    }
}
fn nv(pts: u64) -> ring::Nv12Frame {
    ffi::frame(Bytes::from_static(NV), 4, 2, pts, 0, false, 0)
}

#[test]
fn wave_zero_const_constructor_and_trait() {
    static ADAPTER: MobileMediaAdapter = MobileMediaAdapter::new();

    let backend: &dyn PlatformMediaBackend = &ADAPTER;
    assert!(backend.supports_camera_flip());
    assert_eq!(backend.flip_camera(), Ok(CameraFacing::Back));
    assert_eq!(backend.flip_camera(), Ok(CameraFacing::Front));
}

#[test]
fn platform_names() {
    assert_eq!(IosMediaBackend::isolated().platform_name(), "ios");
    assert_eq!(AndroidMediaBackend::isolated().platform_name(), "android");
    assert_eq!(OhosMediaBackend::isolated().platform_name(), "openharmony");
}

#[test]
fn ios_voice_session_and_replaykit() {
    let b = IosMediaBackend::isolated();
    b.set_screen_share_enabled(true).unwrap();
    let audio = command(&b, "audio");
    assert_eq!(audio["api"], "AVAudioSession.PlayAndRecord");
    assert_eq!(audio["mode"], "VoiceChat");
    assert_eq!(audio["processing"], "VoiceProcessingIO");
    for key in ["aec", "ns", "agc"] {
        assert_eq!(audio[key], true);
    }
    assert_eq!(command(&b, "codec")["api"], "VideoToolbox");
    let p = command(&b, "permission");
    b.report_permission_result(p["id"].as_str().unwrap(), true);
    assert_eq!(command(&b, "screen")["api"], "ReplayKit.RPScreenRecorder");
}

#[test]
fn android_audio_and_foreground_projection() {
    let b = AndroidMediaBackend::isolated();
    b.set_screen_share_enabled(true).unwrap();
    let audio = command(&b, "audio");
    assert_eq!(audio["mode"], "VOICE_COMMUNICATION");
    assert!(audio["processing"]
        .as_str()
        .unwrap()
        .contains("AcousticEchoCanceler"));
    assert_eq!(command(&b, "codec")["api"], "AMediaCodec");
    let p = command(&b, "permission");
    b.report_permission_result(p["id"].as_str().unwrap(), true);
    let screen = command(&b, "screen");
    assert_eq!(screen["api"], "MediaProjection");
    assert_eq!(screen["foregroundService"], true);
}

#[test]
fn ohos_arkts_poll_and_media_roundtrip() {
    use crate::ohos::*;
    let b = OhosMediaBackend::new();
    assert_eq!(ohos_meet_take_command_json(), "");
    b.set_camera_enabled(true).unwrap();
    b.set_microphone_muted(false).unwrap();
    b.set_screen_share_enabled(true).unwrap();
    let mut seen = Vec::new();
    loop {
        let raw = ohos_meet_take_command_json();
        if raw.is_empty() {
            break;
        }
        let v: Value = serde_json::from_str(&raw).unwrap();
        let key = v["type"].as_str().unwrap();
        seen.push(key.to_string());
        match key {
            "permission" => {
                let id = v["id"].as_str().unwrap().to_string();
                assert!(!ohos_meet_report_permission_result("unknown".into(), true));
                assert!(ohos_meet_report_permission_result(id.clone(), true));
                assert!(!ohos_meet_report_permission_result(id, true));
            }
            "background" => assert_eq!(v["api"], "KEEP_BACKGROUND_RUNNING"),
            "camera" => assert_eq!(v["api"], "@kit.CameraKit/OH_Camera"),
            "screen" => assert_eq!(v["api"], "OH_AVScreenCapture"),
            "audio" => assert_eq!(v["mode"], "AUDIOSTREAM_SOURCE_TYPE_VOICE_COMMUNICATION"),
            "codec" => assert_eq!(v["api"], "OH_AVCodec"),
            _ => {}
        }
    }
    for key in [
        "background",
        "camera",
        "screen",
        "audio",
        "codec",
        "microphone",
    ] {
        assert!(seen.iter().any(|x| x == key));
    }
    assert!(ohos_meet_push_camera_nv12(
        Bytes::from_static(NV),
        4,
        2,
        10,
        -90
    ));
    assert!(ohos_meet_push_screen_nv12(
        Bytes::from_static(NV),
        4,
        2,
        11,
        0
    ));
    let camera = b.rings.pop_nv12(Source::Camera).unwrap();
    assert_eq!(camera.bytes.as_ptr(), NV.as_ptr());
    assert_eq!(camera.orientation.rotation_deg, 270);
    assert!(camera.orientation.mirror_preview);
    assert!(
        !b.rings
            .pop_nv12(Source::Screen)
            .unwrap()
            .orientation
            .mirror_preview
    );
    assert!(ohos_meet_push_encoded_h264(
        Bytes::from_static(IDR),
        15,
        true
    ));
    assert_eq!(b.rings.pop_encoded_h264(Source::Screen).unwrap().pts_us, 15);
    assert!(b.rings.push_h264(packet(21)));
    assert_eq!(ohos_meet_pop_remote_h264().unwrap().stream_id, 21);
    let samples = [-32, 0, 100];
    assert!(ohos_meet_push_mic_pcm16(&samples));
    let mut out = [0; 3];
    assert_eq!(b.rings.pop_mic_pcm16(&mut out), 3);
    assert_eq!(out, samples);
    assert!(b.rings.push_speaker_pcm16(&samples));
    out.fill(0);
    assert_eq!(ohos_meet_pull_speaker_pcm16(&mut out), 3);
    assert_eq!(out, samples);
    assert!(ohos_meet_on_fold_display_mode_changed(1100, 890, 3, -90));
    assert_eq!(b.state().policy.geometry.posture, FoldPosture::Triple);
    b.end_call();
}

#[test]
fn permission_rejects_unpolled_or_cancelled_id() {
    let b = OhosMediaBackend::isolated();
    b.set_camera_enabled(true).unwrap();
    assert!(!b.report_permission_result("5", true));
    let p = command(&b, "permission");
    b.set_camera_enabled(false).unwrap();
    assert!(!b.report_permission_result(p["id"].as_str().unwrap(), true));
    assert!(!b.rings.push_nv12(nv(1)));
}

#[test]
fn permission_denied_then_retry() {
    let b = IosMediaBackend::isolated();
    b.set_microphone_muted(false).unwrap();
    let p = command(&b, "permission");
    assert!(b.report_permission_result(p["id"].as_str().unwrap(), false));
    assert!(b.state().mic_muted);
    assert!(!b.rings.push_mic_pcm16(&[1]));
    mic(&b);
    assert!(b.rings.push_mic_pcm16(&[1]));
}

#[test]
fn hangup_invalidates_pending_and_flushes_playback() {
    let b = OhosMediaBackend::isolated();
    b.set_screen_share_enabled(true).unwrap();
    let p = command(&b, "permission");
    assert!(b.rings.push_speaker_pcm16(&[30]));
    b.end_call();
    b.start_call();
    assert!(!b.report_permission_result(p["id"].as_str().unwrap(), true));
    assert!(!b.state().screen_on);
    let mut out = [9; 3];
    assert_eq!(b.rings.pull_speaker_pcm16(&mut out), 0);
    assert_eq!(out, [0; 3]);
}

#[test]
fn route_disconnect_falls_back_only_for_selected_device() {
    let b = AndroidMediaBackend::isolated();
    for route in [
        AudioOutputRoute::Earpiece,
        AudioOutputRoute::Speaker,
        AudioOutputRoute::Bluetooth,
    ] {
        b.set_audio_route(route).unwrap();
        assert_eq!(b.state().route, route);
    }
    b.route_disconnected(AudioOutputRoute::Headphones);
    assert_eq!(b.state().route, AudioOutputRoute::Bluetooth);
    b.route_disconnected(AudioOutputRoute::Bluetooth);
    assert_eq!(b.state().route, AudioOutputRoute::Speaker);
    assert_eq!(command(&b, "route")["route"], "speaker");
}

#[test]
fn coalesces_route_flapping() {
    let b = AndroidMediaBackend::isolated();
    for _ in 0..100 {
        b.set_audio_route(AudioOutputRoute::Speaker).unwrap();
        b.set_audio_route(AudioOutputRoute::Bluetooth).unwrap();
    }
    assert_eq!(command(&b, "route")["route"], "bluetooth");
    assert_eq!(b.take_command_json(), "");
}

#[test]
fn flip_flushes_old_frames_and_updates_preview_only() {
    let b = IosMediaBackend::isolated();
    camera(&b);
    assert!(b.rings.push_nv12(nv(1)));
    assert_eq!(b.flip_camera(), Ok(CameraFacing::Back));
    assert_eq!(command(&b, "camera")["facing"], "back");
    assert!(b.rings.pop_nv12(Source::Camera).is_none());
    assert!(b.rings.push_nv12(nv(2)));
    assert!(
        !b.rings
            .pop_nv12(Source::Camera)
            .unwrap()
            .orientation
            .mirror_preview
    );
    assert_eq!(b.flip_camera(), Ok(CameraFacing::Front));
}

#[test]
fn background_audio_blocks_decode_and_resumes_only_camera() {
    let b = IosMediaBackend::isolated();
    camera(&b);
    mic(&b);
    b.set_screen_share_enabled(true).unwrap();
    grant(&b, "screen");
    assert!(b.rings.push_h264(packet(1)));
    b.on_lifecycle(Lifecycle::BackgroundAudio);
    assert!(!b.state().screen_on && !b.state().camera_on);
    assert!(b.rings.pop_remote_h264().is_none());
    assert!(!b.rings.push_h264(packet(1)));
    assert!(b.rings.push_mic_pcm16(&[8]));
    assert_eq!(command(&b, "codec")["decode"], false);
    b.on_lifecycle(Lifecycle::Foreground);
    assert!(!b.state().screen_on && b.state().camera_on);
    assert!(b.rings.push_h264(packet(1)));
}

#[test]
fn manual_disable_while_in_background_wins() {
    let b = IosMediaBackend::isolated();
    camera(&b);
    b.on_lifecycle(Lifecycle::BackgroundAudio);
    b.set_camera_enabled(false).unwrap();
    assert!(b.set_camera_enabled(true).is_err());
    b.on_lifecycle(Lifecycle::Foreground);
    assert!(!b.state().camera_on);
}

#[test]
fn fold_geometry_preserves_queued_frames_and_session() {
    let b = OhosMediaBackend::isolated();
    camera(&b);
    assert!(b.rings.push_nv12(nv(123)));
    let peers: Vec<_> = (0..15).map(|i| i.to_string()).collect();
    for (width, mode, count) in [
        (390, FoldPosture::Folded, 4),
        (780, FoldPosture::Dual, 9),
        (1100, FoldPosture::Triple, 9),
    ] {
        assert!(b.on_geometry(width, 900, mode, 90));
        let p = b.state().policy;
        assert_eq!(p.geometry.aspect_ratio(), width as f32 / 900.);
        let subs = p.subscriptions(&peers, &peers);
        assert_eq!(
            subs.iter()
                .filter(|s| matches!(s, ClientSignalMsg::SetSubscription { enabled: true, .. }))
                .count(),
            count
        );
        if width == 390 {
            assert_eq!(p.budget().layer, VideoQualityLayer::Low);
        }
    }
    assert!(b.state().in_call);
    assert_eq!(b.rings.pop_nv12(Source::Camera).unwrap().pts_us, 123);
    assert!(b.take_command_json().is_empty());
}

#[test]
fn folded_threshold_and_invalid_geometry() {
    let b = OhosMediaBackend::isolated();
    for (w, limit) in [(719, 4), (720, 9)] {
        assert!(ffi::fold(&b, w, 700, 2, -90));
        assert_eq!(b.state().policy.budget().max_tiles, limit);
    }
    assert!(!ffi::fold(&b, 0, 1, 1, 0));
    assert!(!ffi::fold(&b, 1100, 700, 20, 0));
    assert_eq!(b.state().policy.geometry.rotation_deg, 270);
}

#[test]
fn thermal_and_pip_limit_visible_page() {
    let b = AndroidMediaBackend::isolated();
    b.start_call();
    b.on_geometry(1100, 900, FoldPosture::Triple, 0);
    b.on_power(ThermalState::Nominal, true);
    assert_eq!(b.state().policy.budget().max_tiles, 4);
    b.on_power(ThermalState::Serious, false);
    assert_eq!(b.state().policy.budget().max_tiles, 1);
    b.on_power(ThermalState::Critical, false);
    assert!(!b.rings.push_h264(packet(7)));
    b.on_power(ThermalState::Nominal, false);
    b.on_lifecycle(Lifecycle::PictureInPicture);
    assert!(b.rings.push_h264(packet(7)));
    assert_eq!(b.state().policy.budget().max_tiles, 1);
    b.on_lifecycle(Lifecycle::BackgroundAudio);
    assert_eq!(b.state().policy.budget().max_tiles, 0);
}

#[test]
fn normalization_rounds_and_wraps() {
    for (input, expected) in [
        (-91, 270),
        (-1, 0),
        (45, 90),
        (139, 180),
        (315, 0),
        (450, 90),
    ] {
        assert_eq!(normalize_rotation(input), expected);
    }
}
#[test]
fn sensor_compensation_tracks_facing() {
    assert_eq!(
        Orientation::sensor(90, 90, CameraFacing::Front),
        Orientation {
            rotation_deg: 180,
            mirror_preview: true
        }
    );
    assert_eq!(
        Orientation::sensor(90, 90, CameraFacing::Back),
        Orientation {
            rotation_deg: 0,
            mirror_preview: false
        }
    );
}
#[test]
fn rotate_90_preserves_uv_pairs() {
    assert_eq!(
        rotate_nv12(NV, 4, 2, 90).unwrap(),
        [4, 0, 5, 1, 6, 2, 7, 3, 10, 11, 20, 21]
    );
}
#[test]
fn rotate_270_preserves_uv_pairs() {
    assert_eq!(
        rotate_nv12(NV, 4, 2, 270).unwrap(),
        [3, 7, 2, 6, 1, 5, 0, 4, 20, 21, 10, 11]
    );
}
#[test]
fn rotate_180_and_round_trip() {
    assert_eq!(
        rotate_nv12(NV, 4, 2, 180).unwrap(),
        [7, 6, 5, 4, 3, 2, 1, 0, 20, 21, 10, 11]
    );
    assert_eq!(
        rotate_nv12(&rotate_nv12(NV, 4, 2, 90).unwrap(), 2, 4, -90).unwrap(),
        NV
    );
}
#[test]
fn malformed_nv12_is_rejected() {
    for (w, h) in [(0, 2), (u32::MAX, 2), (3, 2), (2, 2), (4, 3)] {
        assert!(rotate_nv12(NV, w, h, 90).is_none());
    }
    let b = AndroidMediaBackend::isolated();
    camera(&b);
    let mut frame = nv(0);
    frame.bytes.truncate(6);
    assert!(!b.rings.push_nv12(frame));
}
#[test]
fn camera_overflow_drops_oldest_without_copy() {
    let b = OhosMediaBackend::isolated();
    camera(&b);
    for n in 0..5 {
        assert!(b.rings.push_nv12(nv(n)));
    }
    let f = b.rings.pop_nv12(Source::Camera).unwrap();
    assert_eq!(f.pts_us, 3);
    assert_eq!(f.planes(), NV.split_at(8));
    assert_eq!(f.bytes.as_ptr(), NV.as_ptr());
    assert_eq!(b.rings.pop_nv12(Source::Camera).unwrap().pts_us, 4);
}
#[test]
fn rejects_avcc_and_invalid_nal_headers() {
    for bytes in [
        &[0, 0, 0, 2, 0x65, 3][..],
        &[0, 0, 1],
        &[0, 0, 1, 0xff],
        &[0, 0, 1, 0],
    ] {
        assert!(!H264Packet {
            bytes: Bytes::copy_from_slice(bytes),
            ..packet(1)
        }
        .valid());
    }
    assert!(H264Packet {
        bytes: Bytes::from_static(&[0, 0, 1, 0x67]),
        ..packet(1)
    }
    .valid());
}
#[test]
fn decoder_backpressure_and_remote_nv12() {
    let b = AndroidMediaBackend::isolated();
    b.start_call();
    for n in 1..=32 {
        assert!(b.rings.push_h264(packet(n)));
    }
    assert!(!b.rings.push_h264(packet(33)));
    let stream = b.rings.pop_remote_h264().unwrap().stream_id;
    assert_eq!(stream, 1);
    assert!(b.rings.push_nv12(ring::Nv12Frame {
        stream_id: stream,
        ..nv(1)
    }));
    assert_eq!(b.rings.pop_decoded_nv12().unwrap().stream_id, 1);
}
#[test]
fn pcm_mute_discards_samples_and_underrun_is_silence() {
    let b = IosMediaBackend::isolated();
    mic(&b);
    assert!(b.rings.push_mic_pcm16(&[9, 10]));
    b.set_microphone_muted(true).unwrap();
    assert!(!b.rings.push_mic_pcm16(&[9]));
    let mut out = [1; 3];
    assert_eq!(b.rings.pop_mic_pcm16(&mut out), 0);
    assert_eq!(out, [0; 3]);
    b.rings.push_speaker_pcm16(&[-800, 21]);
    assert_eq!(b.rings.pull_speaker_pcm16(&mut out), 2);
    assert_eq!(out, [-800, 21, 0]);
}
#[test]
fn pcm_latency_is_bounded_and_periods_can_differ() {
    let b = AndroidMediaBackend::isolated();
    mic(&b);
    assert!(b.rings.push_mic_pcm16(&[4; 4800]));
    assert!(b.rings.push_mic_pcm16(&[5; 480]));
    let mut out = [0; 4500];
    assert_eq!(b.rings.pop_mic_pcm16(&mut out), 4500);
    assert_eq!(out[4319], 4);
    assert_eq!(out[4320], 5);
    assert_eq!(b.rings.pop_mic_pcm16(&mut out), 300);
}
#[test]
fn simultaneous_native_producer_and_rtc_consumer() {
    let b = OhosMediaBackend::isolated();
    mic(&b);
    let producer = b.clone();
    let handle = std::thread::spawn(move || {
        for i in 0..4000 {
            assert!(producer.rings.push_mic_pcm16(&[i]));
        }
    });
    let mut samples = Vec::new();
    while !handle.is_finished() {
        let mut buf = [0; 113];
        let n = b.rings.pop_mic_pcm16(&mut buf);
        samples.extend_from_slice(&buf[..n]);
        std::thread::yield_now();
    }
    handle.join().unwrap();
    let mut buf = [0; 4000];
    let n = b.rings.pop_mic_pcm16(&mut buf);
    samples.extend_from_slice(&buf[..n]);
    assert_eq!(samples, (0..4000).collect::<Vec<_>>());
}

#[test]
fn ios_c_abi_poll_camera_and_retained_frame() {
    use ios::*;
    let b = IosMediaBackend::new();
    b.set_camera_enabled(true).unwrap();
    static RELEASES: AtomicUsize = AtomicUsize::new(0);
    unsafe extern "C" fn release(_: *mut std::ffi::c_void) {
        RELEASES.fetch_add(1, Ordering::SeqCst);
    }
    // SAFETY: all input slices are static, outputs exclusively owned.
    unsafe {
        loop {
            let n = hagency_ios_meet_pull_command_json(std::ptr::null_mut(), 0);
            assert!(n > 1);
            let mut out = vec![0; n];
            assert_eq!(
                hagency_ios_meet_pull_command_json(out.as_mut_ptr(), n - 1),
                n
            );
            assert_eq!(hagency_ios_meet_pull_command_json(out.as_mut_ptr(), n), n);
            assert_eq!(out.pop(), Some(0));
            let v: Value = serde_json::from_slice(&out).unwrap();
            if v["type"] == "permission" {
                assert!(hagency_ios_meet_report_permission_result(
                    v["id"].as_str().unwrap().parse().unwrap(),
                    true
                ));
                break;
            }
        }
        assert!(hagency_ios_meet_push_camera_nv12(
            NV.as_ptr(),
            NV.len(),
            4,
            2,
            90,
            180
        ));
        assert_eq!(b.rings.pop_nv12(Source::Camera).unwrap().bytes.as_ref(), NV);
        assert!(hagency_ios_meet_transfer_nv12(
            NV.as_ptr(),
            NV.len(),
            4,
            2,
            91,
            90,
            false,
            0,
            std::ptr::null_mut(),
            release
        ));
        let frame = b.rings.pop_nv12(Source::Camera).unwrap();
        assert_eq!(frame.bytes.as_ptr(), NV.as_ptr());
        let retain = frame.clone();
        drop(frame);
        assert_eq!(RELEASES.load(Ordering::SeqCst), 0);
        drop(retain);
        assert_eq!(RELEASES.load(Ordering::SeqCst), 1);
        assert!(!hagency_ios_meet_transfer_nv12(
            std::ptr::null(),
            0,
            4,
            2,
            0,
            0,
            false,
            0,
            std::ptr::null_mut(),
            release
        ));
        assert_eq!(RELEASES.load(Ordering::SeqCst), 2);
        assert!(hagency_ios_meet_push_h264_annexb(
            IDR.as_ptr(),
            IDR.len(),
            92,
            false
        ));
        assert_eq!(
            b.rings
                .pop_encoded_h264(Source::Camera)
                .unwrap()
                .bytes
                .as_ref(),
            IDR
        );
        b.set_screen_share_enabled(true).unwrap();
        grant(&b, "screen");
        assert!(hagency_ios_meet_push_screen_nv12(
            NV.as_ptr(),
            NV.len(),
            4,
            2,
            123,
            90
        ));
        assert_eq!(b.rings.pop_nv12(Source::Screen).unwrap().pts_us, 123);
    }
    b.end_call();
}

#[test]
fn android_c_abi_audio_video_and_pip() {
    use android::*;
    let b = AndroidMediaBackend::new();
    camera(&b);
    mic(&b);
    // SAFETY: local arrays satisfy declared sizes and alignment.
    unsafe {
        assert!(!hagency_android_meet_push_mic_pcm16(std::ptr::null(), 3));
        let samples = [1, -2, 3];
        assert!(hagency_android_meet_push_mic_pcm16(samples.as_ptr(), 3));
        let mut out = [0; 3];
        assert_eq!(b.rings.pop_mic_pcm16(&mut out), 3);
        assert_eq!(out, samples);
        assert!(b.rings.push_speaker_pcm16(&samples));
        out.fill(0);
        assert_eq!(
            hagency_android_meet_pull_speaker_pcm16(out.as_mut_ptr(), 3),
            3
        );
        assert_eq!(out, samples);
        assert!(hagency_android_meet_push_camera_nv12(
            NV.as_ptr(),
            NV.len(),
            4,
            2,
            120,
            90
        ));
        assert_eq!(b.rings.pop_nv12(Source::Camera).unwrap().pts_us, 120);
        assert!(hagency_android_meet_push_h264_annexb(
            IDR.as_ptr(),
            IDR.len(),
            45,
            false
        ));
        assert_eq!(b.rings.pop_encoded_h264(Source::Camera).unwrap().pts_us, 45);
        assert!(b.rings.push_h264(packet(2)));
        let mut bytes = vec![0; MAX_H264];
        let mut meta = [0u64; 3];
        assert_eq!(
            hagency_android_meet_pop_remote_h264(bytes.as_mut_ptr(), 1, meta.as_mut_ptr()),
            0
        );
        assert_eq!(
            hagency_android_meet_pop_remote_h264(
                bytes.as_mut_ptr(),
                bytes.len(),
                meta.as_mut_ptr()
            ),
            IDR.len()
        );
        assert_eq!(meta, [2, 9001, 0]);
        assert_eq!(&bytes[..IDR.len()], IDR);
    }
    assert!(hagency_android_meet_on_lifecycle(1));
    assert_eq!(b.state().policy.lifecycle, Lifecycle::PictureInPicture);
    assert!(!hagency_android_meet_on_lifecycle(9));
    b.end_call();
}

#[test]
fn native_stop_revokes_current_capture_only() {
    let b = AndroidMediaBackend::isolated();
    b.set_camera_enabled(true).unwrap();
    let p = command(&b, "permission");
    assert!(b.report_permission_result(p["id"].as_str().unwrap(), true));
    let first = command(&b, "camera");
    b.flip_camera().unwrap();
    let second = command(&b, "camera");
    assert!(!b.report_capture_stopped(first["id"].as_str().unwrap()));
    assert!(b.rings.push_nv12(nv(1)));
    assert!(b.report_capture_stopped(second["id"].as_str().unwrap()));
    assert!(!b.state().camera_on);
    assert!(b.rings.pop_nv12(Source::Camera).is_none());
    assert!(!b.rings.push_nv12(nv(2)));
}

#[test]
fn rapid_restart_keeps_native_stop_before_next_permission() {
    let b = IosMediaBackend::isolated();
    mic(&b);
    b.set_microphone_muted(true).unwrap();
    b.set_microphone_muted(false).unwrap();
    assert_eq!(command(&b, "microphone")["enabled"], false);
    grant(&b, "microphone");
    assert!(!b.state().mic_muted);
}
