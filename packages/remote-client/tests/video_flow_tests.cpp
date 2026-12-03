#include "remote_video_flow.hpp"
#include "test_check.hpp"

void check(bool ok, const char *) { CHECK(ok); }

int main() {
    netgo::remote::VideoInbox inbox;
    inbox.push({1,2}); inbox.push({3});
    check(inbox.front()==std::vector<std::uint8_t>({1,2}), "retry retains the original frame");
    inbox.pop(); check(inbox.front()==std::vector<std::uint8_t>({3}), "ordered reference frames");
    inbox.pop(); check(inbox.empty(), "queue drained");
    for(size_t i=0;i<inbox.max_packets;++i) inbox.push({1});
    bool bounded=false;
    try { inbox.push({2}); } catch(const std::runtime_error&) { bounded=true; }
    check(bounded, "packet limit");
    while(!inbox.empty()) inbox.pop();
    inbox.push(std::vector<std::uint8_t>(inbox.max_bytes,1));
    bounded=false;
    try { inbox.push({2}); } catch(const std::runtime_error&) { bounded=true; }
    check(bounded, "byte limit");
    inbox.pop(); inbox.push({3});
    netgo::remote::VideoFlow flow;
    check(!flow.accepted(NG_REMOTE_VIDEO_RETRY, 1000), "congestion is recoverable");
    check(!flow.accepted(NG_REMOTE_VIDEO_RETRY, 1749), "reference frame retained within budget");
    check(flow.accepted(NG_REMOTE_VIDEO_ACCEPTED, 1749), "recovery accepted");
    check(!flow.accepted(NG_REMOTE_VIDEO_RETRY, 2000), "next frame gets independent budget");
    bool stalled = false;
    try { flow.accepted(NG_REMOTE_VIDEO_RETRY, 2750); }
    catch (const std::runtime_error &e) { stalled = std::string(e.what()) == "remote_decoder_stalled"; }
    check(stalled, "permanent pressure is bounded");
    bool failed = false;
    try { flow.accepted(NG_REMOTE_VIDEO_FAILED, 3000); }
    catch (const std::runtime_error &e) { failed = std::string(e.what()) == "remote_decoder_failed"; }
    check(failed, "decoder failure remains terminal");
}
