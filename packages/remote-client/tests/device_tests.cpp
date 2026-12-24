#include "netgo_remote_device.h"
#include "netgo_remote.h"
#include <nlohmann/json.hpp>
#include <array>
#include <cstring>
#include <ctime>
#include <map>
#include <memory>
#include <stdexcept>
#include <iostream>

namespace {
void check(bool ok) { if (!ok) throw std::runtime_error("device policy assertion failed"); }
using Device = std::unique_ptr<ng_direct_device, decltype(&ng_direct_device_destroy)>;
struct Store {
    std::map<std::string, std::string> values;
    bool failRead = false, failWrite = false, failStartup = false, startup = false;
    Device create(int32_t expected = 0) {
        ng_direct_device_options o{}; o.struct_size = sizeof(o); o.abi_version = NG_DIRECT_DEVICE_ABI; o.context = this;
        o.read = [](void *p, const char *name, uint8_t *out, size_t capacity, size_t *size) -> int32_t {
            auto &s = *static_cast<Store *>(p); if (s.failRead) return -1;
            auto i = s.values.find(name); *size = i == s.values.end() ? 0 : i->second.size();
            if (*size > capacity) return -1;
            if (*size) std::memcpy(out, i->second.data(), *size);
            return 0;
        };
        o.write = [](void *p, const char *name, const uint8_t *data, size_t size) -> int32_t {
            auto &s = *static_cast<Store *>(p); if (s.failWrite) return -1;
            if (size) s.values[name] = std::string(reinterpret_cast<const char *>(data), size); else s.values.erase(name);
            return 0;
        };
        o.startup = [](void *p, int32_t enabled) -> int32_t {
            auto &s = *static_cast<Store *>(p); if (s.failStartup) return -1; s.startup = enabled; return 0;
        };
        ng_direct_device *raw = nullptr; check(ng_direct_device_create(&o, &raw) == expected);
        check((raw != nullptr) == (expected == 0)); return Device(raw, ng_direct_device_destroy);
    }
};
std::string peer(unsigned n) {
    std::array<uint8_t, 32> seed{}; seed.fill(uint8_t(n));
    auto *id = ng_direct_identity_create(seed.data(), seed.size()); check(id != nullptr);
    const std::string code = ng_direct_public_code(id); ng_direct_identity_destroy(id); return code;
}
nlohmann::json snapshot(ng_direct_device *device) {
    std::array<char, NG_DIRECT_DEVICE_SNAPSHOT_SIZE> out{}; size_t size = 0;
    check(ng_direct_device_snapshot(device, out.data(), out.size(), &size) == 0 && size > 0);
    return nlohmann::json::parse(out.data());
}
}
int main() {
    try {
        Store store; auto device = store.create();
        const auto first = std::string(ng_direct_public_code(ng_direct_device_identity(device.get())));
        check(!first.empty()); device.reset(); device = store.create();
        check(first == ng_direct_public_code(ng_direct_device_identity(device.get())));
        check(ng_direct_device_remember(device.get(), first.c_str(), 1, 1) == NG_DIRECT_DEVICE_INVALID);
        const auto p = peer(1), q = peer(2);
        check(ng_direct_device_remember(device.get(), p.c_str(), 3, 7) == 0);
        int64_t expiry = 0;
        check(ng_direct_device_permits(device.get(), p.c_str(), 1, &expiry) == 1 && expiry > std::time(nullptr));
        const auto issued=snapshot(device.get())["devices"][p]["issued"].get<int64_t>();
        check(ng_direct_device_permits_at(device.get(),p.c_str(),1,issued-1,nullptr)==0);
        check(snapshot(device.get()).size()==4);
        check(ng_direct_device_permits(device.get(), p.c_str(), 5, &expiry) == 0 && expiry == 0);
        check(ng_direct_device_remember(device.get(), p.c_str(), 1, 2) == NG_DIRECT_DEVICE_INVALID);
        check(ng_direct_device_set_resume(device.get(), "127.0.0.1", "203.0.113.2@30500") == 0 && store.startup);
        device.reset(); device = store.create();
        check(snapshot(device.get())["resume"] == "127.0.0.1");
        store.failWrite = true;
        check(ng_direct_device_remember(device.get(), q.c_str(), 1, 1) == NG_DIRECT_DEVICE_STORAGE);
        check(ng_direct_device_permits(device.get(), q.c_str(), 1, nullptr) == 0 && store.startup);
        store.failWrite = false;
        check(ng_direct_device_remember(device.get(), q.c_str(), 1, 1) == 0 && !store.startup);
        check(snapshot(device.get())["resume"] == "");
        check(ng_direct_device_revoke(device.get(), p.c_str()) == 0);
        check(ng_direct_device_permits(device.get(), p.c_str(), 1, nullptr) == 0);
        check(ng_direct_device_permits(device.get(), q.c_str(), 1, nullptr) == 1);
        store.failStartup = true;
        check(ng_direct_device_set_resume(device.get(), "127.0.0.1", "") == NG_DIRECT_DEVICE_STARTUP);
        check(snapshot(device.get())["resume"] == ""); store.failStartup = false;
        store.failWrite = true;
        check(ng_direct_device_set_resume(device.get(), "127.0.0.1", "") == NG_DIRECT_DEVICE_STORAGE && !store.startup);
        store.failWrite = false;
        for (unsigned i = 3; i <= 13; ++i) check(ng_direct_device_remember(device.get(), peer(i).c_str(), 1, 30) == 0);
        check(ng_direct_device_remember(device.get(), peer(14).c_str(), 1, 1) == NG_DIRECT_DEVICE_LIMIT);
        auto state = snapshot(device.get());
        auto &g = state["devices"][q]; g["issued"] = uint64_t(std::time(nullptr) - 3); g["expires"] = uint64_t(std::time(nullptr) - 1);
        store.values["direct-v3/approved-devices"] = state.dump(); device.reset(); device = store.create();
        check(ng_direct_device_permits(device.get(), q.c_str(), 1, nullptr) == 0);
        state = snapshot(device.get()); state["host"] = peer(99); store.values["direct-v3/approved-devices"] = state.dump();
        device.reset(); device=store.create(); check(snapshot(device.get())["devices"].empty() && snapshot(device.get())["resume"] == "");
        store.values.erase("direct-v3/approved-devices"); store.values["direct-v1/identity"] = "corrupt";
        store.create(NG_DIRECT_DEVICE_STORAGE); check(store.values["direct-v1/identity"] == "corrupt");
        Store unreadable; unreadable.failRead = true; unreadable.create(NG_DIRECT_DEVICE_STORAGE); check(unreadable.values.empty());
        Store unwritable; unwritable.failWrite = true; unwritable.create(NG_DIRECT_DEVICE_STORAGE); check(unwritable.values.empty());
        std::cout << "persistent identity and trusted device policy passed\n"; return 0;
    } catch (const std::exception &e) { std::cerr << e.what() << '\n'; return 1; }
}
