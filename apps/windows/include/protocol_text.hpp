#pragma once
#include <algorithm>
#include <string_view>

namespace netgo {
// Protocol identifiers use ASCII regardless of the current Windows locale.
constexpr bool asciiAlnum(char ch) {
    return ('a' <= ch && ch <= 'z') || ('A' <= ch && ch <= 'Z') || ('0' <= ch && ch <= '9');
}
constexpr bool tokenChars(std::string_view text, std::string_view extra) {
    return !text.empty() && std::all_of(text.begin(), text.end(), [=](char ch) {
        return asciiAlnum(ch) || extra.find(ch) != std::string_view::npos;
    });
}
constexpr bool validSiteID(std::string_view id) {
    return id.size() <= 63 && tokenChars(id, "_.-") && asciiAlnum(id.front());
}
constexpr bool validErrorCode(std::string_view code) {
    return code.size() <= 80 && tokenChars(code, "_");
}
}
