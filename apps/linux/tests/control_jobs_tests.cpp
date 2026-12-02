#include "control_jobs.hpp"
#include <atomic>
#include <chrono>
#include <cstdlib>
#include <future>

using namespace std::chrono_literals;

int main() {
    netgo::desktop_linux::ControlJobs jobs;
    std::promise<void> reading, release, done;
    std::atomic_bool finished = false;
    jobs.poll([&] {
        reading.set_value();
        release.get_future().wait();
        finished = true;
    });
    if (reading.get_future().wait_for(3s) != std::future_status::ready) std::abort();
    bool prepared = false;
    if (!jobs.command([&] {
        prepared = true;
        return [&] {
            if (!finished) std::abort();
            done.set_value();
        };
    }) || !prepared) std::abort();
    if (jobs.command([] { std::abort(); return [] {}; })) std::abort();
    jobs.poll([] { std::abort(); });
    release.set_value();
    if (done.get_future().wait_for(3s) != std::future_status::ready) std::abort();
    jobs.stop();
    if (jobs.command([] { std::abort(); return [] {}; })) std::abort();
}
