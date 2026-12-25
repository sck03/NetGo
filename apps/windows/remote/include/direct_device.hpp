#pragma once
#include "common.hpp"
#include "netgo_remote_direct.h"
#include "netgo_remote_device.h"
#include <ctime>
#include <map>
#include <optional>

namespace netgo::desktop {
struct DirectGrant {
    uint32_t caps;
    int64_t expires;
    bool operator==(const DirectGrant &) const = default;
};
using DirectGrants = std::map<std::string, DirectGrant>;

// User-scoped identity. A login opt-in is bound to this exact set of grants.
class DirectDevice {
    std::unique_ptr<ng_direct_device, decltype(&ng_direct_device_destroy)> device{nullptr, ng_direct_device_destroy};
    DirectGrants grants;
    std::string resume;
    void sync();
    void check(int32_t result);
  public:
    DirectDevice();
    const ng_direct_identity *key() const { return ng_direct_device_identity(device.get()); }
    std::string code() const { return ng_direct_public_code(key()); }
    std::string invitation(const std::string &address, const std::string &mapping = {}) const;
    static std::vector<std::string> addresses();
    static unsigned quality();
    static void saveQuality(unsigned choice);
    static constexpr size_t maxGrants = NG_DIRECT_DEVICE_MAX_GRANTS;
    const DirectGrants &trusted() const { return grants; }
    bool permits(const std::string &peer, uint32_t caps, int64_t now = std::time(nullptr)) const;
    std::optional<DirectGrant> savedAccess(const std::string &peer, uint32_t offered,
                                           int64_t now = std::time(nullptr)) const;
    void remember(const std::string &peer, uint32_t caps, unsigned days);
    int64_t nextExpiry() const;
    bool expire(int64_t now = std::time(nullptr));
    const std::string &resumeAddress() const { return resume; }
    void setResume(const std::string &address);
    void forget(const std::string &peer);
};
} // namespace netgo::desktop
