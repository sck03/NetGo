#pragma once
#include "netgo_remote_device.h"
#include <nlohmann/json.hpp>
#include <filesystem>
#include <memory>
#include <mutex>
#include <gio/gio.h>
namespace netgo::desktop_linux {
class DirectDevice {
    int directory_ = -1;
    std::unique_ptr<ng_direct_device, decltype(&ng_direct_device_destroy)> device_{nullptr, ng_direct_device_destroy};
    std::once_flag desktopOnce_;
    GDBusProxy *desktop_ = nullptr;
    void observeDesktop();
    std::string read(const char *name, size_t capacity);
    void write(const char *name, const uint8_t *data, size_t size);
public:
    explicit DirectDevice(const std::filesystem::path &root);
    ~DirectDevice();
    ng_direct_device *policy() const { return device_.get(); }
    const ng_direct_identity *key() const { return ng_direct_device_identity(policy()); }
    nlohmann::json snapshot() const;
    bool desktopAvailable();
    static bool addressAvailable(const std::string &address);
};
}
