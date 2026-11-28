#pragma once
#include <exception>
#include <memory>
#include <string_view>
#include <nlohmann/json.hpp>

namespace netgo::remote {
// Shutdown must still release sessions and unregister the host after the
// normal activity flag is cleared. All platforms use the same bounded budget.
inline int cleanup_timeout(std::string_view method, std::string_view path, const char* body) noexcept {
 try {
  if (method == "DELETE") return 2000;
  if (method == "PUT" && path == "/netgo/v2/remote/host" && body && *body) {
   const auto value = nlohmann::json::parse(body);
   if (value.is_object() && value.contains("enabled") && value["enabled"].is_boolean() &&
       !value["enabled"].get<bool>()) return 2000;
  }
 } catch (...) {}
 return 0;
}

// The callback ABI needs maximum capacity up front: resizing by repeating a
// request could replay a mutation. Allocate lazily, without touching/zeroing
// all 4 MiB, and parse only the initialized prefix returned by the callback.
class ControlBuffer {
 std::unique_ptr<char[]> bytes_;
public:
 static constexpr size_t size() { return 4u << 20; }
 char* data() { if (!bytes_) bytes_.reset(new char[size()]); return bytes_.get(); }
};

// Retry transport failures only within the existing watchdog window. A rejected
// authorization, malformed response or cancelled operation remains terminal.
inline bool transient_control(const std::exception& error) {
 const std::string_view code(error.what());
 return code == "remote_control_failed" || code == "control_timeout" ||
        code == "control_unreachable" || code == "control_dns_failed" ||
        code == "control_tls_failed" || code == "ipc_failed" ||
        code == "context deadline exceeded" || code == "remote_busy" ||
        code == "control_unavailable" || code == "control_capacity_exceeded" ||
        code == "authentication_refresh_pending";
}
}
