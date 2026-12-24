#include "host_session.hpp"
#include "remote_dialogs.hpp"
#include "remote_status.hpp"
#include "host.hpp"
#include "remote_bridge.hpp"
#include "client.hpp"
#include <filesystem>
#include <memory>
#include <algorithm>
#include <stdexcept>
#include <sys/stat.h>

namespace netgo::desktop_linux {
void HostSession::run(const std::string& site, const std::string& socket,
                      const std::string& root, bool unattended, const Callbacks& callbacks) {
    struct Context {
        HostSession& session;
        const std::string& site;
        const std::string& socket;
        const Callbacks& callbacks;
        HostPlatform media;
    } bridge{*this, site, socket, callbacks, {}};
    try {
        auto caps = bridge.media.prepare(59, std::filesystem::path(root) / (callbacks.direct ? "direct-portal" : "portal-restore"),
                                         unattended || callbacks.portalRestore, [this] { return active_.load(); });
        auto folder = std::filesystem::path(root) / (callbacks.direct ? "DirectExchange" : "Exchange");
        std::filesystem::create_directories(folder);
        if (chmod(folder.c_str(), 0700) != 0) throw std::runtime_error("remote_exchange_permissions");
        ng_remote_host_options o{};
        o.struct_size = sizeof(o);
        o.abi_version = NG_REMOTE_HOST_ABI;
        o.site_id = site.c_str();
        o.platform = "linux";
        o.name = g_get_host_name();
        o.exchange_directory = folder.c_str();
        o.capabilities = caps;
        o.unattended = unattended;
        o.context = &bridge;
        o.active = [](void* p) -> int32_t {
            auto &b = *static_cast<Context*>(p);
            return b.session.active_ && (!b.callbacks.desktopAvailable || b.callbacks.desktopAvailable());
        };
        o.control = [](void* p, const char* method, const char* path, const char* body, const char* key,
                       char* output, size_t capacity, size_t* length) -> int32_t {
            auto& b = *static_cast<Context*>(p);
            return remoteControl(b.socket, b.site, b.session.active_, method, path, body, key, output, capacity, length);
        };
        o.consent = [](void* p, const char* user, uint32_t capabilities, int64_t *expires) -> int32_t {
            auto& b = *static_cast<Context*>(p);
            return requestConsent(b.callbacks.window, b.callbacks.dispatch,
                                  [&b] { return b.session.active_.load() && (!b.callbacks.desktopAvailable || b.callbacks.desktopAvailable()); },
                                  user, capabilities, b.callbacks.direct != nullptr, b.callbacks.directDevice, expires);
        };
        o.open = [](void* p, uint32_t capabilities, uint32_t* w, uint32_t* h, uint32_t* fps) -> int32_t {
            auto& b = *static_cast<Context*>(p);
            try { b.media.open(capabilities, *w, *h, *fps); return 0; }
            catch (const std::exception& e) { b.callbacks.status(e.what()); return -1; }
        };
        o.poll = [](void* p, uint32_t* kind, uint8_t* out, size_t capacity, size_t* length) -> int32_t {
            *kind = 5;
            return static_cast<Context*>(p)->media.poll(out, capacity, *length) ? 0 : -1;
        };
        o.request_keyframe = [](void* p) -> int32_t {
            static_cast<Context*>(p)->media.requestKeyframe();
            return 0;
        };
        o.input = [](void* p, const char* data, size_t size, int32_t (*active)(void*), void* activity) -> int32_t {
            try { return static_cast<Context*>(p)->media.input(Json::parse(data, data + size), [&] { return active(activity) != 0; }); }
            catch (const UnsupportedInput&) { return 1; }
            catch (...) { return -1; }
        };
        o.close = [](void* p) { static_cast<Context*>(p)->media.close(); };
        o.clipboard = [](void* p, int32_t set, const char* text, size_t size, char* out, size_t capacity,
                         size_t* length, int32_t (*active)(void*), void* activity) -> int32_t {
            auto& b = *static_cast<Context*>(p);
            try {
                auto value = remoteClipboard(b.callbacks.window, b.callbacks.dispatch,
                    [active, activity] { return active(activity) != 0; }, set != 0, std::string(text, size));
                if (value.size() > capacity) return -1;
                std::copy(value.begin(), value.end(), out);
                *length = value.size();
                return 0;
            } catch (...) { return -1; }
        };
        o.status = [](void* p, const char* code) {
            std::string text = code;
            if (text == "remote_host_unattended") text = "无人值守共享已开启；仅接受站点授权账号";
            else if (text == "remote_host_waiting") text = static_cast<Context*>(p)->callbacks.directDevice ?
                "共享已开启；已授权设备可免确认，其余连接需本机确认" : "共享已开启，连接需要本机确认";
            else if (text == "remote_host_connected") text = "正在共享桌面";
            static_cast<Context*>(p)->callbacks.status(netgo::remote::accessMessage(text));
        };
        ng_remote_host* raw = nullptr;
        const auto result = callbacks.direct
            ? ng_direct_host_create(&o, callbacks.direct, callbacks.bindAddress.c_str(), NG_DIRECT_PORT, &raw)
            : ng_remote_host_create(&o, &raw);
        if (result != 0) throw std::runtime_error(netgo::remote::accessMessage("remote_host_failed"));
        auto release = [this](ng_remote_host* value) {
            { std::lock_guard lock(mutex_); host_ = nullptr; }
            ng_remote_host_destroy(value);
        };
        std::unique_ptr<ng_remote_host, decltype(release)> host(raw, release);
        {
            std::lock_guard lock(mutex_);
            host_ = raw;
            if (!active_) ng_remote_host_cancel(raw);
        }
        ng_remote_host_run(raw);
    } catch (const std::exception& e) {
        callbacks.status(e.what());
        if (active_ && std::string(e.what()).starts_with("remote_portal_")) callbacks.permissionBlocked();
    }
}
}
