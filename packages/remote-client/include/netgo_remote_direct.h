#ifndef NETGO_REMOTE_DIRECT_H
#define NETGO_REMOTE_DIRECT_H
#include "netgo_remote_host.h"
#ifdef __cplusplus
extern "C" {
#endif

/* Direct is an explicit transport/authority, never a fallback from a site.
 * A null seed creates a temporary identity. A persistent seed must be 32
 * random bytes from a separate OS-protected vault, NOT a site credential.
 * The returned public code is borrowed until destroy. No seed is exported.
 * The invitation is NGD1@numeric-address@port@public-code (unbracketed IPv6).
 * Deliver it on a trusted channel. It pins the host, it grants NO access. */
#define NG_DIRECT_PORT 29991
typedef struct ng_direct_identity ng_direct_identity;
ng_direct_identity *ng_direct_identity_create(const uint8_t *seed, size_t size);
const char *ng_direct_public_code(const ng_direct_identity *identity);
/* Both endpoints are checked. A null or empty mapping advertises the bind
 * endpoint. An explicit numeric-IP@port affects only the generated invitation;
 * it never changes a listener, the firewall or the host identity. */
#define NG_DIRECT_INVITATION_SIZE 129
int32_t ng_direct_make_invitation(const ng_direct_identity *, const char *bind_ip, uint16_t bind_port,
                                  const char *mapping, char *out, size_t capacity);
/* Validate before requesting OS network access. Returns the numeric host only;
 * does not open a socket, resolve a name or grant permission to connect. */
int32_t ng_direct_invitation_address(const ng_direct_identity *, const char *invitation,
                                     char *out, size_t capacity);
void ng_direct_identity_destroy(ng_direct_identity *identity);

/* These factories retain their identity. Site fields, control and sign are
 * not used. The host MUST provide consent(peer_public_code, actual_caps, expires_unix).
 * Only a local, explicit per-device grant may satisfy that callback without
 * a prompt. The site's global unattended flag is rejected. Cancel on revoke. */
int32_t ng_direct_host_create(const ng_remote_host_options *, const ng_direct_identity *,
                              const char *address, uint16_t port, ng_remote_host **out);
/* Alternative to options.consent for hosts with per-device permissions.
 * Return zero to deny, or a VIEW-containing subset of offered. Only an
 * explicit local grant for this authenticated peer may skip the prompt.
 * For saved grants write their original Unix expiry, never a new lifetime. */
typedef uint32_t (*ng_direct_select_access)(void *context, const char *peer,
                                            uint32_t offered, int64_t *expires_unix);
int32_t ng_direct_host_create_selective(const ng_remote_host_options *, const ng_direct_identity *,
                                        const char *address, uint16_t port, ng_direct_select_access,
                                        ng_remote_host **out);
int32_t ng_direct_client_create(const ng_remote_client_options *, const ng_direct_identity *,
                                const char *invitation, ng_remote_client **out);
#ifdef __cplusplus
}
#endif
#endif
