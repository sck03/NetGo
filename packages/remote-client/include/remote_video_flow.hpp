#ifndef NETGO_REMOTE_VIDEO_FLOW_HPP
#define NETGO_REMOTE_VIDEO_FLOW_HPP
#include "netgo_remote_client.h"
#include <cstdint>
#include <stdexcept>

namespace netgo::remote {
// One packet is retained by the caller. Keep policy separate from platform
// decoding; retry never acknowledges or skips a compressed reference frame.
class VideoFlow {
    std::uint64_t since_{};
    bool waiting_{};
public:
    bool accepted(std::int32_t result, std::uint64_t now) {
        if (result == NG_REMOTE_VIDEO_ACCEPTED) { waiting_ = false; return true; }
        if (result != NG_REMOTE_VIDEO_RETRY) throw std::runtime_error("remote_decoder_failed");
        if (!waiting_) { since_ = now; waiting_ = true; }
        if (now - since_ >= 750) throw std::runtime_error("remote_decoder_stalled");
        return false;
    }
};
}
#endif
