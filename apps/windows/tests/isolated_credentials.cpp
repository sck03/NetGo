#include "common.hpp"
#include <map>
#include <mutex>

// Linked only into the test runner and its child IPC agent, not the product.
namespace netgo {
namespace {
std::mutex lock;
std::map<std::string, std::string> items;
}
std::string credentialRead(const std::string& name) {
    std::lock_guard guard(lock);
    auto it = items.find(name);
    return it == items.end() ? std::string{} : it->second;
}
void credentialWrite(const std::string& name, const std::string& value) {
    std::lock_guard guard(lock);
    items[name] = value;
}
void credentialDelete(const std::string& name) {
    std::lock_guard guard(lock);
    items.erase(name);
}
std::vector<std::string> credentialTargets(const std::string& prefix) {
    std::lock_guard guard(lock);
    std::vector<std::string> result;
    for (const auto& [name, _] : items) if (name.starts_with(prefix)) result.push_back(name);
    return result;
}
}
