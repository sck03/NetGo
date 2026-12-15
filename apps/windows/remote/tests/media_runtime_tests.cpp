#include "media_worker.hpp"
#include <windows.h>
#include <mfapi.h>
#include <atomic>
#include <future>
#include <stdexcept>

namespace {
std::atomic_int starts{}, stops{};
std::atomic_bool fail{};
void require(bool ok) {
    if (!ok) throw std::runtime_error("media lifetime mismatch");
}
void checkCOMReleased() {
    // A leaked MTA initialization prevents the same thread from entering an STA.
    require(CoInitializeEx(nullptr, COINIT_APARTMENTTHREADED) == S_OK);
    CoUninitialize();
}
} // namespace

STDAPI MFStartup(ULONG, DWORD) {
    ++starts;
    return fail ? E_FAIL : S_OK;
}
STDAPI MFShutdown() {
    ++stops;
    return S_OK;
}

int main() {
    using namespace netgo::video;
    { MediaRuntime unused; }
    require(!starts && !stops);
    fail = true;
    try {
        MediaRuntime failed;
        MediaWorker worker(failed);
        return 1;
    } catch (const std::runtime_error &) {}
    checkCOMReleased();
    require(starts == 1 && !stops);
    struct ApplicationExit {};
    try {
        MediaRuntime runtime;
        try {
            MediaWorker worker(runtime);
            return 1;
        } catch (const std::runtime_error &) {}
        checkCOMReleased();
        fail = false;
        std::promise<void> start;
        auto run = [&, ready = start.get_future().share()] {
            ready.wait();
            for (int i = 0; i < 20; ++i) {
                MediaWorker first(runtime), second(runtime);
            }
            checkCOMReleased();
        };
        auto viewer = std::async(std::launch::async, run);
        auto host = std::async(std::launch::async, run);
        start.set_value();
        viewer.get();
        host.get();
        require(starts == 3 && !stops);
        throw ApplicationExit{};
    } catch (const ApplicationExit &) {}
    require(starts == 3 && stops == 1);
}
