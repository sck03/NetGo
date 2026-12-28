#ifndef NETGO_REMOTE_H
#define NETGO_REMOTE_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/* Pure C ABI. No platform handles, C++ objects, allocator or media SDK crosses it. */

enum ng_remote_capability {
    NG_REMOTE_VIEW = 1u << 0,
    NG_REMOTE_INPUT = 1u << 1,
    NG_REMOTE_AUDIO = 1u << 2,
    NG_REMOTE_CLIPBOARD = 1u << 3,
    NG_REMOTE_UPLOAD = 1u << 4,
    NG_REMOTE_DOWNLOAD = 1u << 5,
    NG_REMOTE_ALL_CAPABILITIES = (1u << 6) - 1u
};

/* Suspend-aware platform counter shared by Rust and native input adapters. */
uint64_t ng_remote_monotonic_ms(void);

#ifdef __cplusplus
}
#endif
#endif
