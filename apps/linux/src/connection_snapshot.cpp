#include "connection_snapshot.hpp"
#include <exception>

namespace netgo::desktop_linux {
ConnectionSnapshot readConnectionSnapshot(const ControlRequest &request, bool initial, bool restore,
    std::optional<uint64_t> knownProfiles, const std::function<bool()> &current) {
    ConnectionSnapshot result;
    if (initial) result.settings = request("GET", "/desktop/unattended");
    result.status = request("GET", "/desktop/status");
    const auto phase = result.status.value("state", "");
    const bool configured = initial && !result.settings.value("site", "").empty();
    if ((configured || restore) && (phase == "failed" || phase == "disconnected") && current()) {
        try {
            request("POST", "/desktop/unattended/restore");
            result.status = request("GET", "/desktop/status");
        } catch (const std::exception &error) {
            result.restoreError = error.what();
        }
    }
    result.profilesRevision = result.status.value("profiles_revision", uint64_t(0));
    if (!knownProfiles || *knownProfiles != result.profilesRevision)
        result.profiles = request("GET", "/desktop/profiles");
    return result;
}
}
