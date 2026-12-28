#pragma once
#include <jni.h>
#include <string>
#include <cstdint>
#include <string_view>

namespace netgo::jni {
struct Env {
    JavaVM *vm;
    JNIEnv *value = nullptr;
    bool attached = false;
    explicit Env(JavaVM *machine) : vm(machine) {
        if (vm && vm->GetEnv(reinterpret_cast<void **>(&value), JNI_VERSION_1_6) == JNI_EDETACHED) {
#ifdef __ANDROID__
            attached = vm->AttachCurrentThread(&value, nullptr) == JNI_OK;
#else
            attached = vm->AttachCurrentThread(reinterpret_cast<void **>(&value), nullptr) == JNI_OK;
#endif
            if (!attached) value = nullptr;
        }
    }
    Env(const Env &) = delete;
    Env &operator=(const Env &) = delete;
    ~Env() { if (attached) vm->DetachCurrentThread(); }
};

inline bool healthy(JNIEnv *env) {
    if (!env) return false;
    if (!env->ExceptionCheck()) return true;
    env->ExceptionClear();
    return false;
}

inline jmethodID method(JNIEnv *env, jobject object, const char *name, const char *signature) {
    auto type = env->GetObjectClass(object);
    if (!type) {
        healthy(env);
        return nullptr;
    }
    auto id = env->GetMethodID(type, name, signature);
    env->DeleteLocalRef(type);
    if (!id) healthy(env);
    return id;
}
} // namespace netgo::jni

inline std::string netgo_jni_utf8(JNIEnv *env, jstring value) {
    if (!value) return {};
    const auto count = env->GetStringLength(value);
    std::string result;
    result.reserve(static_cast<size_t>(count));
    const auto *chars = env->GetStringChars(value, nullptr);
    if (!chars) return {};
    struct Release {
        JNIEnv *env;
        jstring value;
        const jchar *chars;
        ~Release() { env->ReleaseStringChars(value, chars); }
    } release{env, value, chars};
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
    return result;
}
// Rust produces standard UTF-8, while NewStringUTF requires modified UTF-8.
// Decode once in Kotlin, preserving supplementary characters and embedded NULs.
inline jbyteArray netgo_jni_bytes(JNIEnv *env, std::string_view value) {
    if (value.size() > INT32_MAX) return nullptr;
    auto size = static_cast<jsize>(value.size());
    auto result = env->NewByteArray(size);
    if (result && size) {
        env->SetByteArrayRegion(result, 0, size, reinterpret_cast<const jbyte *>(value.data()));
        if (env->ExceptionCheck()) {
            env->DeleteLocalRef(result);
            return nullptr;
        }
    }
    return result;
}
