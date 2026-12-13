#include "remote_video_flow.hpp"
#include "test_check.hpp"

void check(bool ok, const char *) { CHECK(ok); }

int main() {
    netgo::remote::VideoStats stats(10);
    stats.received(250000);
    for (int i=0; i<60; ++i) stats.accepted();
    CHECK(!stats.due(2009) && stats.due(2010));
    CHECK(stats.fps(2010)==30 && stats.kbps(2010)==1000 && stats.rtt()==-1);
    auto seq = stats.restart(2010);
    stats.echo(seq, 2037); stats.echo(seq, 2050);
    CHECK(stats.rtt()==27 && stats.fps(4010)==0 && stats.kbps(4010)==0);
    stats.restart(4010); stats.echo(seq, 4020);
    CHECK(stats.rtt()==-1);
    netgo::remote::VideoInbox inbox;
    inbox.push({1,2},0); inbox.push({3},0);
    check(inbox.front()==std::vector<std::uint8_t>({1,2}), "retry retains the original frame");
    check(!inbox.pop(), "normal frames are not marked as recovery frames");
    check(inbox.front()==std::vector<std::uint8_t>({3}), "ordered reference frames");
    check(!inbox.pop() && inbox.empty(), "queue drained without a recovery marker");
    for(size_t i=0;i<inbox.max_packets;++i) inbox.push({1},0);
    inbox.push({2},1);
    while(!inbox.empty()) inbox.pop();
    inbox.push({0,0,1,0x65,2},2);
    check(inbox.empty(), "bare IDR cannot restart a broken chain");
    const std::vector<std::uint8_t> idr{0,0,0,1,0x67,1,0,0,1,0x68,2,0,0,1,0x65,3};
    check(inbox.push(idr,1000), "recover after a gap");
    check(inbox.front()==idr && inbox.recoveries()==1, "resume at complete IDR");
    inbox.pop(); inbox.push(std::vector<std::uint8_t>(inbox.max_bytes,1),1001);
    inbox.push({2},1002);
    bool bounded=false;
    try { inbox.check(3002); } catch(const std::runtime_error&) { bounded=true; }
    check(bounded, "byte limit and missing keyframe deadline");
    netgo::remote::VideoFlow flow;
    check(!flow.accepted(NG_REMOTE_VIDEO_RETRY, 1000), "congestion is recoverable");
    check(!flow.accepted(NG_REMOTE_VIDEO_RETRY, 1749), "reference frame retained within budget");
    check(flow.accepted(NG_REMOTE_VIDEO_ACCEPTED, 1749), "recovery accepted");
    check(!flow.accepted(NG_REMOTE_VIDEO_RETRY, 2000), "next frame gets independent budget");
    flow.resumeAtKeyframe();
    bool stalled = false;
    check(!flow.accepted(NG_REMOTE_VIDEO_RETRY, 2750), "wait for next random access unit");
    flow.resumeAtKeyframe();
    try { flow.accepted(NG_REMOTE_VIDEO_RETRY, 4200); }
    catch (const std::runtime_error &e) { stalled = std::string(e.what()) == "remote_decoder_stalled"; }
    check(stalled, "permanent pressure is bounded");
    bool failed = false;
    try { flow.accepted(NG_REMOTE_VIDEO_FAILED, 3000); }
    catch (const std::runtime_error &e) { failed = std::string(e.what()) == "remote_decoder_failed"; }
    check(failed, "decoder failure remains terminal");

    netgo::remote::VideoInbox recovery;
    recovery.push(idr, 10);
    recovery.beginDecoderRecovery(20);
    check(recovery.recoveryNeeded(), "decoder retry requests recovery");
    check(!recovery.push({0,0,1,0x41,4}, 21), "dependent frame is discarded during recovery");
    check(recovery.push(idr, 22), "complete IDR replaces blocked frames");
    check(recovery.front()==idr && recovery.recoveries()==1, "recovery starts at IDR");
    check(recovery.pop() && recovery.empty(), "only the recovered IDR carries the reset marker");

    netgo::remote::KeyframeRequestPacer pacer;
    check(pacer.due(true, 100), "first keyframe request is immediate");
    check(!pacer.due(true, 849), "keyframe requests are coalesced");
    check(pacer.due(true, 850), "keyframe request repeats after its interval");
    check(!pacer.due(false, 851) && !pacer.due(true, 852), "a candidate keyframe does not reset request pacing");
    pacer.reset();
    check(pacer.due(true, 853), "successful decode resets request pacing");
}
