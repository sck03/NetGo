#pragma once
#include <cstdint>
#include <cstring>
#include <stdexcept>
#include <vector>

namespace netgo::capture {
// Output uses desktop coordinates. Ignore row padding in the captured texture.
inline void rotate_bgra(const std::uint8_t* data, unsigned width, unsigned height,
                        unsigned stride, unsigned degrees, std::vector<std::uint8_t>& out) {
    if (!data || !width || !height || width > 8192 || height > 8192 || stride < width * 4 ||
        (degrees != 90 && degrees != 180 && degrees != 270))
        throw std::invalid_argument("remote_invalid_rotation");
    const unsigned ow = degrees == 180 ? width : height;
    const unsigned oh = degrees == 180 ? height : width;
    out.resize(size_t(ow) * oh * 4);
    for (unsigned y = 0; y < oh; ++y) {
        for (unsigned x = 0; x < ow; ++x) {
            unsigned sx, sy;
            if (degrees == 90) { sx = y; sy = height - 1 - x; }
            else if (degrees == 180) { sx = width - 1 - x; sy = height - 1 - y; }
            else { sx = width - 1 - y; sy = x; }
            std::memcpy(out.data() + (size_t(y) * ow + x) * 4,
                        data + size_t(sy) * stride + sx * 4, 4);
        }
    }
}
}
