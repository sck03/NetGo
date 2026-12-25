#include "direct_device.hpp"
#include "startup.hpp"
#include "netgo_remote.h"
#include <iostream>
#include <map>

namespace {
std::map<std::string, std::string> vault;
bool loginItem{}, failWrite{}, failLogin{};
void check(bool ok, const char *message) {
    if (!ok) { std::cerr << message << std::endl; std::abort(); }
}
template<class F> void mustFail(F action) {
    try { action(); } catch (const netgo::Error &) { return; }
    check(false, "failed operation reported success");
}
}
namespace netgo {
std::string credentialRead(const std::string &name) { return vault[name]; }
void credentialWrite(const std::string &name, const std::string &value) {
    if (failWrite) throw Error("write");
    vault[name] = value;
}
void credentialDelete(const std::string &name) { vault.erase(name); }
void directStartup(bool value) {
    if (failLogin) throw Error("startup");
    loginItem = value;
}
void wipe(std::string &value) { value.clear(); }
std::filesystem::path dataRoot() { std::abort(); }
void secureDirectory(const std::filesystem::path &) { std::abort(); }
std::string readFile(const std::filesystem::path &, size_t) { std::abort(); }
void atomicFile(const std::filesystem::path &, const std::string &) { std::abort(); }
}
int main() {
    using netgo::desktop::DirectDevice;
    constexpr uint32_t view = NG_REMOTE_VIEW, control = view | NG_REMOTE_INPUT;
    const std::string ip = "192.0.2.1";
    const std::string a(43, 'A'), b(43, 'B');
    DirectDevice device;
    check(device.trusted().empty() && !device.permits(a, view), "implicit trust");
    check(device.invitation(ip, "203.0.113.2@30500") == "NGD1@203.0.113.2@30500@" + device.code(), "mapped invitation");
    check(device.invitation(ip, "2001:db8::1@30500") == "NGD1@2001:db8::1@30500@" + device.code(), "mapped IPv6");
    for (auto bad : {"0.0.0.0@29991", "example.com@443", "192.0.2.1@65536", "192.0.2.1@1x", "192.0.2.1"})
        mustFail([&] { device.invitation(ip, bad); });
    mustFail([&] { device.setResume(ip); });
    mustFail([&] { device.remember(device.code(), view, 1); });
    mustFail([&] { device.remember(a, 0, 1); });
    mustFail([&] { device.remember(a, view | 64, 1); });
    mustFail([&] { device.remember(a, view, 0); });
    device.remember(a, control, 1);
    DirectDevice loaded;
    check(device.code() == loaded.code() && loaded.permits(a, control) && loaded.permits(a, view), "restore grant");
    check(!loaded.permits(b, view) && !loaded.permits(a, control | NG_REMOTE_AUDIO) && !loaded.permits(a, 0), "grant scope");
    const auto limited = loaded.savedAccess(a, NG_REMOTE_ALL_CAPABILITIES);
    check(limited && limited->caps == control && limited->expires == loaded.nextExpiry() &&
          !loaded.savedAccess(b, NG_REMOTE_ALL_CAPABILITIES) && !loaded.savedAccess(a, NG_REMOTE_UPLOAD),
          "unattended negotiation must retain peer, scope and expiry");
    loaded.remember(a, control | NG_REMOTE_UPLOAD | NG_REMOTE_DOWNLOAD | NG_REMOTE_CLIPBOARD, 1);
    const auto files = DirectDevice().savedAccess(a, NG_REMOTE_ALL_CAPABILITIES);
    const auto passive = loaded.savedAccess(a, view);
    check(files && files->caps == (control | NG_REMOTE_UPLOAD | NG_REMOTE_DOWNLOAD | NG_REMOTE_CLIPBOARD) &&
          passive && passive->caps == view && !loaded.savedAccess(a, NG_REMOTE_ALL_CAPABILITIES, files->expires),
          "remembered file access, viewer restriction or expiry");
    loaded.remember(a, control, 1);
    check(!loginItem && loaded.resumeAddress().empty(), "login opt-in required");
    mustFail([&] { loaded.setResume("0.0.0.0"); });
    failWrite = true;
    mustFail([&] { loaded.setResume(ip); });
    failWrite = false;
    check(!loginItem && DirectDevice().resumeAddress().empty(), "login rollback");
    loaded.setResume(ip);
    check(loginItem && DirectDevice().resumeAddress() == ip, "restore address");
    auto saved = netgo::Json::parse(vault["direct-v3/approved-devices"]);
    saved["resume"] = std::string("192.0.2.1\0other", 15);
    vault["direct-v3/approved-devices"] = saved.dump();
    check(DirectDevice().resumeAddress().empty(), "invalid saved IP restored");
    loaded.remember(b, view, 7);
    check(!loginItem && loaded.permits(a, control) && !loaded.permits(b, control) && DirectDevice().resumeAddress().empty(), "login transferred");
    auto deadline = loaded.nextExpiry();
    check(!loaded.permits(a, view, deadline) && loaded.permits(b, view, deadline), "expiry fence");
    check(loaded.expire(deadline) && !DirectDevice().permits(a, view) && loaded.permits(b, view), "expiry cleanup");
    loaded.remember(a, view, 30);
    loaded.setResume(ip);
    failWrite = true;
    mustFail([&] { loaded.forget(a); });
    failWrite = false;
    check(loaded.permits(a, view) && loginItem, "failed revoke changed consent");
    loaded.forget(a);
    check(!loginItem && loaded.permits(b, view) && !DirectDevice().permits(a, view) &&
          !loaded.savedAccess(a, NG_REMOTE_ALL_CAPABILITIES), "per-device revoke");
    loaded.setResume(ip);
    failLogin = true;
    mustFail([&] { loaded.setResume({}); });
    failLogin = false;
    check(DirectDevice().resumeAddress().empty(), "stale startup entry can resume sharing");
    loaded.setResume(ip);
    loaded.forget(b);
    check(!loginItem && !loaded.permits(b, view) && DirectDevice().trusted().empty(), "revoke");
    for (size_t i = 0; i < DirectDevice::maxGrants; ++i) loaded.remember(std::string(43, char('A' + i)), view, 30);
    mustFail([&] { loaded.remember(std::string(43, 'Z'), view, 1); });
    check(DirectDevice().trusted().size() == DirectDevice::maxGrants && vault["direct-v3/approved-devices"].size() <= 2560, "vault capacity");
    vault.erase("direct-v1/identity");
    check(!DirectDevice().permits(a, view), "grant transferred to replacement host");
    vault["direct-v3/approved-devices"] = "{";
    mustFail([] { DirectDevice device; });
}
