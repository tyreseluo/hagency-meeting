//! Direct video buffers start at byte zero (pass a sliced buffer for offsets).
//! Audio is copied with region calls, never pinned across the Rust call.
use super::*;
use crate::ring::{MAX_H264, MAX_NV12, SAMPLE_RATE};
use ::jni::{
    objects::{JByteBuffer, JClass, JLongArray, JShortArray},
    sys::{jboolean, jbyteArray, jint, jlong, jstring},
    JNIEnv,
};
use std::ptr::null_mut;

#[no_mangle]
pub extern "system" fn Java_org_hagency_hagency_MeetBridge_pullCommandJson(
    env: JNIEnv,
    _class: JClass,
) -> jstring {
    env.new_string(shared().take_command_json())
        .map_or(null_mut(), |s| s.into_raw())
}

#[no_mangle]
pub extern "system" fn Java_org_hagency_hagency_MeetBridge_reportPermissionResult(
    _env: JNIEnv,
    _class: JClass,
    id: jlong,
    granted: jboolean,
) -> jboolean {
    hagency_android_meet_report_permission_result(id as u64, granted != 0) as jboolean
}

fn direct(env: &JNIEnv, buf: &JByteBuffer, n: jint, max: usize) -> Option<*mut u8> {
    if buf.is_null()
        || n <= 0
        || n as usize > max
        || env.get_direct_buffer_capacity(buf).ok()? < n as usize
    {
        return None;
    }
    env.get_direct_buffer_address(buf).ok()
}

macro_rules! nv12 {
    ($name:ident,$callback:ident) => {
        #[no_mangle]
        pub extern "system" fn $name(
            env: JNIEnv,
            _class: JClass,
            buf: JByteBuffer,
            n: jint,
            w: jint,
            h: jint,
            pts: jlong,
            deg: jint,
        ) -> jboolean {
            let Some(p) = direct(&env, &buf, n, MAX_NV12) else {
                return 0;
            };
            if pts < 0 {
                return 0;
            }
            // SAFETY: the direct buffer is kept live by the JNI local ref. The
            // host must not mutate it until this synchronous copy completes.
            unsafe { $callback(p, n as usize, w as u32, h as u32, pts as u64, deg) as jboolean }
        }
    };
}
nv12!(
    Java_org_hagency_hagency_MeetBridge_pushCameraNv12,
    hagency_android_meet_push_camera_nv12
);
nv12!(
    Java_org_hagency_hagency_MeetBridge_pushScreenNv12,
    hagency_android_meet_push_screen_nv12
);

#[no_mangle]
pub extern "system" fn Java_org_hagency_hagency_MeetBridge_pushH264AnnexB(
    env: JNIEnv,
    _class: JClass,
    buf: JByteBuffer,
    n: jint,
    pts: jlong,
    screen: jboolean,
) -> jboolean {
    let Some(p) = direct(&env, &buf, n, MAX_H264) else {
        return 0;
    };
    if pts < 0 {
        return 0;
    }
    // SAFETY: same direct-buffer contract as pushCameraNv12.
    unsafe {
        hagency_android_meet_push_h264_annexb(p, n as usize, pts as u64, screen != 0) as jboolean
    }
}

#[no_mangle]
pub extern "system" fn Java_org_hagency_hagency_MeetBridge_popRemoteH264(
    env: JNIEnv,
    _class: JClass,
    meta: JLongArray,
) -> jbyteArray {
    if meta.is_null() || env.get_array_length(&meta).unwrap_or(0) < 3 {
        return null_mut();
    }
    let Some(p) = shared().rings.pop_remote_h264() else {
        return null_mut();
    };
    if env
        .set_long_array_region(
            &meta,
            0,
            &[p.stream_id.into(), p.pts_us as i64, p.source as i64],
        )
        .is_err()
    {
        return null_mut();
    }
    env.byte_array_from_slice(&p.bytes)
        .map_or(null_mut(), |a| a.into_raw())
}

#[no_mangle]
pub extern "system" fn Java_org_hagency_hagency_MeetBridge_pushMicPcm16(
    env: JNIEnv,
    _class: JClass,
    samples: JShortArray,
    n: jint,
) -> jboolean {
    let mut buf = [0i16; SAMPLE_RATE / 10];
    let Some(block) = buf.get_mut(..n as usize) else {
        return 0;
    };
    (!samples.is_null()
        && env.get_short_array_region(&samples, 0, block).is_ok()
        && shared().rings.push_mic_pcm16(block)) as jboolean
}

#[no_mangle]
pub extern "system" fn Java_org_hagency_hagency_MeetBridge_pullSpeakerPcm16(
    env: JNIEnv,
    _class: JClass,
    samples: JShortArray,
    n: jint,
) -> jint {
    let mut buf = [0i16; SAMPLE_RATE / 10];
    let Some(block) = buf.get_mut(..n as usize) else {
        return 0;
    };
    if samples.is_null() || env.get_array_length(&samples).unwrap_or(0) < n {
        return 0;
    }
    let count = shared().rings.pull_speaker_pcm16(block);
    if env.set_short_array_region(&samples, 0, block).is_err() {
        return 0;
    }
    count as jint
}

#[no_mangle]
pub extern "system" fn Java_org_hagency_hagency_MeetBridge_onLifecycle(
    _env: JNIEnv,
    _class: JClass,
    state: jint,
) -> jboolean {
    hagency_android_meet_on_lifecycle(state as u32) as jboolean
}

#[no_mangle]
pub extern "system" fn Java_org_hagency_hagency_MeetBridge_onRouteDisconnected(
    _env: JNIEnv,
    _class: JClass,
    bluetooth: jboolean,
) {
    hagency_android_meet_on_route_disconnected(bluetooth != 0);
}

#[no_mangle]
pub extern "system" fn Java_org_hagency_hagency_MeetBridge_onFoldDisplayModeChanged(
    _env: JNIEnv,
    _class: JClass,
    w: jint,
    h: jint,
    mode: jint,
    deg: jint,
) -> jboolean {
    (w > 0
        && h > 0
        && hagency_android_meet_on_fold_display_mode_changed(w as u32, h as u32, mode as u32, deg))
        as jboolean
}

#[no_mangle]
pub extern "system" fn Java_org_hagency_hagency_MeetBridge_reportCaptureStopped(
    _env: JNIEnv,
    _class: JClass,
    id: jlong,
) -> jboolean {
    hagency_android_meet_report_capture_stopped(id as u64) as jboolean
}

#[no_mangle]
pub extern "system" fn Java_org_hagency_hagency_MeetBridge_onPower(
    _env: JNIEnv,
    _class: JClass,
    state: jint,
    saver: jboolean,
) -> jboolean {
    hagency_android_meet_on_power(state as u32, saver != 0) as jboolean
}
