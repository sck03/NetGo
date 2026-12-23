#pragma once
#include "common.hpp"
#include "netgo_remote_direct.h"

namespace netgo::desktop {
// One independent identity per Windows user and installation. Only the local
// consent dialog can replace the single trusted controller.
class DirectDevice {
    std::unique_ptr<ng_direct_identity, decltype(&ng_direct_identity_destroy)> identity{nullptr, ng_direct_identity_destroy};
    Json grant;
  public:
    DirectDevice();
    const ng_direct_identity *key() const { return identity.get(); }
    std::string code() const { return ng_direct_public_code(key()); }
    std::string invitation(const std::string &address) const;
    static std::vector<std::string> addresses();
    static unsigned quality();
    static void saveQuality(unsigned choice);
    uint32_t permissions() const { return grant.is_object() ? grant.at("caps").get<uint32_t>() : 0; }
    bool permits(const std::string &peer, uint32_t caps) const;
    std::string trusted() const;
    void remember(const std::string &peer, uint32_t caps);
    std::string resumeAddress() const;
    void setResume(const std::string &address);
    void forget();
};
} // namespace netgo::desktop
