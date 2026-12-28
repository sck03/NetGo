#include <jni.h>
#include "netgo_remote_direct.h"
#include "netgo_remote.h"
#include <nlohmann/json.hpp>
#include <atomic>
#include <memory>
#include <mutex>
#include <thread>
#include <unordered_map>
#include "remote_input.hpp"
#include <cstring>
#include <array>
#include "jni_utf.hpp"
static void clear_seed(std::array<uint8_t,32> &seed){volatile uint8_t *p=seed.data();for(size_t i=0;i<seed.size();++i)p[i]=0;}

extern "C" JNIEXPORT jboolean JNICALL Java_org_netgo_client_NativeRemote_00024Companion_fileNameValidNative(
    JNIEnv *env, jobject, jbyteArray name) {
    if (!name) return JNI_FALSE;
    const auto size = env->GetArrayLength(name);
    if (size <= 0 || size > 180) return JNI_FALSE;
    std::array<char, 180> value{};
    env->GetByteArrayRegion(name, 0, size, reinterpret_cast<jbyte *>(value.data()));
    if (env->ExceptionCheck()) return JNI_FALSE;
    return ng_remote_file_name_valid(value.data(), size) ? JNI_TRUE : JNI_FALSE;
}

namespace {
using Json = nlohmann::json;
struct Env {
    JavaVM *vm;
    JNIEnv *value = nullptr;
    bool detach = false;
    explicit Env(JavaVM *v) : vm(v) {
        if (vm->GetEnv(reinterpret_cast<void **>(&value), JNI_VERSION_1_6) != JNI_OK) {
            if (vm->AttachCurrentThread(&value, nullptr) == JNI_OK)
                detach = true;
            else
                value = nullptr;
        }
    }
    ~Env() {
        if (detach)
            vm->DetachCurrentThread();
    }
};
std::mutex identityMutex;
std::unique_ptr<ng_direct_identity, decltype(&ng_direct_identity_destroy)> identity(nullptr, ng_direct_identity_destroy);
ng_direct_identity *directIdentity() { std::lock_guard lock(identityMutex); return identity.get(); }
struct Session {
    bool direct = false;
    JavaVM *vm = nullptr;
    jobject object = nullptr;
    jmethodID videoMethod = nullptr, videoReadyMethod = nullptr, audioMethod = nullptr;
    std::string site, host;
    uint32_t capabilities = NG_REMOTE_VIEW;
    std::atomic_bool active = true;
    std::mutex mutex;
    ng_remote_client *client = nullptr;
    netgo::remote::InputQueue inputs;
};
std::mutex registryMutex;
std::unordered_map<jlong, std::shared_ptr<Session>> sessions;
std::atomic<jlong> next{1};
std::shared_ptr<Session> get(jlong handle) {
    std::lock_guard lock(registryMutex);
    auto found = sessions.find(handle);
    return found == sessions.end() ? nullptr : found->second;
}
bool healthy(JNIEnv *env) {
    if (env->ExceptionCheck()) {
        env->ExceptionClear();
        return false;
    }
    return true;
}
std::string text(JNIEnv *env, jstring value) {
    return netgo_jni_utf8(env,value);
}
jmethodID method(JNIEnv *env, Session &s, const char *name, const char *signature) {
    auto type = env->GetObjectClass(s.object);
    if (!type)
        return nullptr;
    auto result = env->GetMethodID(type, name, signature);
    env->DeleteLocalRef(type);
    return result;
}
void status(Session &s, const char *code) {
    Env env(s.vm);
    if (!env.value || !s.active)
        return;
    auto id = method(env.value, s, "onStatus", "(Ljava/lang/String;)V");
    auto value = env.value->NewStringUTF(code);
    if (id && value)
        env.value->CallVoidMethod(s.object, id, value);
    if (value)
        env.value->DeleteLocalRef(value);
    healthy(env.value);
}
int32_t control(void *context, const char *action, const char *path, const char *body, const char *key,
                char *output, size_t capacity, size_t *length) {
    auto &s = *static_cast<Session *>(context);
    Env env(s.vm);
    if (!env.value)
        return -1;
    auto id = method(env.value, s, "control",
                     "(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;I)[B");
    if (!id || !healthy(env.value))
        return -1;
    auto a = env.value->NewStringUTF(action), p = env.value->NewStringUTF(path),
         b = *body ? netgo_jni_json(env.value,body) : env.value->NewStringUTF(""), k = env.value->NewStringUTF(key);
    const auto cleanup = ng_remote_control_cleanup_timeout(action, path, body);
    auto result = static_cast<jbyteArray>(env.value->CallObjectMethod(s.object, id, a, p, b, k, jint(cleanup)));
    for (auto value : {a, p, b, k})
        if (value)
            env.value->DeleteLocalRef(value);
    if (!healthy(env.value) || !result)
        return -1;
    auto size = env.value->GetArrayLength(result);
    int32_t ok = -1;
    if (size > 0 && size_t(size) <= capacity) {
        env.value->GetByteArrayRegion(result, 0, size, reinterpret_cast<jbyte *>(output));
        *length = size_t(size);
        ok = healthy(env.value) ? 0 : -1;
    }
    env.value->DeleteLocalRef(result);
    return ok;
}
int32_t sign(void *context, const uint8_t *bytes, size_t size, uint8_t output[64]) {
    auto &s = *static_cast<Session *>(context);
    Env env(s.vm);
    if (!env.value)
        return -1;
    auto id = method(env.value, s, "sign", "([B)[B");
    if (!id || !healthy(env.value))
        return -1;
    auto input = env.value->NewByteArray(jsize(size));
    if (!input)
        return -1;
    env.value->SetByteArrayRegion(input, 0, jsize(size), reinterpret_cast<const jbyte *>(bytes));
    auto result = static_cast<jbyteArray>(env.value->CallObjectMethod(s.object, id, input));
    env.value->DeleteLocalRef(input);
    if (!healthy(env.value) || !result)
        return -1;
    bool ok = env.value->GetArrayLength(result) == 64;
    if (ok)
        env.value->GetByteArrayRegion(result, 0, 64, reinterpret_cast<jbyte *>(output));
    env.value->DeleteLocalRef(result);
    return ok && healthy(env.value) ? 0 : -1;
}
int32_t packet(Session &s, const char *name, const uint8_t *bytes, size_t size, int64_t stamp) {
    Env env(s.vm);
    if (!env.value || !s.active)
        return -1;
    bool video = std::strcmp(name, "onVideo") == 0;
    auto id = video ? s.videoMethod : s.audioMethod;
    if (!id || !healthy(env.value))
        return -1;
    if (video) {
        const auto readiness = env.value->CallIntMethod(s.object, s.videoReadyMethod);
        if (!healthy(env.value)) return NG_REMOTE_VIDEO_FAILED;
        if (readiness != NG_REMOTE_VIDEO_ACCEPTED) return readiness;
    }
    auto data = env.value->NewByteArray(jsize(size));
    if (!data)
        return -1;
    env.value->SetByteArrayRegion(data, 0, jsize(size), reinterpret_cast<const jbyte *>(bytes));
    auto result = video ? env.value->CallIntMethod(s.object, id, data, jlong(stamp))
                        : (env.value->CallBooleanMethod(s.object, id, data) ? 0 : -1);
    env.value->DeleteLocalRef(data);
    return healthy(env.value) ? result : -1;
}
void run(jlong handle, std::shared_ptr<Session> s) {
    // Keep the worker attached for its lifetime. Callback Env instances borrow
    // this attachment; other native threads still attach/detach independently.
    Env worker(s->vm);
    ng_remote_client_options o{};
    o.struct_size = sizeof(o);
    o.abi_version = NG_REMOTE_CLIENT_ABI;
    o.site_id = s->site.c_str();
    o.host_id = s->host.c_str();
    o.capabilities = s->capabilities;
    o.context = s.get();
    o.active = [](void *p) -> int32_t { return static_cast<Session *>(p)->active ? 1 : 0; };
    o.control = control;
    o.sign = sign;
    o.input = [](void *p, char *output, size_t capacity, size_t *length) -> int32_t {
        return static_cast<Session *>(p)->inputs.read(output, capacity, length);
    };
    o.event = [](void *p, const char *text) {
        auto &s = *static_cast<Session *>(p);
        Env env(s.vm);
        if (!env.value)
            return;
        auto id = method(env.value, s, "onEvent", "([B)V");
        auto size = std::strlen(text);
        auto bytes = env.value->NewByteArray(jsize(size));
        if (id && bytes) {
            env.value->SetByteArrayRegion(bytes, 0, jsize(size), reinterpret_cast<const jbyte *>(text));
            env.value->CallVoidMethod(s.object, id, bytes);
        }
        if (bytes)
            env.value->DeleteLocalRef(bytes);
        healthy(env.value);
    };
    o.format = [](void *p, uint32_t w, uint32_t h, uint32_t rate, uint32_t caps) -> int32_t {
        auto &s = *static_cast<Session *>(p);
        Env env(s.vm);
        if (!env.value || !s.active)
            return -1;
        auto id = method(env.value, s, "onFormat", "(IIII)Z");
        if (!id || !healthy(env.value))
            return -1;
        auto ok = env.value->CallBooleanMethod(s.object, id, jint(w), jint(h), jint(rate), jint(caps));
        return healthy(env.value) && ok ? 0 : -1;
    };
    o.video = [](void *p, const uint8_t *bytes, size_t size, int64_t stamp) -> int32_t {
        return packet(*static_cast<Session *>(p), "onVideo", bytes, size, stamp);
    };
    o.audio = [](void *p, const uint8_t *bytes, size_t size) -> int32_t {
        return packet(*static_cast<Session *>(p), "onAudio", bytes, size, 0);
    };
    o.status = [](void *p, const char *code) { status(*static_cast<Session *>(p), code); };
    ng_remote_client *client = nullptr;
    if (s->active) {
        const int result = s->direct ? ng_direct_client_create(&o, directIdentity(), s->host.c_str(), &client)
                                     : ng_remote_client_create(&o, &client);
        if (result) status(*s, s->direct ? "remote_invalid_invitation" : "remote_client_failed");
    }
    if (client) {
        {
            std::lock_guard lock(s->mutex);
            s->client = client;
        }
        ng_remote_client_run(client);
        {
            std::lock_guard lock(s->mutex);
            s->client = nullptr;
        }
        ng_remote_client_destroy(client);
    }
    s->active = false;
    Env env(s->vm);
    if (env.value) {
        auto id = method(env.value, *s, "onClosed", "()V");
        if (id)
            env.value->CallVoidMethod(s->object, id);
        healthy(env.value);
        env.value->DeleteGlobalRef(s->object);
        s->object = nullptr;
    }
    std::lock_guard lock(registryMutex);
    sessions.erase(handle);
}
} // namespace
extern "C" JNIEXPORT jboolean JNICALL Java_org_netgo_client_NativeRemote_00024Companion_initializeIdentityNative(
    JNIEnv *env, jobject, jbyteArray bytes) {
    if (!bytes || env->GetArrayLength(bytes) != 32) return JNI_FALSE;
    std::array<uint8_t, 32> seed{};
    env->GetByteArrayRegion(bytes, 0, 32, reinterpret_cast<jbyte *>(seed.data()));
    if (env->ExceptionCheck()) { clear_seed(seed); return JNI_FALSE; }
    std::unique_ptr<ng_direct_identity, decltype(&ng_direct_identity_destroy)> candidate(
        ng_direct_identity_create(seed.data(), seed.size()), ng_direct_identity_destroy);
    clear_seed(seed);
    if (!candidate) return JNI_FALSE;
    std::lock_guard lock(identityMutex);
    if (identity) return std::strcmp(ng_direct_public_code(identity.get()), ng_direct_public_code(candidate.get())) == 0;
    identity = std::move(candidate); return JNI_TRUE;
}
extern "C" JNIEXPORT jstring JNICALL Java_org_netgo_client_NativeRemote_00024Companion_deviceCodeNative(
    JNIEnv *env, jobject) {
    const auto *code = ng_direct_public_code(directIdentity());
    return env->NewStringUTF(code ? code : "");
}
extern "C" JNIEXPORT jstring JNICALL Java_org_netgo_client_NativeRemote_00024Companion_invitationAddressNative(
    JNIEnv *env, jobject, jstring invitation) {
    try {
        char address[46]{};
        if (ng_direct_invitation_address(directIdentity(), text(env, invitation).c_str(), address, sizeof(address)))
            return nullptr;
        return env->NewStringUTF(address);
    } catch (...) { return nullptr; }
}
extern "C" JNIEXPORT jlong JNICALL Java_org_netgo_client_NativeRemote_startNative(JNIEnv *env, jobject object,
                                                                                  jstring site,
                                                                                  jstring host, jint capabilities, jboolean direct) {
    try {
        if (direct && !directIdentity()) return 0;
        if ((capabilities & ~NG_REMOTE_ALL_CAPABILITIES) != 0 || !(capabilities & NG_REMOTE_VIEW)) return 0;
        auto s = std::make_shared<Session>();
        s->capabilities = uint32_t(capabilities);
        env->GetJavaVM(&s->vm);
        s->object = env->NewGlobalRef(object);
        s->direct = direct;
        s->site = text(env, site);
        s->host = text(env, host);
        if (s->object) {
            s->videoMethod = method(env, *s, "onVideo", "([BJ)I");
            s->videoReadyMethod = method(env, *s, "onVideoReady", "()I");
            s->audioMethod = method(env, *s, "onAudio", "([B)Z");
        }
        if (!healthy(env) || !s->object || !s->videoMethod || !s->videoReadyMethod || !s->audioMethod || s->site.empty() != s->direct || s->site.size() > 63 || s->host.empty() || s->host.size() > 128) {
            if (s->object)
                env->DeleteGlobalRef(s->object);
            return 0;
        }
        auto handle = next.fetch_add(1);
        {
            std::lock_guard lock(registryMutex);
            sessions.emplace(handle, s);
        }
        try {
            std::thread(run, handle, s).detach();
        } catch (...) {
            std::lock_guard lock(registryMutex);
            sessions.erase(handle);
            env->DeleteGlobalRef(s->object);
            return 0;
        }
        return handle;
    } catch (...) {
        return 0;
    }
}
extern "C" JNIEXPORT void JNICALL Java_org_netgo_client_NativeRemote_cancelNative(JNIEnv *, jobject,
                                                                                  jlong handle) {
    auto s = get(handle);
    if (!s)
        return;
    s->active = false;
    std::lock_guard lock(s->mutex);
    if (s->client)
        ng_remote_client_cancel(s->client);
    s->inputs.clear();
}
extern "C" JNIEXPORT jint JNICALL Java_org_netgo_client_NativeRemote_00024Companion_textLimitNative(JNIEnv *, jobject) {
    return jint(netgo::remote::input_text_limit);
}
extern "C" JNIEXPORT jboolean JNICALL Java_org_netgo_client_NativeRemote_inputNative(JNIEnv *env, jobject,
                                                                                 jlong handle,
                                                                                 jbyteArray value) {
    try {
        auto s = get(handle);
        if (!s || !s->active || !value)
            return JNI_FALSE;
        auto size = env->GetArrayLength(value);
        if (size <= 0 || size > jint(netgo::remote::input_batch_limit))
            return JNI_FALSE;
        std::string input(size_t(size), '\0');
        env->GetByteArrayRegion(value, 0, size, reinterpret_cast<jbyte *>(input.data()));
        if (!healthy(env))
            return JNI_FALSE;
        auto event = Json::parse(input);
        std::lock_guard lock(s->mutex);
        return (event.is_array() ? s->inputs.push_batch(std::move(event)) : s->inputs.push(std::move(event))) ? JNI_TRUE : JNI_FALSE;
    } catch (...) {
        return JNI_FALSE;
    }
}
extern "C" JNIEXPORT jboolean JNICALL Java_org_netgo_client_NativeRemote_commandNative(JNIEnv *env, jobject,
                                                                                       jlong handle,
                                                                                       jbyteArray value) {
    try {
        auto s = get(handle);
        if (!s || !s->active || !value)
            return false;
        auto size = env->GetArrayLength(value);
        if (size <= 0 || size > 65536)
            return false;
        std::string text(size_t(size), '\0');
        env->GetByteArrayRegion(value, 0, size, reinterpret_cast<jbyte *>(text.data()));
        if (!healthy(env))
            return false;
        std::lock_guard lock(s->mutex);
        return s->client && ng_remote_client_command(s->client, text.data(), text.size()) == 0;
    } catch (...) {
        return false;
    }
}
