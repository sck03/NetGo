#include "host_supervisor.hpp"
#include "remote_poll_wait.hpp"
#include <future>
#include <iostream>
#include <stdexcept>

int main() {
    using namespace std::chrono_literals;
    using Supervisor = netgo::HostSupervisor;
    try {
        auto policyFor = [](std::string site, bool ready = true) {
            return Supervisor::Policy{{std::move(site), "owner", 1}, ready};
        };
        std::promise<void> started, stopped;
        std::atomic_bool enabled = true;
        std::atomic_bool recovering = false;
        std::promise<void> checked;
        Supervisor supervisor([&] {
            if (!enabled) return Supervisor::Policy{};
            if (recovering.exchange(false)) {
                checked.set_value();
                return policyFor("test-site", false);
            }
            return policyFor("test-site");
        }, [&](const auto& target, auto active, auto report) {
                if(target.site!="test-site") throw std::runtime_error("wrong site");
                report("running"); started.set_value();
                while(active()) std::this_thread::sleep_for(1ms);
                stopped.set_value();
            });
        if(started.get_future().wait_for(3s)!=std::future_status::ready) throw std::runtime_error("host did not start");
        if(!supervisor.snapshot().running) throw std::runtime_error("missing running state");
        supervisor.stopSession("other-site");
        if(!supervisor.snapshot().running) throw std::runtime_error("unrelated site stopped the host");
        recovering = true;
        if (checked.get_future().wait_for(3s) != std::future_status::ready || !supervisor.snapshot().running)
            throw std::runtime_error("recovery stopped the existing host");
        enabled=false;
        supervisor.stopSession("test-site");
        if(stopped.get_future().wait_for(1s)!=std::future_status::ready || supervisor.snapshot().running)
            throw std::runtime_error("host outlived explicit stop");
        supervisor.shutdown(); supervisor.shutdown();
        // Explicitly stopped hosts cannot be restarted in recovery.
        std::atomic_uint starts = 0;
        std::atomic_bool requested = true;
        Supervisor restart([&] { return policyFor("same-site", requested); },
            [&](const auto&, auto active, auto) {
                ++starts;
                while(active()) std::this_thread::sleep_for(1ms);
            });
        const auto deadline = std::chrono::steady_clock::now() + 3s;
        while(!starts && std::chrono::steady_clock::now() < deadline) std::this_thread::sleep_for(1ms);
        if(!starts) throw std::runtime_error("host did not become ready");
        requested = false;
        restart.stopSession("same-site");
        std::this_thread::sleep_for(2100ms);
        if(starts != 1 || restart.snapshot().running) throw std::runtime_error("stopped host restarted");
        restart.shutdown();
        std::atomic_bool readable = true;
        std::promise<void> running, ended;
        netgo::HostSupervisor policy([&] {
            if (!readable) throw std::runtime_error("policy unavailable");
            return policyFor("active-site");
        }, [&](const auto&, auto active, auto) {
            running.set_value();
            while (active()) std::this_thread::sleep_for(1ms);
            ended.set_value();
        });
        if (running.get_future().wait_for(2s) != std::future_status::ready) throw std::runtime_error("policy host did not start");
        readable = false;
        if (ended.get_future().wait_for(4s) != std::future_status::ready || policy.snapshot().running)
            throw std::runtime_error("unreadable policy kept sharing");
        policy.shutdown();
        netgo::remote::PollWait wait;
        auto sleeper=std::async(std::launch::async,[&]{wait.pause(30000);});
        wait.stop();
        if(sleeper.wait_for(1s)!=std::future_status::ready) throw std::runtime_error("monitor teardown blocked");
        std::cout<<"PASS unattended host ownership, cancellation and monitor wake\n";
        return 0;
    } catch(const std::exception& error) { std::cerr<<error.what()<<'\n'; return 1; }
}
