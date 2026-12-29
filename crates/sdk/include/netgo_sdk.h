#ifndef NETGO_SDK_H
#define NETGO_SDK_H
#include <stddef.h>
#include <stdint.h>
#ifdef __cplusplus
extern "C" {
#endif
/* The profile validator is available without a tunnel on every platform. */
int32_t ng_profile_validate(const uint8_t *, size_t);

/* iOS NetworkExtension client, platform ABI 2. */
#define NG_PLATFORM_ABI 2u
typedef struct ng_client ng_client;
typedef struct ng_platform_options {
    uint32_t struct_size, abi_version;
    void *context;
    int32_t (*read)(void *, const char *, uint8_t *, size_t, size_t *);
    int32_t (*write)(void *, const char *, const uint8_t *, size_t);
    /* Return 0 on success. Only the latest configured generation accepts packets. */
    int32_t (*configure)(void *, const char *settings_json, uint64_t generation);
    int32_t (*write_packet)(void *, uint64_t generation, const uint8_t *, size_t);
} ng_platform_options;
int32_t ng_client_create(const char *absolute_root, const ng_platform_options *, ng_client **);
/* A synchronous reply borrows bytes only during the callback. */
int32_t ng_client_request(ng_client *, const uint8_t *, size_t, int32_t (*active)(void *),
                          void *, void (*reply)(void *, const uint8_t *, size_t));
/* 0 accepted, 1 retry this packet, -1 invalid or stale. */
int32_t ng_client_deliver_packet(ng_client *, uint64_t generation, const uint8_t *, size_t);
void ng_client_cancel(ng_client *);
/* After cancel, drain concurrent calls. Retry a failed destroy with callbacks intact. */
int32_t ng_client_destroy(ng_client *);
#ifdef __cplusplus
}
#endif
#endif
