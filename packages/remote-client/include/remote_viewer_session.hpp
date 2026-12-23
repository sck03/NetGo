#pragma once
#include "netgo_remote.h"
#include <atomic>
#include <cstdint>
#include <optional>

namespace netgo::remote {
// The UI owns begin, finish and file dialogs. Either thread can stop IO. A new
// viewer must wait for the previous worker to drain and its UI cleanup to run.
class ViewerSession {
    std::atomic<std::uint64_t> version_{0};
    std::atomic<std::uint64_t> transfer_{0};
    std::atomic<std::uint32_t> caps_{0};
    bool pending_ = false;
public:
    std::atomic_bool active{false}; // Also borrowed by cancellable site IPC.

    std::optional<std::uint64_t> begin() {
        if (pending_) return std::nullopt;
        pending_ = true;
        caps_ = 0;
        ++transfer_;
        const auto version = ++version_;
        active = true;
        return version;
    }
    std::uint64_t current() const { return version_.load(); }
    bool accepts(std::uint64_t version) const { return active && current() == version; }
    std::uint32_t capabilities() const { return active ? caps_.load() : 0; }
    void permissions(std::uint32_t bits) {
        const auto revoked = caps_.exchange(bits) & ~bits;
        if (revoked & (NG_REMOTE_UPLOAD | NG_REMOTE_DOWNLOAD)) cancelTransfers();
    }
    std::uint64_t transfer() const { return transfer_; }
    bool acceptsTransfer(std::uint64_t token) const { return active && transfer_ == token; }
    void cancelTransfers() { ++transfer_; }
    void stop() { active = false; }
    bool finish(std::uint64_t version) {
        if (!pending_ || active || current() != version) return false;
        pending_ = false;
        return true;
    }
};
}
