#ifndef NETGO_APPLE_H
#define NETGO_APPLE_H
#include "netgo_sdk.h"
#include "netgo_remote_client.h"
#include "netgo_remote_direct.h"
#include "netgo_remote_device.h"

#ifdef __cplusplus
extern "C" {
#endif

/* One scratch buffer per decoder. These spans borrow the input and scratch
 * until the input expires, the next conversion, or destruction, whichever is first. */
typedef struct ng_apple_video ng_apple_video;
typedef struct ng_apple_span { const uint8_t *data; size_t size; } ng_apple_span;
typedef struct ng_apple_sample {
    ng_apple_span picture;
    ng_apple_span config; /* AV1CodecConfigurationRecord or H.264 SPS */
    ng_apple_span pps;
} ng_apple_sample;
ng_apple_video *ng_apple_video_create(uint32_t codec, uint32_t width, uint32_t height);
int32_t ng_apple_video_convert(ng_apple_video *, const uint8_t *, size_t, ng_apple_sample *);
void ng_apple_video_destroy(ng_apple_video *);

#ifdef __cplusplus
}
#endif
#endif
