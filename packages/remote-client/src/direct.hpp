#pragma once
#include "netgo_remote_direct.h"
#include "remote_transport.hpp"
#include <atomic>

namespace netgo::remote {
struct DirectKey final {
    Key seed{};
    std::string code;
    ~DirectKey();
    DirectKey() = default;
    DirectKey(const DirectKey&) = delete;
};
struct DirectEndpoint {
    std::shared_ptr<const DirectKey> local;
    std::string ip;
    uint16_t port{};
    Key pin{};
    void parse(const std::string &invitation);
};
// Both directions exchange the existing ping/echo. Includes machine sleep.
class DirectLease {
    std::atomic<uint64_t> observed{};
    mutable std::atomic<bool> closed{};
    const uint32_t caps;
    const int64_t expires;
    const int64_t issuedWall;
    const uint64_t deadline;
  public:
    explicit DirectLease(uint32_t permissions, int64_t expiry = 0);
    void heartbeat();
    void revoke() { closed = true; }
    bool check(uint32_t need = 1) const;
};
} // namespace netgo::remote

struct ng_direct_identity {
    std::shared_ptr<const netgo::remote::DirectKey> key;
};
