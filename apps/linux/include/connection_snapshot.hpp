#pragma once
#include <nlohmann/json.hpp>
#include <cstdint>
#include <functional>
#include <optional>
#include <string>

namespace netgo::desktop_linux {
using ControlRequest = std::function<nlohmann::json(const char *, const char *)>;

struct ConnectionSnapshot {
    nlohmann::json status, settings;
    std::optional<nlohmann::json> profiles;
    uint64_t profilesRevision = 0;
    std::string restoreError, resources;
};

// Runs on the serialized connection worker. The UI owns the revision only after
// applying the snapshot, so cancellation and failed reads remain retryable.
ConnectionSnapshot readConnectionSnapshot(const ControlRequest &, bool initial, bool restore,
    const std::string &expectedSite, std::optional<uint64_t> knownProfiles,
    const std::function<bool()> &current);
}
