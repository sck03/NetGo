#pragma once
#include <cstdint>
#include <nlohmann/json.hpp>

namespace netgo::remote {
// Wire limits, not a promise about a platform's capture or decoding profile.
struct VideoFormat {
    uint32_t width{}, height{}, fps{};
    bool valid() const {
        return width >= 16 && width <= 4096 && height >= 16 && height <= 2160 && fps >= 1 && fps <= 60;
    }
    static VideoFormat parse(const nlohmann::json& value) {
        auto dimension = [&](const char* field) -> uint32_t {
            auto i = value.find(field);
            if (i == value.end() || !i->is_number_integer() || i->get<uint64_t>() > UINT32_MAX) return 0;
            return i->get<uint32_t>();
        };
        return {dimension("width"), dimension("height"), dimension("fps")};
    }
};
}
