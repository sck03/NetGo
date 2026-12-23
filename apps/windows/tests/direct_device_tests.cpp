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
    DirectDevice device;
    check(device.trusted().empty() && !device.permits("A", view), "implicit trust");
    mustFail([&] { device.setResume(ip); });
    device.remember("A", control);
    DirectDevice loaded;
    check(device.code() == loaded.code() && loaded.permits("A", control) && loaded.permits("A", view), "restore grant");
    check(!loaded.permits("B", view) && !loaded.permits("A", control | NG_REMOTE_AUDIO), "grant scope");
    check(!loginItem && loaded.resumeAddress().empty(), "login opt-in required");
    mustFail([&] { loaded.setResume("0.0.0.0"); });
    failWrite = true;
    mustFail([&] { loaded.setResume(ip); });
    failWrite = false;
    check(!loginItem && DirectDevice().resumeAddress().empty(), "login rollback");
    loaded.setResume(ip);
    check(loginItem && DirectDevice().resumeAddress() == ip, "restore address");
    loaded.remember("B", view);
    check(!loginItem && !loaded.permits("A", view) && DirectDevice().resumeAddress().empty(), "login transferred");
    loaded.setResume(ip);
    failLogin = true;
    mustFail([&] { loaded.setResume({}); });
    failLogin = false;
    check(DirectDevice().resumeAddress().empty(), "stale startup entry can resume sharing");
    loaded.setResume(ip);
    loaded.forget();
    check(!loginItem && !loaded.permits("B", view) && DirectDevice().trusted().empty(), "revoke");
    loaded.remember("A", view);
    vault.erase("direct-v1/identity");
    check(!DirectDevice().permits("A", view), "grant transferred to replacement host");
}
