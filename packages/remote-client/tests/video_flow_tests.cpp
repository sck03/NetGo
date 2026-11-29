#include "remote_video_flow.hpp"
#include "test_check.hpp"

void check(bool ok, const char *) { CHECK(ok); }

int main() {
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
