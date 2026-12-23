#include "common.hpp"
#include <iostream>

// This is the only native integration test that uses the OS credential store.
int main() {
    using namespace netgo;
    const auto prefix = "test/" + randomID() + "/";
    try {
        credentialWrite(prefix + "a", "fixture-a");
        credentialWrite(prefix + "b", "fixture-b");
        if (credentialRead(prefix + "a") != "fixture-a" || credentialTargets(prefix).size() != 2)
            throw Error("credential roundtrip failed");
        credentialDelete(prefix + "a");
        credentialDelete(prefix + "b");
        return !credentialRead(prefix + "a").empty() || !credentialTargets(prefix).empty();
    } catch (const std::exception& error) {
        for (auto name : {"a", "b"}) try { credentialDelete(prefix + name); } catch (...) {}
        std::cerr << error.what() << '\n';
        return 1;
    }
}
