#ifndef NETGO_REMOTE_CLIENT_H
#define NETGO_REMOTE_CLIENT_H
#include <stddef.h>
#include <stdint.h>
#ifdef __cplusplus
extern "C" {
#endif
#define NG_REMOTE_CLIENT_ABI 6u
enum { NG_REMOTE_H264 = 1, NG_REMOTE_AV1 = 2 };
/* A request must include VIEW. Every additional capability is independent. */
int32_t ng_remote_capabilities_valid(uint32_t capabilities);
/* True only for a negotiated viewing session without any interaction right. */
int32_t ng_remote_capabilities_view_only(uint32_t capabilities);
/* UTF-8 byte length and portable basename rules, before staging file IO. */
int32_t ng_remote_file_name_valid(const char *name, size_t size);
/* Video callbacks never wait for display capacity. RETRY means the packet was
 * not accepted: the core retains and retries the exact packet and timestamp,
 * while servicing input, renewal and cancellation. Congestion may restart at
 * a new independent picture with a new timestamp. Asynchronous callbacks must ignore
 * stale completions. Persistent decoder pressure closes the session at 2200ms. */
enum { NG_REMOTE_VIDEO_ACCEPTED = 0, NG_REMOTE_VIDEO_RETRY = 1, NG_REMOTE_VIDEO_FAILED = -1 };
typedef struct ng_remote_client ng_remote_client;
typedef struct ng_remote_input ng_remote_input;
/* Thread-safe viewer queue; coalesces movement and releases held input on
 * focus release, overload or a 1s stale backlog. No OS input is injected.
 * Destroy only after producers and consumer have stopped. */
ng_remote_input *ng_remote_input_create(void);
void ng_remote_input_destroy(ng_remote_input *input);
void ng_remote_input_clear(ng_remote_input *input);
size_t ng_remote_input_text_limit(void);
size_t ng_remote_input_batch_limit(void);
/* One event or an atomic bounded array (e.g. key down/up). Rejected input
 * remains the caller's responsibility; success means queued, not delivered. */
int32_t ng_remote_input_push(ng_remote_input *input, const char *json, size_t size);
/* Control and active may run on the monitoring thread. Control calls are
 * serialized. Other callbacks run on the thread calling run; borrowed data
 * expires when the callback returns. Callbacks must not throw across this ABI.
 * control("CONTEXT", "", ...) returns the authenticated site/device snapshot.
 * sign signs the exact possession message using the existing device identity.
 * input_queue is required. A successful create shares the queue with the producer.
 * event with action "session.permissions" narrows capabilities without resetting video.
 * All IO callbacks must honor cancellation and a bounded deadline. DELETE is
 * final session cleanup: allow it after viewer cancellation with a separate
 * bounded deadline while its authenticated VPN connection remains available. */
typedef struct ng_remote_client_options {
    uint32_t struct_size, abi_version;
    const char *site_id, *host_id;
    /* Always support Annex B H.264. Set supports_av1 to 1 only after probing
     * AV1 low-overhead, size-delimited temporal units (Main, 8-bit 4:2:0). */
    uint32_t capabilities, supports_av1;
    void *context;
    int32_t (*active)(void *context);
    int32_t (*control)(void *context, const char *method, const char *path, const char *body,
                       const char *idempotency, char *output, size_t capacity, size_t *length);
    int32_t (*sign)(void *context, const uint8_t *message, size_t size, uint8_t signature[64]);
    ng_remote_input *input_queue;
    int32_t (*format)(void *context, uint32_t width, uint32_t height, uint32_t fps, uint32_t capabilities, uint32_t codec);
    int32_t (*video)(void *context, const uint8_t *picture, size_t size, int64_t time_100ns);
    int32_t (*audio)(void *context, const uint8_t *pcm, size_t size);
    void (*status)(void *context, const char *code);
    /* Clipboard/list/progress/completion and input results, on the viewer worker.
     * video.stats: submitted_fps (decoder accepts), kbps (received), rtt_ms (-1 unknown),
     * recoveries (session total), summary (display text). Never transfer progress.
     * input: {action:"input",type:"text"|...,id?:uint,done:true,error?:code}.
     * Only the first successful move and the first after a move error are sent.
     * ignored denotes an unmatched up.
     * skipped denotes a dependent event after an earlier failure in its group.
     * session.display carries the ID bound to the next ordered format callback.
     * Text may supply a positive id; clear UI text only after its success result.
     * Interrupted input can be partial and must never be automatically replayed. */
    void (*event)(void *context, const char *json);
    void (*tick)(void *context);
} ng_remote_client_options;
enum {
    NG_REMOTE_CLIENT_OK = 0,
    NG_REMOTE_CLIENT_INVALID = -1,
    NG_REMOTE_CLIENT_FAILED = -2
};
int32_t ng_remote_client_create(const ng_remote_client_options *options, ng_remote_client **output);
/* File IO has its own bounded worker; event callbacks remain on the run caller.
 * A command timeout cancels its transfer, while media and authorization continue.
 * Run once, on a worker thread. Cancel is thread safe and idempotent. Destroy
 * only after run has returned and the caller has joined its worker. */
int32_t ng_remote_client_run(ng_remote_client *client);
/* Thread-safe bounded commands: clipboard.get/set, file.list, upload,
 * download, cancel. Transfer path is a local absolute path selected by the UI. */
int32_t ng_remote_client_command(ng_remote_client *, const char *json, size_t size);
void ng_remote_client_cancel(ng_remote_client *client);
void ng_remote_client_destroy(ng_remote_client *client);
/* 0 for normal operations, otherwise the bounded shutdown budget in ms. */
int32_t ng_remote_control_cleanup_timeout(const char *method, const char *path, const char *body);
#ifdef __cplusplus
}
#endif
#endif
