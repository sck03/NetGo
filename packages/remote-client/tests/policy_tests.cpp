#include "netgo_remote_client.h"
#include "netgo_remote.h"
#include "test_check.hpp"
#include <string>

int main() {
    for (uint32_t caps = 0; caps <= NG_REMOTE_ALL_CAPABILITIES; ++caps) {
        CHECK(bool(ng_remote_capabilities_valid(caps)) == bool(caps & NG_REMOTE_VIEW));
        CHECK(!ng_remote_capabilities_valid(caps | 0x80000000u));
        CHECK(bool(ng_remote_capabilities_view_only(caps)) ==
              (caps == NG_REMOTE_VIEW || caps == (NG_REMOTE_VIEW | NG_REMOTE_AUDIO)));
    }
    for (const std::string name : {"document.txt", "COM10.txt", "auxiliary.txt", "照片.png"})
        CHECK(ng_remote_file_name_valid(name.data(), name.size()));
    for (const std::string name : {"", ".env", "con.txt", "LPT1", "path/name", "back\\slash", "colon:name", "tail.", "tail "})
        CHECK(!ng_remote_file_name_valid(name.data(), name.size()));
    CHECK(!ng_remote_file_name_valid(nullptr, 1));
    const std::string nul("a\0b", 3);
    CHECK(!ng_remote_file_name_valid(nul.data(), nul.size()));
    std::string name;
    for (int i = 0; i < 58; ++i) name += "文";
    name += ".txt";
    CHECK(ng_remote_file_name_valid(name.data(), name.size()));
    name = "文" + name;
    CHECK(!ng_remote_file_name_valid(name.data(), name.size()));
}
