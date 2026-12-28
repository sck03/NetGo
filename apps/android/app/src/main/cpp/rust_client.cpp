#if NETGO_FULL
#include "netgo_sdk.h"
#include "jni_utf.hpp"
#include <atomic>
#include <map>
#include <memory>
#include <new>
#include <mutex>
#include <shared_mutex>
namespace {
struct Env {
    JavaVM *vm;
    JNIEnv *value = nullptr;
    bool attached = false;
    explicit Env(JavaVM *machine) : vm(machine) {
        if (vm->GetEnv(reinterpret_cast<void **>(&value), JNI_VERSION_1_6) != JNI_OK) {
            if (vm->AttachCurrentThread(&value, nullptr) == JNI_OK) attached = true;
        }
    }
    ~Env() { if (attached) vm->DetachCurrentThread(); }
};
bool healthy(JNIEnv *env) { if (!env || env->ExceptionCheck()) { if (env) env->ExceptionClear(); return false; } return true; }
struct Holder {
    JavaVM *vm = nullptr;
    jobject platform = nullptr;
    ng_client *client = nullptr;
    std::shared_mutex mutex;
    std::atomic_bool closing{false};
    ~Holder() { Env env(vm); if (platform && env.value) env.value->DeleteGlobalRef(platform); }
};
std::mutex registryMutex;
std::map<jlong, std::shared_ptr<Holder>> registry, retained;
std::atomic_llong next{1};
std::shared_ptr<Holder> get(jlong id) { std::lock_guard lock(registryMutex); auto found = registry.find(id); if(found!=registry.end())return found->second;auto kept=retained.find(id);return kept==retained.end()?nullptr:kept->second; }
jmethodID method(JNIEnv *env, jobject object, const char *name, const char *signature) {
    auto type = env->GetObjectClass(object); if (!type) return nullptr;
    auto id = env->GetMethodID(type, name, signature); env->DeleteLocalRef(type); return id;
}
int32_t read(void *pointer, const char *scope, uint8_t *out, size_t capacity, size_t *length) {
    auto &holder = *static_cast<Holder *>(pointer); Env env(holder.vm); *length = 0; if (!env.value) return -1;
    auto id = method(env.value, holder.platform, "readKey", "(Ljava/lang/String;)[B"); if (!id || !healthy(env.value)) return -1;
    auto key = env.value->NewStringUTF(scope); auto result = static_cast<jbyteArray>(env.value->CallObjectMethod(holder.platform, id, key)); env.value->DeleteLocalRef(key);
    if (!healthy(env.value) || !result) return -1; auto size = env.value->GetArrayLength(result);
    if (size < 0 || size_t(size) > capacity) { env.value->DeleteLocalRef(result); return -1; }
    env.value->GetByteArrayRegion(result, 0, size, reinterpret_cast<jbyte *>(out)); env.value->DeleteLocalRef(result); if (!healthy(env.value)) return -1; *length = size_t(size); return 0;
}
int32_t write(void *pointer, const char *scope, const uint8_t *bytes, size_t size) {
    auto &holder = *static_cast<Holder *>(pointer); Env env(holder.vm); if (!env.value || size > 65536) return -1;
    auto id = method(env.value, holder.platform, "writeKey", "(Ljava/lang/String;[B)V"); if (!id || !healthy(env.value)) return -1;
    auto key = env.value->NewStringUTF(scope); auto value = env.value->NewByteArray(jsize(size)); if (!key || !value) return -1;
    env.value->SetByteArrayRegion(value, 0, jsize(size), reinterpret_cast<const jbyte *>(bytes)); env.value->CallVoidMethod(holder.platform, id, key, value);
    env.value->DeleteLocalRef(key); env.value->DeleteLocalRef(value); return healthy(env.value) ? 0 : -1;
}
int32_t configure(void *pointer, const char *settings) {
    auto &holder = *static_cast<Holder *>(pointer); Env env(holder.vm); if (!env.value) return -1;
    auto id = method(env.value, holder.platform, "configureNative", "(Ljava/lang/String;)J"); if (!id || !healthy(env.value)) return -1;
    auto value = netgo_jni_json(env.value, settings); const auto descriptor = env.value->CallLongMethod(holder.platform, id, value); env.value->DeleteLocalRef(value);
    return healthy(env.value) && descriptor >= 0 && descriptor <= INT32_MAX ? int32_t(descriptor) : -1;
}
int32_t protect(void *pointer, int32_t descriptor) {
    auto &holder = *static_cast<Holder *>(pointer); Env env(holder.vm); if (!env.value) return 0;
    auto id = method(env.value, holder.platform, "protectSocket", "(I)Z"); if (!id || !healthy(env.value)) return 0;
    const auto result = env.value->CallBooleanMethod(holder.platform, id, descriptor); return healthy(env.value) && result ? 1 : 0;
}
struct Activity { JavaVM *vm; jobject object; };
int32_t active(void *pointer) { auto &activity = *static_cast<Activity *>(pointer); Env env(activity.vm); if (!env.value) return 0;
    auto id = method(env.value, activity.object, "controlActive", "()Z"); if (!id || !healthy(env.value)) return 0;
    const auto result = env.value->CallBooleanMethod(activity.object, id); return healthy(env.value) && result ? 1 : 0; }
}
extern "C" JNIEXPORT jlong JNICALL Java_org_netgo_runtime_Client_00024Companion_createNative(JNIEnv *env, jobject, jstring root, jobject platform) {
    try { auto holder = std::make_shared<Holder>(); env->GetJavaVM(&holder->vm); holder->platform = env->NewGlobalRef(platform); if (!holder->platform) return 0;
        ng_platform_options options{sizeof(options), 1, holder.get(), read, write, configure, protect}; const auto path = netgo_jni_utf8(env, root);
        if (ng_client_create(path.c_str(), &options, &holder->client)) return 0; const auto id = next.fetch_add(1); std::lock_guard lock(registryMutex); registry[id] = holder; return id;
    } catch (...) { return 0; }
}
extern "C" JNIEXPORT jstring JNICALL Java_org_netgo_runtime_Client_executeNative(JNIEnv *env, jobject, jlong handle, jstring input, jobject activity) {
    auto holder = get(handle); if (!holder) return env->NewStringUTF("{\"error\":\"client_closed\"}");
    std::shared_lock lock(holder->mutex); if (holder->closing || !holder->client) return env->NewStringUTF("{\"error\":\"client_closed\"}");
    const auto request = netgo_jni_utf8(env, input); constexpr size_t capacity = 1024 * 1024;
    // Only the prefix returned by the SDK is initialized and read.
    std::unique_ptr<uint8_t[]> output(new (std::nothrow) uint8_t[capacity]);
    if (!output) return env->NewStringUTF("{\"error\":\"native_operation_failed\"}");
    size_t size = 0;
    jobject reference = activity ? env->NewGlobalRef(activity) : nullptr; Activity probe{holder->vm, reference};
    ng_client_execute_with_active(holder->client, reinterpret_cast<const uint8_t *>(request.data()), request.size(), reference ? active : nullptr, &probe, output.get(), capacity, &size);
    if (reference) env->DeleteGlobalRef(reference); if (!size || size > capacity) return env->NewStringUTF("{\"error\":\"native_operation_failed\"}");
    return netgo_jni_json(env, std::string(reinterpret_cast<char *>(output.get()), size));
}
extern "C" JNIEXPORT void JNICALL Java_org_netgo_runtime_Client_cancelNative(JNIEnv *, jobject, jlong handle) { if (auto holder = get(handle)) { std::shared_lock lock(holder->mutex); if (holder->client) ng_client_cancel(holder->client); } }
extern "C" JNIEXPORT jstring JNICALL Java_org_netgo_runtime_Client_closeNative(JNIEnv *env, jobject, jlong handle) {
    auto holder = get(handle); if (!holder) return env->NewStringUTF(""); holder->closing = true; {std::shared_lock lock(holder->mutex);if (holder->client) ng_client_cancel(holder->client);}
    { std::lock_guard lock(registryMutex); registry.erase(handle); }
    std::unique_lock lock(holder->mutex); if (holder->client && ng_client_destroy(holder->client)) { std::lock_guard keep(registryMutex); retained[handle] = holder; return env->NewStringUTF("engine_cleanup_failed"); }
    holder->client = nullptr;{std::lock_guard keep(registryMutex);retained.erase(handle);}return env->NewStringUTF("");
}
#endif
