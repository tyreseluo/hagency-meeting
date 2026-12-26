# Mobile media bridge

This crate owns the Rust end of one hardware call per process. `MobileMediaAdapter::new()` is const and selects the matching process-wide backend. `IosMediaBackend::new()`, `AndroidMediaBackend::new()` and `OhosMediaBackend::new()` share their target’s callback state. Use `isolated()` for tests without native callbacks.

## App integration

Link this crate into the app and retain the exported symbols in its binary or shared library. The platform host must execute the device commands on the appropriate OS threads, provide permission dialogs and entitlements, and deliver samples. Building the Rust library alone does not open devices or install an app background service.

1. Call `backend.start_call()` on join, including receive-only calls. The first capture or route request also starts the session. Call `end_call()` on leave and drain the stop commands. Stop old callback producers before attaching another session.
2. Use one serialized UI poller per process. Drain until the returned string is empty. Commands contain a decimal string `id` and a `type`. Repeated unpolled changes to the same device coalesce.
3. For `permission`, ask for the specified `permission` (`camera`, `microphone`, or `screen`). Report the ID and Boolean result exactly once, including cancellation. Only start hardware after receiving its separate enable command. Discard authorization if Rust rejects the ID. On start failure, revocation or system stop, report the **enable command ID** to `report_capture_stopped`.
4. Handle `audio` (`mode`, `processing`, mono 48 kHz), `route`, `codec` (`decode` can change independently), `camera` (`facing`), `microphone`, `screen` and `background` commands. Honor `enabled:false` on shutdown. Treat audio processing flags as requests subject to device support. Never start the microphone solely because playback is enabled.
5. Forward `on_lifecycle` with 0 for foreground, 1 for PiP and 2 for background audio. Report battery saver and thermal state (0 nominal, 1 serious, 2 critical) via `on_power`. Send window size in logical points, posture (0 flat, 1 folded, 2 dual, 3 triple) and rotation degrees via `on_fold_display_mode_changed`. After these changes or a page change, send the messages produced by `backend.state().policy.subscriptions(all_peers, visible_page)` to the SFU.

| Host | Poller and callback surface | Native command targets |
| --- | --- | --- |
| iOS | `hagency_ios_meet_*` in [the C header](include/hagency_meet.h) | AVCaptureSession, ReplayKit RPScreenRecorder, VideoToolbox, AVAudioSession PlayAndRecord/VoiceChat and VoiceProcessingIO |
| Android | `hagency_android_meet_*` or static JNI methods of `org.hagency.hagency.MeetBridge` in [jni.rs](src/android/jni.rs) | Camera2, MediaProjection foreground service, AMediaCodec, AAudio/AudioRecord voice communication, AudioManager |
| OpenHarmony | `hagency_ohos_meet_*` or [N-API](src/ohos.rs) on the app library | CameraKit/OH_Camera, OH_AVScreenCapture, OH_AVCodec, OHAudio and continuous background tasks |

C callers use `pull_command_json(out, cap)`. Zero means empty. The required length includes NUL. A null pointer or short buffer leaves the command queued. JNI callers use `pullCommandJson()`, then `reportPermissionResult(long id, boolean granted)`. For ArkTS, poll `native.ohosMeetTakeCommandJson?.() ?? ''` and report `native.ohosMeetReportPermissionResult?.(id, granted)`. Keep a busy flag across permission dialogs. No media bytes cross the JSON path.

## Buffers and RTC

- NV12 uses tightly packed Y then interleaved UV, even dimensions, monotonic microseconds and clockwise rotation metadata. Repack padded or planar hardware buffers first. Mirror front-camera preview only. `push_*_nv12` copies borrowed buffers. `transfer_nv12` accepts an immutable retained mapping and calls its non-null release function once on any thread, even on rejection. Release must not reenter the control API. Rust queues move `Bytes` handles and evict old preview frames.
- The native encoder takes local samples and returns H.264 access units with SPS/PPS before IDR. Use `push_h264_annexb` or `push_h264_avcc` for four-byte length prefixes. RTC consumes `rings.pop_encoded_h264(source)` and queues incoming access units with `rings.push_h264`. Stream ID 0 means local, nonzero identifies each remote decoder. A full encoded queue rejects the new access unit so the sender can request a keyframe. Use a reusable C output buffer of at least `HAGENCY_MEET_MAX_H264` bytes for `pop_remote_h264`. The three metadata values are stream ID, timestamp and screen flag. Send decoded output back via `push_decoded_nv12` for `rings.pop_decoded_nv12()`.
- PCM is signed mono 48 kHz, up to 4,800 samples per hardware callback. RTC reads `rings.pop_mic_pcm16` and writes `rings.push_speaker_pcm16`. Underflow fills the rest with silence. The sample rings retain at most 100 ms. Use a single audio producer in each direction.
- On Android and OpenHarmony initialize the signaling client's rustls root store with `roots.add_parsable_certificates(hagency_rtc_mobile::tls::webpki_root_certs())`. This crate supplies the DER bundle. Creating the signaling connection remains the RTC client's responsibility.

## Verification

Run `CARGO_INCREMENTAL=0 cargo test -p hagency-rtc-mobile`. Host tests simulate callbacks and check ownership, permission races and subscription changes. Build the library for `aarch64-apple-ios`, `aarch64-linux-android` and `aarch64-unknown-linux-ohos`. Device acceptance also requires a linked app, permission grant/revocation, real encoder and decoder output, Bluetooth unplug, background audio and projection stop on each system.
