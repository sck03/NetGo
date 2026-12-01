#include "netgo_remote_client.h"
#include "netgo_remote.h"
#include <string>
#include <string_view>

namespace {
bool valid_name(std::string_view name) {
    if (name.empty() || name.size() > 180 || name.front() == '.' || name.back() == '.' || name.back() == ' ')
        return false;
    for (unsigned char c : name)
        if (c < 32 || c == 127 || std::string_view("<>:\"/\\|?*").find(char(c)) != std::string_view::npos)
            return false;
    const auto stem = name.substr(0, name.find('.'));
    char prefix[3]{};
    if (stem.size() == 3 || stem.size() == 4) {
        for (size_t i = 0; i < 3; ++i)
            prefix[i] = stem[i] >= 'a' && stem[i] <= 'z' ? char(stem[i] - 'a' + 'A') : stem[i];
        const std::string_view upper(prefix, 3);
        if (stem.size() == 3 && (upper == "CON" || upper == "PRN" || upper == "AUX" || upper == "NUL"))
            return false;
        if (stem.size() == 4 && (upper == "COM" || upper == "LPT") && stem[3] >= '0' && stem[3] <= '9')
            return false;
    }
    return true;
}
}

namespace netgo::remote {
bool valid_file_name(const std::string &name) { return valid_name(name); }
}

extern "C" uint32_t ng_remote_viewer_capabilities(int32_t view_only, int32_t audio) {
    const uint32_t interaction = NG_REMOTE_INPUT | NG_REMOTE_CLIPBOARD | NG_REMOTE_UPLOAD | NG_REMOTE_DOWNLOAD;
    return NG_REMOTE_VIEW | (audio ? uint32_t(NG_REMOTE_AUDIO) : 0u) | (view_only ? 0u : interaction);
}

extern "C" int32_t ng_remote_capabilities_view_only(uint32_t capabilities) {
    const auto passive = ng_remote_viewer_capabilities(1, 1);
    return (capabilities & NG_REMOTE_VIEW) && !(capabilities & ~passive);
}

extern "C" int32_t ng_remote_file_name_valid(const char *name, size_t size) {
    return name && valid_name(std::string_view(name, size));
}
