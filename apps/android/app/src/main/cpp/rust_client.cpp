#if NETGO_FULL
#include "netgo_sdk.h"
#include "jni_support.hpp"
#include <atomic>
#include <map>
#include <memory>
#include <mutex>
#include <shared_mutex>
namespace {
using netgo::jni::Env;
using netgo::jni::healthy;
using netgo::jni::method;
struct Holder {
    JavaVM *vm = nullptr;
    jobject platform = nullptr;
    ng_client *client = nullptr;
    std::shared_mutex mutex;
    std::atomic_bool closing{false};
    ~Holder() {
        Env env(vm);
        if (platform && env.value) env.value->DeleteGlobalRef(platform);
    }
};
std::mutex registryMutex;
std::map<jlong, std::shared_ptr<Holder>> registry;
std::atomic_llong next{1};
std::shared_ptr<Holder> get(jlong id) {
    std::lock_guard lock(registryMutex);
    auto found = registry.find(id);
    return found == registry.end() ? nullptr : found->second;
}
int32_t read(void *pointer, const char *scope, uint8_t *out, size_t capacity, size_t *length) {
    auto &holder = *static_cast<Holder *>(pointer);
    Env env(holder.vm);
    *length = 0;
    if (!env.value) return -1;
    auto id = method(env.value, holder.platform, "readKey", "(Ljava/lang/String;)[B");
    auto key = id ? env.value->NewStringUTF(scope) : nullptr;
    if (!healthy(env.value) || !key) return -1;
    auto result = static_cast<jbyteArray>(env.value->CallObjectMethod(holder.platform, id, key));
    env.value->DeleteLocalRef(key);
    if (!healthy(env.value) || !result) return -1;
    const auto size = env.value->GetArrayLength(result);
    const bool fits = size >= 0 && size_t(size) <= capacity;
    if (fits && size) env.value->GetByteArrayRegion(result, 0, size, reinterpret_cast<jbyte *>(out));
    env.value->DeleteLocalRef(result);
    if (!healthy(env.value) || !fits) return -1;
    *length = size_t(size);
    return 0;
}
int32_t write(void *pointer, const char *scope, const uint8_t *bytes, size_t size) {
    auto &holder = *static_cast<Holder *>(pointer);
    Env env(holder.vm);
    if (!env.value || size > 65536) return -1;
    auto id = method(env.value, holder.platform, "writeKey", "(Ljava/lang/String;[B)V");
    auto key = id ? env.value->NewStringUTF(scope) : nullptr;
    auto value = key ? netgo_jni_bytes(env.value, {reinterpret_cast<const char *>(bytes), size}) : nullptr;
    if (value) env.value->CallVoidMethod(holder.platform, id, key, value);
    env.value->DeleteLocalRef(key);
    env.value->DeleteLocalRef(value);
    return healthy(env.value) && value ? 0 : -1;
}
int32_t configure(void *pointer, const char *settings) {
    auto &holder = *static_cast<Holder *>(pointer);
    Env env(holder.vm);
    if (!env.value) return -1;
    auto id = method(env.value, holder.platform, "configureNative", "([B)J");
    auto value = id ? netgo_jni_bytes(env.value, settings) : nullptr;
    if (!healthy(env.value) || !value) return -1;
    const auto descriptor = env.value->CallLongMethod(holder.platform, id, value);
    env.value->DeleteLocalRef(value);
    return healthy(env.value) && descriptor >= 0 && descriptor <= INT32_MAX ? int32_t(descriptor) : -1;
}
int32_t protect(void *pointer, int32_t descriptor) {
    auto &holder = *static_cast<Holder *>(pointer);
    Env env(holder.vm);
    if (!env.value) return 0;
    auto id = method(env.value, holder.platform, "protectSocket", "(I)Z");
    if (!id) return 0;
    const auto result = env.value->CallBooleanMethod(holder.platform, id, descriptor);
    return healthy(env.value) && result ? 1 : 0;
}
struct Activity { JavaVM *vm; jobject object; };
int32_t active(void *pointer) {
    auto &activity = *static_cast<Activity *>(pointer);
    Env env(activity.vm);
    if (!env.value) return 0;
    auto id = method(env.value, activity.object, "controlActive", "()Z");
    if (!id) return 0;
    const auto result = env.value->CallBooleanMethod(activity.object, id);
    return healthy(env.value) && result ? 1 : 0;
}
}
extern "C" JNIEXPORT jlong JNICALL Java_org_netgo_runtime_Client_00024Companion_createNative(
    JNIEnv *env, jobject, jstring root, jobject platform) {
    try {
        auto holder = std::make_shared<Holder>();
        if (env->GetJavaVM(&holder->vm) != JNI_OK) return 0;
        holder->platform = env->NewGlobalRef(platform);
        if (!holder->platform) return 0;
        const auto path = netgo_jni_utf8(env, root);
        if (env->ExceptionCheck()) return 0;
        ng_platform_options options{sizeof(options), 1, holder.get(), read, write, configure, protect};
        const auto id = next.fetch_add(1);
        // Reserve the map entry before Rust starts borrowing the holder.
        std::map<jlong, std::shared_ptr<Holder>> pending{{id, holder}};
        if (ng_client_create(path.c_str(), &options, &holder->client)) return 0;
        std::lock_guard lock(registryMutex);
        registry.merge(pending);
        return id;
    } catch (...) {
        return 0;
    }
}
extern "C" JNIEXPORT jbyteArray JNICALL Java_org_netgo_runtime_Client_executeNative(
    JNIEnv *env, jobject, jlong handle, jstring input, jobject activity) {
    constexpr auto closed = R"({"error":"client_closed"})";
    constexpr auto failed = R"({"error":"native_operation_failed"})";
    try {
        auto holder = get(handle);
        if (!holder || holder->closing) return netgo_jni_bytes(env, closed);
        std::shared_lock lock(holder->mutex);
        if (holder->closing || !holder->client) return netgo_jni_bytes(env, closed);
        const auto request = netgo_jni_utf8(env, input);
        if (env->ExceptionCheck()) return nullptr;
        constexpr size_t capacity = 1024 * 1024;
        // Only the prefix returned by the SDK is initialized and read.
        std::unique_ptr<uint8_t[]> output(new uint8_t[capacity]);
        size_t size = 0;
        auto reference = activity ? env->NewGlobalRef(activity) : nullptr;
        if (activity && !reference) return nullptr;
        Activity probe{holder->vm, reference};
        ng_client_execute_with_active(holder->client, reinterpret_cast<const uint8_t *>(request.data()),
            request.size(), reference ? active : nullptr, &probe, output.get(), capacity, &size);
        if (reference) env->DeleteGlobalRef(reference);
        if (!size || size > capacity) return netgo_jni_bytes(env, failed);
        return netgo_jni_bytes(env, {reinterpret_cast<const char *>(output.get()), size});
    } catch (...) {
        return netgo_jni_bytes(env, failed);
    }
}
extern "C" JNIEXPORT void JNICALL Java_org_netgo_runtime_Client_cancelNative(JNIEnv *, jobject, jlong handle) {
    if (auto holder = get(handle)) {
        std::shared_lock lock(holder->mutex);
        if (holder->client) ng_client_cancel(holder->client);
    }
}
extern "C" JNIEXPORT jstring JNICALL Java_org_netgo_runtime_Client_closeNative(JNIEnv *env, jobject, jlong handle) {
    auto holder = get(handle);
    if (!holder) return env->NewStringUTF("");
    holder->closing = true;
    {
        std::shared_lock lock(holder->mutex);
        if (holder->client) ng_client_cancel(holder->client);
    }
    std::unique_lock lock(holder->mutex);
    // On failure leave the original handle available for a shutdown retry only.
    if (holder->client && ng_client_destroy(holder->client))
        return env->NewStringUTF("engine_cleanup_failed");
    holder->client = nullptr;
    std::lock_guard keep(registryMutex);
    registry.erase(handle);
    return env->NewStringUTF("");
}
#endif
