#pragma once
#include <jni.h>
#include <string>
#include <cstdint>
#include <nlohmann/json.hpp>
inline std::string netgo_jni_utf8(JNIEnv *env, jstring value) {
    if (!value) return {};
    const auto *chars = env->GetStringChars(value, nullptr);
    if (!chars) return {};
    const auto count = env->GetStringLength(value);
    std::string result;
    for (jsize i = 0; i < count; ++i) {
        uint32_t code = chars[i];
        if (code >= 0xd800 && code <= 0xdbff && i + 1 < count && chars[i + 1] >= 0xdc00 && chars[i + 1] <= 0xdfff)
            code = 0x10000 + ((code - 0xd800) << 10) + (chars[++i] - 0xdc00);
        else if (code >= 0xd800 && code <= 0xdfff) code = 0xfffd;
        if (code < 0x80) result.push_back(char(code));
        else if (code < 0x800) { result.push_back(char(0xc0 | code >> 6)); result.push_back(char(0x80 | (code & 63))); }
        else if (code < 0x10000) { result.push_back(char(0xe0 | code >> 12)); result.push_back(char(0x80 | ((code >> 6) & 63))); result.push_back(char(0x80 | (code & 63))); }
        else { result.push_back(char(0xf0 | code >> 18)); result.push_back(char(0x80 | ((code >> 12) & 63))); result.push_back(char(0x80 | ((code >> 6) & 63))); result.push_back(char(0x80 | (code & 63))); }
    }
    env->ReleaseStringChars(value, chars);
    return result;
}
inline jstring netgo_jni_json(JNIEnv *env, const std::string &value) {
    try { const auto ascii = nlohmann::json::parse(value).dump(-1, ' ', true); return env->NewStringUTF(ascii.c_str()); }
    catch (...) { return env->NewStringUTF("{\"error\":\"invalid_native_response\"}"); }
}
