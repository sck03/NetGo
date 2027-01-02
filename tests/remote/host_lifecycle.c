/* Link a real C caller against the SDK. No external control service or capture
 * device is used. Cancel from the ready callback before accepting any peer. */
#include "netgo_remote.h"
#include "netgo_remote_host.h"
#include <assert.h>
#include <string.h>

struct probe {
    ng_remote_host *host;
    unsigned registered, ready, removed;
};

static int32_t control(void *ctx, const char *method, const char *path,
                       const char *body, const char *key, char *out,
                       size_t capacity, size_t *length) {
    struct probe *p = ctx;
    const char *reply = "{}";
    (void)key;
    if (!strcmp(method, "CONTEXT")) {
        reply = "{\"lease\":{\"ip\":\"127.0.0.1\"},\"device_id\":\"local-test\"}";
    } else if (!strcmp(method, "POST")) {
        assert(!strcmp(path, "/netgo/v5/remote/host/heartbeat"));
    } else {
        assert(!strcmp(path, "/netgo/v5/remote/host"));
        assert(strstr(body, "\"id\":\"local-test\"") && strstr(body, "\"boot\":"));
        if (!strcmp(method, "PUT")) {
            assert(strstr(body, "\"require_consent\":true"));
            ++p->registered;
        } else {
            assert(!strcmp(method, "DELETE") && p->ready == 1);
            ++p->removed;
        }
    }
    *length = strlen(reply);
    assert(*length <= capacity);
    memcpy(out, reply, *length);
    return 0;
}

static void status(void *ctx, const char *code) {
    struct probe *p = ctx;
    assert(!strcmp(code, "remote_host_ready") && p->registered == 1);
    ++p->ready;
    ng_remote_host_cancel(p->host);
}

static int32_t active(void *ctx) { return ctx != NULL; }
static void close_media(void *ctx) { (void)ctx; }
static int32_t open_media(void *ctx, uint32_t caps, uint32_t codec,
                          uint32_t *w, uint32_t *h, uint32_t *fps) {
    (void)ctx; (void)caps; (void)codec; (void)w; (void)h; (void)fps;
    assert(0 && "unexpected capture");
    return -1;
}
static int32_t poll_media(void *ctx, uint32_t *kind, uint8_t *data,
                          size_t capacity, size_t *length) {
    (void)ctx; (void)kind; (void)data; (void)capacity; (void)length;
    assert(0 && "unexpected media");
    return -1;
}

int main(void) {
    struct probe p = {0};
    ng_remote_host_options options = {
        .struct_size = sizeof(options), .abi_version = NG_REMOTE_HOST_ABI,
        .site_id = "local-test", .name = "probe", .platform = "test",
        .exchange_directory = "", .capabilities = NG_REMOTE_VIEW,
        .context = &p, .active = active, .control = control,
        .open = open_media, .poll = poll_media, .close = close_media,
        .status = status
    };
    assert(ng_remote_host_create(&options, &p.host) == 0 && p.host);
    assert(ng_remote_host_run(p.host) == 0);
    assert(p.registered == 1 && p.ready == 1 && p.removed == 1);
    ng_remote_host_destroy(p.host);
    return 0;
}
