#ifndef NETGO_SDK_H
#define NETGO_SDK_H
#include <stddef.h>
#include <stdint.h>
#ifdef __cplusplus
extern "C" {
#endif
typedef struct ng_client ng_client;
typedef struct ng_platform_options {
    uint32_t struct_size, abi_version;
    void *context;
    int32_t (*read)(void *, const char *, uint8_t *, size_t, size_t *);
    int32_t (*write)(void *, const char *, const uint8_t *, size_t);
    /* Return a detached/duplicated configured TUN descriptor; negative means failure. */
    int32_t (*configure)(void *, const char *settings_json);
    int32_t (*protect)(void *, int32_t socket_fd);
} ng_platform_options;
/* Returns zero for valid UTF-8 site profiles. No client is required. */
int32_t ng_profile_validate(const uint8_t *, size_t);
int32_t ng_client_create(const char *absolute_root, const ng_platform_options *, ng_client **);
int32_t ng_client_execute(ng_client *, const uint8_t *, size_t, uint8_t *, size_t, size_t *);
int32_t ng_client_execute_with_active(ng_client *, const uint8_t *, size_t,
                                    int32_t (*active)(void *), void *, uint8_t *, size_t, size_t *);
void ng_client_cancel(ng_client *);
/* Native contexts remain alive until shutdown succeeds. Retry failure before destroying. */
int32_t ng_client_shutdown(ng_client *);
int32_t ng_client_destroy(ng_client *);
#ifdef __cplusplus
}
#endif
#endif
