#pragma once
#include <cstddef>
#include <cstdint>
#include <vector>

namespace netgo::remote {
// Inspect only the NAL headers before the first coded slice. Recognize both
// three- and four-byte Annex B start codes, without scanning the slice payload.
struct AccessUnit {
    std::size_t afterAud = 0, sps = 0, spsEnd = 0, pps = 0, ppsEnd = 0;
    bool hasParameters = false, idr = false;
    bool paired() const { return spsEnd > sps && pps >= spsEnd && ppsEnd > pps; }
    bool restart() const { return idr && paired(); }
};

inline AccessUnit inspect_h264(const std::vector<std::uint8_t> &data) {
    AccessUnit unit;
    unsigned previous = 0;
    std::size_t payload = 0;
    for (std::size_t i = 2; i + 2 < data.size(); ++i) {
        if (data[i] != 1 || data[i - 1] || data[i - 2]) continue;
        const auto start = i - (i >= 3 && !data[i - 3] ? 3 : 2);
        const unsigned type = data[i + 1] & 31;
        if (previous == 9) unit.afterAud = start;
        if (previous == 7 && start > payload) unit.spsEnd = start;
        if (previous == 8 && start > payload) unit.ppsEnd = start;
        if (type == 7 || type == 8) unit.hasParameters = true;
        if (type == 7 && previous != 7) unit.sps = start;
        if (type == 8 && previous != 8) unit.pps = start;
        if (type >= 1 && type <= 5) {
            unit.idr = type == 5;
            break;
        }
        previous = type;
        payload = i + 2;
    }
    return unit;
}

inline bool restart_frame(const std::vector<std::uint8_t> &frame) {
    return inspect_h264(frame).restart();
}

// Some encoders emit SPS/PPS only at startup. Keep the most recent complete
// pair per encoder instance. Never splice stale headers into partial updates.
class EncoderHeaders {
    std::vector<std::uint8_t> parameters_;
public:
    void complete(std::vector<std::uint8_t> &frame, std::size_t limit) {
        const auto unit = inspect_h264(frame);
        if (unit.hasParameters) {
            parameters_.clear();
            if (unit.paired() && unit.ppsEnd - unit.sps <= 64 * 1024) {
                parameters_.assign(frame.begin() + unit.sps, frame.begin() + unit.spsEnd);
                parameters_.insert(parameters_.end(), frame.begin() + unit.pps, frame.begin() + unit.ppsEnd);
            }
        } else if (unit.idr && !parameters_.empty() && frame.size() <= limit && parameters_.size() <= limit - frame.size()) {
            frame.insert(frame.begin() + unit.afterAud, parameters_.begin(), parameters_.end());
        }
    }
};
} // namespace netgo::remote
