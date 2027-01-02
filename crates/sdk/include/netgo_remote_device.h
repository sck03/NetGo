#ifndef NETGO_REMOTE_DEVICE_H
#define NETGO_REMOTE_DEVICE_H
#include "netgo_remote_direct.h"
#ifdef __cplusplus
extern "C" {
#endif
#define NG_DIRECT_DEVICE_ABI 2u
#define NG_DIRECT_DEVICE_SNAPSHOT_SIZE 16384u
#define NG_DIRECT_DEVICE_MAX_GRANTS 12u
typedef struct ng_direct_device_options {
    uint32_t struct_size, abi_version;
    void *context;
    /* Read: zero size means absent. Failures MUST return nonzero, never absent.
     * Write: zero size removes the item. Store atomically in user-only storage.
     * Callbacks are synchronous and must be thread-safe; their context remains
     * valid until device destruction. */
    int32_t (*read)(void *, const char *, uint8_t *, size_t, size_t *);
    int32_t (*write)(void *, const char *, const uint8_t *, size_t);
    /* Optional on control-only platforms. Enable registers user-login startup;
     * disable removes it. A startup item never independently authorizes sharing. */
    int32_t (*startup)(void *, int32_t enabled);
} ng_direct_device_options;
enum { NG_DIRECT_DEVICE_OK = 0, NG_DIRECT_DEVICE_INVALID = -1,
       NG_DIRECT_DEVICE_STORAGE = -2, NG_DIRECT_DEVICE_LIMIT = -3,
       NG_DIRECT_DEVICE_STARTUP = -4 };
int32_t ng_direct_device_create(const ng_direct_device_options *, ng_direct_device **);
void ng_direct_device_destroy(ng_direct_device *);
/* Borrowed identity; factories retain it. Never silently replace a corrupt seed. */
const ng_direct_identity *ng_direct_device_identity(const ng_direct_device *);
/* Public JSON includes host, devices, password_caps, last_access, resume and
 * mapping. No credential material. Expired grants are removed on snapshot. */
int32_t ng_direct_device_snapshot(ng_direct_device *, char *, size_t, size_t *);
int32_t ng_direct_device_permits(ng_direct_device *, const char *, uint32_t, int64_t *expires);
int32_t ng_direct_device_permits_at(ng_direct_device *, const char *, uint32_t, int64_t now, int64_t *expires);
int32_t ng_direct_device_remember(ng_direct_device *, const char *, uint32_t, uint32_t days);
/* Narrow existing capabilities. Zero days keeps expiry, otherwise 1, 7 or 30. */
int32_t ng_direct_device_edit(ng_direct_device *, const char *, uint32_t, uint32_t days);
/* Local owner only. Borrowed UTF-8 span, NULL/0/0 disables. Blocking. */
int32_t ng_direct_device_password(ng_direct_device *, const uint8_t *, size_t, uint32_t);
int32_t ng_direct_device_revoke(ng_direct_device *, const char *);
int32_t ng_direct_device_expire(ng_direct_device *); /* 1 changed, 0 unchanged, <0 error */
int32_t ng_direct_device_expire_at(ng_direct_device *, int64_t now);
/* Empty disables resume. "auto" reselects the interface after login and
 * requires an empty mapping. Otherwise provide a numeric local address. */
int32_t ng_direct_device_set_resume(ng_direct_device *, const char *address, const char *mapping);
#ifdef __cplusplus
}
#endif
#endif
