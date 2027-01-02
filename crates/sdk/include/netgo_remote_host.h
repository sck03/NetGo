#ifndef NETGO_REMOTE_HOST_H
#define NETGO_REMOTE_HOST_H
#include "netgo_remote_client.h"
#ifdef __cplusplus
extern "C" {
#endif
#define NG_REMOTE_HOST_ABI 8u
enum { NG_REMOTE_INPUT_APPLIED = 0, NG_REMOTE_INPUT_UNSUPPORTED = 1,
       NG_REMOTE_INPUT_PENDING = 2, NG_REMOTE_INPUT_INTERRUPTED = 3, NG_REMOTE_INPUT_IGNORED = 4 };
typedef struct ng_remote_host ng_remote_host;
/* The caller owns the OS permission UI and persistent unattended preference.
 * A host is visible, cancellable, tied to an authenticated VPN and has one
 * bounded session. No device private key is exported to platform adapters. */
typedef struct ng_remote_host_options {
    uint32_t struct_size, abi_version;
    const char *site_id, *name, *platform, *exchange_directory;
    uint32_t capabilities, unattended, prefer_av1;
    void *context;
    /* Queried by the run, control and command threads; must be thread-safe. */
    int32_t (*active)(void *);
    int32_t (*control)(void *, const char *, const char *, const char *, const char *, char *, size_t,
                       size_t *);
    /* Return a VIEW-containing subset of offered, or zero to decline.
     * Close the prompt within remaining_ms. Direct mode supplies a device code
     * and accepts a saved grant's original Unix expiry (zero for one use).
     * Site mode supplies the account label and NULL for expires_unix.
     * Both pointers are borrowed only for the duration of this call. */
    uint32_t (*consent)(void *, const char *peer, uint32_t offered,
                        uint32_t remaining_ms, int64_t *expires_unix);
    /* An AV1 startup failure may be followed by a fresh H.264 open. */
    int32_t (*open)(void *, uint32_t capabilities, uint32_t codec, uint32_t *, uint32_t *, uint32_t *);
    /* poll returns one negotiated picture or audio packet. Zero bytes means no packet.
     * It must return in <=100 ms. kind 5=video, 10=PCM audio. */
    int32_t (*poll)(void *, uint32_t *, uint8_t *, size_t, size_t *);
    /* Runs on the input worker. Yield with PENDING after a short slice.
     * exact event is retried before later events. active covers authorization,
     * cancellation and the total batch deadline; never retain it past return.
     * release clears pending work and held keys even when active is false.
     * IGNORED is for an unmatched up. Other errors release all held input.
     * Negative is a platform failure. A release must return APPLIED. */
    int32_t (*input)(void *, const char *, size_t, int32_t (*active)(void *), void *);
    void (*close)(void *);
    /* Runs on a separate, bounded-queue platform worker, concurrently with media.
     * UI work must be marshalled to the platform UI thread and have a deadline;
     * this callback is drained before returning from run. active checks the
     * current session/command authorization and may only be called until the
     * callback returns. Queued UI work must own its inputs and honor cancellation. */
    int32_t (*clipboard)(void *, int32_t, const char *, size_t, char *, size_t, size_t *,
                         int32_t (*active)(void *), void *active_context);
    void (*status)(void *, const char *);
    /* Optional and best effort. Queue a keyframe request for the next encoded
     * frame; return 0 if accepted. Must not block or fail the active session. */
    int32_t (*request_keyframe)(void *);
} ng_remote_host_options;
int32_t ng_remote_host_create(const ng_remote_host_options *, ng_remote_host **);
/* run drains platform callbacks before returning. Filesystem tasks own their
 * handles and authorization state; after a bounded wait they can finish without
 * calling the host. destroy must only be called after run returns. */
int32_t ng_remote_host_run(ng_remote_host *);
void ng_remote_host_cancel(ng_remote_host *);
void ng_remote_host_destroy(ng_remote_host *);
#ifdef __cplusplus
}
#endif
#endif
