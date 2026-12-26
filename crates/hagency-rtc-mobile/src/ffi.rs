//! Native C callbacks. Pointers borrowed from the caller are never retained
//! unless the explicit ownership-transfer entry point is used.
use crate::ring::{Bytes, H264Packet, Nv12Frame, Source, MAX_H264, MAX_NV12, SAMPLE_RATE};
use crate::rotation::{normalize_rotation, FoldPosture, Lifecycle, Orientation, ThermalState};
use crate::{AudioOutputRoute, MobileBackend};
use std::ffi::c_void;

pub(crate) fn source(screen: bool) -> Source {
    if screen {
        Source::Screen
    } else {
        Source::Camera
    }
}
pub(crate) fn frame(
    bytes: Bytes,
    width: u32,
    height: u32,
    pts_us: u64,
    degrees: i32,
    screen: bool,
    stream_id: u32,
) -> Nv12Frame {
    Nv12Frame {
        bytes,
        width,
        height,
        pts_us,
        source: source(screen),
        stream_id,
        orientation: Orientation {
            rotation_deg: normalize_rotation(degrees),
            mirror_preview: false,
        },
    }
}

pub(crate) fn fold(b: &MobileBackend, width: u32, height: u32, posture: u32, degrees: i32) -> bool {
    let posture = match posture {
        0 => FoldPosture::Flat,
        1 => FoldPosture::Folded,
        2 => FoldPosture::Dual,
        3 => FoldPosture::Triple,
        _ => return false,
    };
    b.on_geometry(width, height, posture, degrees)
}

pub(crate) fn lifecycle(b: &MobileBackend, state: u32) -> bool {
    b.on_lifecycle(match state {
        0 => Lifecycle::Foreground,
        1 => Lifecycle::PictureInPicture,
        2 => Lifecycle::BackgroundAudio,
        _ => return false,
    });
    true
}

pub(crate) fn power(b: &MobileBackend, state: u32, saver: bool) -> bool {
    let thermal = match state {
        0 => ThermalState::Nominal,
        1 => ThermalState::Serious,
        2 => ThermalState::Critical,
        _ => return false,
    };
    b.on_power(thermal, saver);
    true
}

pub(crate) fn disconnect(b: &MobileBackend, bluetooth: bool) {
    b.route_disconnected(if bluetooth {
        AudioOutputRoute::Bluetooth
    } else {
        AudioOutputRoute::Headphones
    });
}

unsafe fn input<'a, T>(p: *const T, n: usize, max: usize) -> Option<&'a [T]> {
    if p.is_null() || !p.is_aligned() || n == 0 || n > max {
        return None;
    }
    // SAFETY: all callers require initialized, readable, immutable native storage.
    Some(unsafe { std::slice::from_raw_parts(p, n) })
}

unsafe fn output<'a, T>(p: *mut T, n: usize, max: usize) -> Option<&'a mut [T]> {
    if p.is_null() || !p.is_aligned() || n == 0 || n > max {
        return None;
    }
    // SAFETY: the caller provides exclusive initialized storage for this call.
    Some(unsafe { std::slice::from_raw_parts_mut(p, n) })
}

struct Mapping {
    ptr: *const u8,
    len: usize,
    context: *mut c_void,
    release: unsafe extern "C" fn(*mut c_void),
}
// SAFETY: the transfer contract guarantees immutable mapping and thread-safe
// release, including when a frame is dropped on another thread.
unsafe impl Send for Mapping {}
impl AsRef<[u8]> for Mapping {
    fn as_ref(&self) -> &[u8] {
        // SAFETY: release runs in Drop, after the last borrow ends.
        unsafe { std::slice::from_raw_parts(self.ptr, self.len) }
    }
}
impl Drop for Mapping {
    fn drop(&mut self) {
        // SAFETY: exactly one Mapping owns the release callback.
        unsafe { (self.release)(self.context) }
    }
}

