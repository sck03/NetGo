#include "direct_device.hpp"
#include "startup.hpp"
#include <array>
#include <cerrno>
#include <cstring>
#include <fcntl.h>
#include <ifaddrs.h>
#include <netdb.h>
#include <stdexcept>
#include <sys/stat.h>
#include <unistd.h>

namespace netgo::desktop_linux {
namespace {
const char *fileName(const char *name) {
    if (!std::strcmp(name, "direct-v1/identity")) return "identity.bin";
    if (!std::strcmp(name, "direct-v3/approved-devices")) return "trusted-devices.json";
    throw std::runtime_error("invalid_direct_storage_item");
}
struct FD { int value; ~FD() { if (value >= 0) ::close(value); } };
}
DirectDevice::DirectDevice(const std::filesystem::path &root) {
    std::filesystem::create_directories(root.parent_path());
    if (::mkdir(root.c_str(), 0700) && errno != EEXIST) throw std::runtime_error("无法创建直连身份目录");
    struct stat info{};
    if (lstat(root.c_str(), &info) || !S_ISDIR(info.st_mode) || info.st_uid != geteuid())
        throw std::runtime_error("直连身份目录必须属于当前用户且不能是链接");
    if (chmod(root.c_str(), 0700)) throw std::runtime_error("无法保护直连身份目录");
    directory_ = open(root.c_str(), O_RDONLY | O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC);
    if (directory_ < 0) throw std::runtime_error("无法读取直连身份目录");
    ng_direct_device_options o{}; o.struct_size = sizeof(o); o.abi_version = NG_DIRECT_DEVICE_ABI; o.context = this;
    o.read = [](void *p, const char *name, uint8_t *out, size_t capacity, size_t *size) -> int32_t {
        try { auto value = static_cast<DirectDevice *>(p)->read(name, capacity);
              std::memcpy(out, value.data(), value.size()); *size = value.size(); return 0; } catch (...) { return -1; }
    };
    o.write = [](void *p, const char *name, const uint8_t *data, size_t size) -> int32_t {
        try { static_cast<DirectDevice *>(p)->write(name, data, size); return 0; } catch (...) { return -1; }
    };
    o.startup = [](void *, int32_t enabled) -> int32_t {
        try { configureDirectStartup(enabled); return 0; } catch (...) { return -1; }
    };
    ng_direct_device *raw = nullptr;
    if (ng_direct_device_create(&o, &raw)) { ::close(directory_); directory_ = -1; throw std::runtime_error("直连身份或授权存储不可用，请检查文件权限；身份不会自动重置"); }
    device_.reset(raw);
}
DirectDevice::~DirectDevice() {
    device_.reset();
    if (desktop_) g_object_unref(desktop_);
    if (directory_ >= 0) ::close(directory_);
}
std::string DirectDevice::read(const char *name, size_t capacity) {
    FD fd{openat(directory_, fileName(name), O_RDONLY | O_NOFOLLOW | O_CLOEXEC)};
    if (fd.value < 0) {
        if (errno == ENOENT) return {};
        throw std::runtime_error("direct_storage_read_failed");
    }
    struct stat info{};
    if (fstat(fd.value, &info) || !S_ISREG(info.st_mode) || info.st_uid != geteuid() || info.st_nlink != 1 ||
        (info.st_mode & 077) || info.st_size < 0 || uint64_t(info.st_size) > capacity)
        throw std::runtime_error("direct_storage_permissions");
    std::string value(size_t(info.st_size), '\0'); size_t offset = 0;
    while (offset < value.size()) {
        auto n = ::read(fd.value, value.data() + offset, value.size() - offset);
        if (n < 0 && errno == EINTR) continue;
        if (n <= 0) throw std::runtime_error("direct_storage_read_failed");
        offset += size_t(n);
    }
    return value;
}
void DirectDevice::write(const char *name, const uint8_t *data, size_t size) {
    const auto *target = fileName(name);
    if (!size) {
        if (unlinkat(directory_, target, 0) && errno != ENOENT) throw std::runtime_error("direct_storage_remove_failed");
        if (fsync(directory_)) throw std::runtime_error("direct_storage_sync_failed");
        return;
    }
    const auto temporary = std::string(target) + ".new-" + std::to_string(getpid()) + "-" + std::to_string(g_get_monotonic_time());
    FD fd{openat(directory_, temporary.c_str(), O_WRONLY | O_CREAT | O_EXCL | O_NOFOLLOW | O_CLOEXEC, 0600)};
    if (fd.value < 0) throw std::runtime_error("direct_storage_write_failed");
    try {
        size_t offset = 0;
        while (offset < size) {
            auto n = ::write(fd.value, data + offset, size - offset);
            if (n < 0 && errno == EINTR) continue;
            if (n <= 0) throw std::runtime_error("direct_storage_write_failed");
            offset += size_t(n);
        }
        if (fsync(fd.value)) throw std::runtime_error("direct_storage_sync_failed");
        if (!std::strcmp(target, "identity.bin")) {
            if (linkat(directory_, temporary.c_str(), directory_, target, 0)) throw std::runtime_error("direct_identity_already_exists");
            if (unlinkat(directory_, temporary.c_str(), 0)) throw std::runtime_error("direct_storage_remove_failed");
        } else if (renameat(directory_, temporary.c_str(), directory_, target)) throw std::runtime_error("direct_storage_rename_failed");
        if (fsync(directory_)) throw std::runtime_error("direct_storage_sync_failed");
    } catch (...) { unlinkat(directory_, temporary.c_str(), 0); throw; }
}
nlohmann::json DirectDevice::snapshot() const {
    std::array<char, NG_DIRECT_DEVICE_SNAPSHOT_SIZE> out{}; size_t size = 0;
    if (ng_direct_device_snapshot(policy(), out.data(), out.size(), &size)) throw std::runtime_error("无法读取直连授权");
    return nlohmann::json::parse(out.data(), out.data() + size);
}
void DirectDevice::observeDesktop() {
    GError *error = nullptr;
    auto *bus = g_bus_get_sync(G_BUS_TYPE_SYSTEM, nullptr, &error);
    if (error) g_error_free(error);
    if (!bus) return;
    error = nullptr;
    auto *reply = g_dbus_connection_call_sync(bus, "org.freedesktop.login1", "/org/freedesktop/login1",
        "org.freedesktop.login1.Manager", "GetSessionByPID", g_variant_new("(u)", uint32_t(getpid())),
        G_VARIANT_TYPE("(o)"), G_DBUS_CALL_FLAGS_NONE, 1000, nullptr, &error);
    if (reply) {
        const char *path = nullptr; g_variant_get(reply, "(&o)", &path);
        desktop_ = g_dbus_proxy_new_sync(bus, G_DBUS_PROXY_FLAGS_NONE, nullptr, "org.freedesktop.login1", path,
            "org.freedesktop.login1.Session", nullptr, &error);
        g_variant_unref(reply);
    }
    if (error) g_error_free(error);
    g_object_unref(bus);
}
bool DirectDevice::desktopAvailable() {
    std::call_once(desktopOnce_, [this] { observeDesktop(); });
    if (!desktop_) return false;
    auto *locked = g_dbus_proxy_get_cached_property(desktop_, "LockedHint");
    auto *active = g_dbus_proxy_get_cached_property(desktop_, "Active");
    auto *type = g_dbus_proxy_get_cached_property(desktop_, "Type");
    const bool available = locked && active && type && g_variant_is_of_type(locked, G_VARIANT_TYPE_BOOLEAN) &&
        g_variant_is_of_type(active, G_VARIANT_TYPE_BOOLEAN) && g_variant_is_of_type(type, G_VARIANT_TYPE_STRING) &&
        !g_variant_get_boolean(locked) && g_variant_get_boolean(active) &&
        (std::strcmp(g_variant_get_string(type, nullptr), "x11") == 0 || std::strcmp(g_variant_get_string(type, nullptr), "wayland") == 0);
    if (locked) g_variant_unref(locked);
    if (active) g_variant_unref(active);
    if (type) g_variant_unref(type);
    return available;
}
bool DirectDevice::addressAvailable(const std::string &address) {
    ifaddrs *raw = nullptr; if (getifaddrs(&raw)) return false;
    std::unique_ptr<ifaddrs, decltype(&freeifaddrs)> list(raw, freeifaddrs);
    for (auto *item = raw; item; item = item->ifa_next) {
        if (!item->ifa_addr) continue;
        const auto family = item->ifa_addr->sa_family;
        if (family != AF_INET && family != AF_INET6) continue;
        char text[NI_MAXHOST]{};
        if (!getnameinfo(item->ifa_addr, family == AF_INET ? sizeof(sockaddr_in) : sizeof(sockaddr_in6),
                         text, sizeof(text), nullptr, 0, NI_NUMERICHOST) && address == text) return true;
    }
    return false;
}
}
