#ifndef HAGENCY_MEET_H
#define HAGENCY_MEET_H
#include <stdint.h>
#include <stdbool.h>
#include <stddef.h>

#ifdef __cplusplus
extern "C" {
#endif

#define HAGENCY_MEET_MAX_H264 (4 * 1024 * 1024)
typedef void (*HagencyRelease)(void *context);

/* Only the target's prefix is exported. Input memory is borrowed for the
   call except transfer_nv12, which takes ownership even on rejection.
   Output buffers must be initialized, writable, aligned and non-overlapping.
   Video uses packed NV12, clockwise degrees and monotonic microseconds.
   PCM lengths count mono signed samples, not bytes. */
#define HAGENCY_MEET_DECLARE(prefix) \
size_t prefix##_pull_command_json(uint8_t *out, size_t cap); \
bool prefix##_report_permission_result(uint64_t id, bool granted); \
bool prefix##_report_capture_stopped(uint64_t id); \
bool prefix##_push_camera_nv12(const uint8_t *data, size_t n, uint32_t w, uint32_t h, uint64_t pts, int32_t deg); \
bool prefix##_push_screen_nv12(const uint8_t *data, size_t n, uint32_t w, uint32_t h, uint64_t pts, int32_t deg); \
bool prefix##_push_decoded_nv12(const uint8_t *data, size_t n, uint32_t w, uint32_t h, uint64_t pts, int32_t deg, bool screen, uint32_t stream); \
bool prefix##_transfer_nv12(const uint8_t *data, size_t n, uint32_t w, uint32_t h, uint64_t pts, int32_t deg, bool screen, uint32_t stream, void *context, HagencyRelease release); \
bool prefix##_push_h264_annexb(const uint8_t *data, size_t n, uint64_t pts, bool screen); \
bool prefix##_push_h264_avcc(const uint8_t *data, size_t n, uint64_t pts, bool screen); \
size_t prefix##_pop_remote_h264(uint8_t *out, size_t cap, uint64_t meta[3]); \
bool prefix##_push_mic_pcm16(const int16_t *samples, size_t n); \
size_t prefix##_pull_speaker_pcm16(int16_t *out, size_t n); \
bool prefix##_on_lifecycle(uint32_t state); \
bool prefix##_on_power(uint32_t state, bool saver); \
void prefix##_on_route_disconnected(bool bluetooth); \
bool prefix##_on_fold_display_mode_changed(uint32_t width_pt, uint32_t height_pt, uint32_t posture, int32_t degrees)

HAGENCY_MEET_DECLARE(hagency_ios_meet);
HAGENCY_MEET_DECLARE(hagency_android_meet);
HAGENCY_MEET_DECLARE(hagency_ohos_meet);
#undef HAGENCY_MEET_DECLARE

#ifdef __cplusplus
}
#endif
#endif
