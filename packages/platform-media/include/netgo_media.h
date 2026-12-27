#pragma once
#include <stddef.h>
#include <stdint.h>
#ifdef __cplusplus
extern "C" {
#endif
typedef void (*ng_media_frame)(void *, uint32_t width, uint32_t height, uint32_t stride,
                               const uint8_t *, size_t, uint32_t format);
/* format 0=RGBA, 1=BGRA. Buffers are borrowed only until callback return. */
void *ng_media_create(void);
void ng_media_destroy(void *);
int32_t ng_media_prepare_host(void *, uint32_t, int32_t (*)(void *), void *, uint32_t *);
int32_t ng_media_viewer_open(void *, uint32_t, uint32_t, uint32_t, uint32_t, ng_media_frame, void *);
int32_t ng_media_video(void *, const uint8_t *, size_t, int64_t);
int32_t ng_media_audio(void *, const uint8_t *, size_t);
int32_t ng_media_host_open(void *, uint32_t, uint32_t *, uint32_t *, uint32_t *);
int32_t ng_media_host_poll(void *, uint32_t *, uint8_t *, size_t, size_t *);
int32_t ng_media_input(void *, const char *, size_t, int32_t (*)(void *), void *);
int32_t ng_media_clipboard(void *, int32_t, const char *, size_t, char *, size_t, size_t *, int32_t (*)(void *), void *);
int32_t ng_media_keyframe(void *);
int32_t ng_media_session_active(void *);
void ng_media_close(void *);
#ifdef __cplusplus
}
#endif
