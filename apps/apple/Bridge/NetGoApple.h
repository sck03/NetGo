#ifndef NETGO_APPLE_H
#define NETGO_APPLE_H
#include "netgo_sdk.h"
#include "netgo_remote_client.h"
#include "netgo_remote_direct.h"
#include "netgo_remote_device.h"
#ifdef __cplusplus
extern "C" {
#endif
/* The packet tunnel provider owns and closes the returned descriptor. */
int32_t ng_apple_tunnel_descriptor(char *name, size_t capacity);
#ifdef __cplusplus
}
#endif
#endif