macro_rules! bridge {
    ($platform:ident, $target:meta) => {
        use crate::$platform::shared;
        paste::paste! {
            /// # Safety
            /// Supply an exclusive initialized buffer of cap bytes or NULL to query size.
            #[cfg_attr(any($target,test),no_mangle)]
            pub unsafe extern "C" fn [<hagency_ $platform _meet_pull_command_json>](out:*mut u8,cap:usize) -> usize {
                let out = unsafe { output(out,cap.min(64*1024),64*1024) }.unwrap_or_default();
                shared().copy_command(out)
            }

            #[cfg_attr(any($target,test),no_mangle)]
            pub extern "C" fn [<hagency_ $platform _meet_report_permission_result>](id:u64, granted:bool) -> bool {
                shared().report_permission_result(&id.to_string(),granted)
            }

            #[cfg_attr(any($target,test),no_mangle)]
            pub extern "C" fn [<hagency_ $platform _meet_report_capture_stopped>](id:u64) -> bool {
                shared().report_capture_stopped(&id.to_string())
            }

            #[cfg_attr(any($target,test),no_mangle)]
            pub extern "C" fn [<hagency_ $platform _meet_on_power>](state:u32,saver:bool) -> bool {
                power(shared(),state,saver)
            }

            /// # Safety
            /// data must remain readable and immutable for n bytes during the call.
            #[cfg_attr(any($target,test),no_mangle)]
            pub unsafe extern "C" fn [<hagency_ $platform _meet_push_camera_nv12>](data:*const u8,n:usize,w:u32,h:u32,pts:u64,deg:i32) -> bool {
                unsafe { [<hagency_ $platform _meet_push_decoded_nv12>](data,n,w,h,pts,deg,false,0) }
            }

            /// # Safety
            /// data must remain readable and immutable for n bytes during the call.
            #[cfg_attr(any($target,test),no_mangle)]
            pub unsafe extern "C" fn [<hagency_ $platform _meet_push_screen_nv12>](data:*const u8,n:usize,w:u32,h:u32,pts:u64,deg:i32) -> bool {
                unsafe { [<hagency_ $platform _meet_push_decoded_nv12>](data,n,w,h,pts,deg,true,0) }
            }

            /// # Safety
            /// data must remain readable and immutable for n bytes during the call.
            #[cfg_attr(any($target,test),no_mangle)]
            pub unsafe extern "C" fn [<hagency_ $platform _meet_push_decoded_nv12>](data:*const u8,n:usize,w:u32,h:u32,pts:u64,deg:i32,screen:bool,stream:u32) -> bool {
                let Some(data) = (unsafe { input(data,n,MAX_NV12) }) else { return false; };
                shared().rings.push_nv12(frame(Bytes::copy_from_slice(data),w,h,pts,deg,screen,stream))
            }

            /// # Safety
            /// Transfer a read-only contiguous mapping valid until release(context).
            /// release must be thread-safe and callable exactly once, even on failure.
            #[cfg_attr(any($target,test),no_mangle)]
            pub unsafe extern "C" fn [<hagency_ $platform _meet_transfer_nv12>](data:*const u8,n:usize,w:u32,h:u32,pts:u64,deg:i32,screen:bool,stream:u32,context:*mut c_void,release:unsafe extern "C" fn(*mut c_void)) -> bool {
                let Some(data) = (unsafe { input(data,n,MAX_NV12) }) else {
                    unsafe { release(context) };
                    return false;
                };
                let bytes = Bytes::from_owner(Mapping { ptr:data.as_ptr(),len:data.len(),context,release });
                shared().rings.push_nv12(frame(bytes,w,h,pts,deg,screen,stream))
            }

            /// # Safety
            /// data must remain readable and immutable for n bytes during the call.
            #[cfg_attr(any($target,test),no_mangle)]
            pub unsafe extern "C" fn [<hagency_ $platform _meet_push_h264_annexb>](data:*const u8,n:usize,pts:u64,screen:bool) -> bool {
                let Some(data) = (unsafe { input(data,n,MAX_H264) }) else { return false; };
                shared().rings.push_h264(H264Packet { bytes:Bytes::copy_from_slice(data),pts_us:pts,source:source(screen),stream_id:0 })
            }

            /// # Safety
            /// data must remain readable and immutable for n bytes during the call.
            #[cfg_attr(any($target,test),no_mangle)]
            pub unsafe extern "C" fn [<hagency_ $platform _meet_push_h264_avcc>](data:*const u8,n:usize,pts:u64,screen:bool) -> bool {
                let Some(data) = (unsafe { input(data,n,MAX_H264) }) else { return false; };
                let mut sample = data.to_vec();
                if !crate::codec::avcc_to_annex_b(&mut sample) { return false; }
                shared().rings.push_h264(H264Packet { bytes:sample.into(),pts_us:pts,source:source(screen),stream_id:0 })
            }

            /// # Safety
            /// Supply exclusive initialized buffers of cap bytes and 3 u64s.
            /// meta = [stream_id, pts_us, is_screen]. Capacity must be >= MAX_H264.
            #[cfg_attr(any($target,test),no_mangle)]
            pub unsafe extern "C" fn [<hagency_ $platform _meet_pop_remote_h264>](out:*mut u8,cap:usize,meta:*mut u64) -> usize {
                if cap < MAX_H264 { return 0; }
                let Some(out) = (unsafe { output(out,MAX_H264,MAX_H264) }) else { return 0; };
                let Some(meta) = (unsafe { output(meta,3,3) }) else { return 0; };
                let Some(packet) = shared().rings.pop_remote_h264() else { return 0; };
                meta.copy_from_slice(&[packet.stream_id.into(),packet.pts_us,packet.source as u64]);
                out[..packet.bytes.len()].copy_from_slice(&packet.bytes);
                packet.bytes.len()
            }

            /// # Safety
            /// data must remain readable and immutable for n mono i16 samples.
            #[cfg_attr(any($target,test),no_mangle)]
            pub unsafe extern "C" fn [<hagency_ $platform _meet_push_mic_pcm16>](data:*const i16,n:usize) -> bool {
                unsafe { input(data,n,SAMPLE_RATE/10) }.is_some_and(|s| shared().rings.push_mic_pcm16(s))
            }

            /// # Safety
            /// Supply exclusive initialized storage for n mono i16 samples.
            #[cfg_attr(any($target,test),no_mangle)]
            pub unsafe extern "C" fn [<hagency_ $platform _meet_pull_speaker_pcm16>](out:*mut i16,n:usize) -> usize {
                unsafe { output(out,n,SAMPLE_RATE) }.map_or(0,|s|shared().rings.pull_speaker_pcm16(s))
            }

            #[cfg_attr(any($target,test),no_mangle)]
            pub extern "C" fn [<hagency_ $platform _meet_on_lifecycle>](state:u32) -> bool { lifecycle(shared(),state) }
            #[cfg_attr(any($target,test),no_mangle)]
            pub extern "C" fn [<hagency_ $platform _meet_on_route_disconnected>](bluetooth:bool) { disconnect(shared(),bluetooth) }
            #[cfg_attr(any($target,test),no_mangle)]
            pub extern "C" fn [<hagency_ $platform _meet_on_fold_display_mode_changed>](w:u32,h:u32,posture:u32,deg:i32) -> bool {
                fold(shared(),w,h,posture,deg)
            }
        }
    };
}
pub mod ios {
    use super::*;
    bridge!(ios, target_os = "ios");
}
pub mod android {
    use super::*;
    bridge!(android, target_os = "android");
}
pub mod ohos {
    use super::*;
    bridge!(ohos, target_env = "ohos");
}
