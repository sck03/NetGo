#include "remote_video_flow.hpp"
#include "remote_format.hpp"
#include "test_check.hpp"

void check(bool ok, const char *) { CHECK(ok); }

void encoderHeaders() {
    using Bytes = std::vector<std::uint8_t>;
    using namespace netgo::remote;
    const Bytes startup{0,0,1,9,16, 0,0,0,1,0x67,1, 0,0,1,6,9, 0,0,1,0x68,2, 0,0,1,0x65,3};
    const Bytes bare{0,0,0,1,9,16, 0,0,1,0x65,3, 0,0,1,12,4};
    const Bytes expected{0,0,0,1,9,16, 0,0,0,1,0x67,1, 0,0,1,0x68,2, 0,0,1,0x65,3, 0,0,1,12,4};
    EncoderHeaders headers;
    auto packet = startup;
    headers.complete(packet, 100);
    check(packet == startup && restart_frame(packet), "full IDR stays intact");
    packet = bare;
    headers.complete(packet, expected.size() - 1);
    check(packet == bare && !restart_frame(packet), "do not exceed the packet limit");
    headers.complete(packet, expected.size());
    check(packet == expected && restart_frame(packet), "insert only SPS/PPS after AUD and before the IDR");
    packet = {0,0,1,0x41,4};
    headers.complete(packet, 100);
    check(packet.size() == 5 && !restart_frame(packet), "leave dependent frames alone");
    packet = {0,0,1,0x67,8, 0,0,1,0x68,9, 0,0,1,0x65,3};
    const auto updated = packet;
    headers.complete(packet, 100);
    packet = {0,0,1,0x65,3};
    headers.complete(packet, 100);
    check(packet == updated, "replace changed parameter sets");
    packet = {0,0,1,0x68,7, 0,0,1,0x65,3};
    headers.complete(packet, 100);
    check(!restart_frame(packet), "partial update cannot borrow stale SPS");
    packet = bare;
    headers.complete(packet, 100);
    check(packet == bare, "partial update invalidates both cached parameter sets");
    packet = startup;
    headers.complete(packet, 100);
    packet = bare;
    EncoderHeaders{}.complete(packet, 100);
    check(packet == bare, "encoder instances never share parameters");
    check(!restart_frame({0,0,1,0x68,2, 0,0,1,0x67,1, 0,0,1,0x65,3}), "reversed headers");
    check(!restart_frame({0,0,1,0x67, 0,0,1,0x68,2, 0,0,1,0x65,3}), "empty SPS");
    check(!restart_frame({0,0,1,0x41,2, 0,0,1,0x67,1, 0,0,1,0x68,2, 0,0,1,0x65,3}), "first slice matters");
}

// Drive the same order as the receive loop with a virtual clock. A burst fills
// the inbox while the decoder is busy. The first two IDR requests go unanswered.
void delayedRecovery() {
    using namespace netgo::remote;
    using Bytes = std::vector<std::uint8_t>;
    VideoInbox inbox;
    VideoFlow flow;
    KeyframeRequestPacer pacer;
    VideoStats stats(0);
    const auto oldProbe = stats.restart(2000);
    const auto probe = stats.restart(4000);
    std::vector<std::uint64_t> requests;
    std::vector<unsigned> decoded;
    const auto receive = [&](Bytes packet, std::uint64_t now) {
        packet.resize(500, 0x55);
        stats.received(packet.size());
        inbox.push(std::move(packet), now, flow.stalled(now));
    };
    for (std::uint64_t now = 4000; now < 6000; now += 5) {
        inbox.check(now);
        if (pacer.due(inbox.congested() || flow.stalled(now), now)) requests.push_back(now);
        if (!inbox.empty() && flow.ready(now)) {
            const auto result = now < 4280 ? NG_REMOTE_VIDEO_RETRY : NG_REMOTE_VIDEO_ACCEPTED;
            if (flow.accepted(result, now)) {
                decoded.push_back(inbox.front()[4]);
                if (inbox.pop()) pacer.reset();
                stats.accepted();
            }
        }
        if (now < 4100) receive({0,0,1,0x41,static_cast<std::uint8_t>((now-4000)/5)}, now);
        if (now == 4400) {
            CHECK(inbox.empty() && inbox.congested() && decoded.size() == 16);
            stats.echo(oldProbe, now);
            CHECK(stats.rtt() == -1);
        }
        if (now == 4500 || now == 5450) receive({0,0,1,0x41,20}, now);
        if (now == 5350) stats.echo(probe, now);
        if (now == 5785) receive({0,0,1,0x67,21,0,0,1,0x68,2,0,0,1,0x65,3}, now);
        if (now == 5820) receive({0,0,1,0x41,22}, now);
    }
    CHECK(requests == std::vector<std::uint64_t>({4020,4770,5520}));
    CHECK(decoded.size() == 18 && decoded[16] == 21 && decoded[17] == 22);
    for (unsigned i = 0; i < 16; ++i) CHECK(decoded[i] == i);
    CHECK(inbox.empty() && !inbox.congested() && inbox.recoveries() == 1);
    CHECK(stats.due(6000) && stats.rtt() == 1350 && stats.fps(6000) == 9 && stats.kbps(6000) == 48);
    CHECK(pacer.due(true, 6000));
}

int main() {
    using netgo::remote::VideoFormat;
    nlohmann::json format{{"width",4096},{"height",2160},{"fps",60}};
    CHECK(VideoFormat::parse(format).valid());
    for (const auto &invalid : nlohmann::json::array({-1, 15, 4097, 4294967312ULL, 16.5, "64", true})) {
        format["width"] = invalid;
        CHECK(!VideoFormat::parse(format).valid());
    }
    format["width"] = 16;
    format["fps"] = 61;
    CHECK(!VideoFormat::parse(format).valid());
    encoderHeaders();
    delayedRecovery();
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
    for(size_t i=0;i<inbox.max_packets;++i) {
        check(!inbox.empty() && inbox.front().front()==1, "high water does not drop references");
        inbox.pop();
    }
    check(inbox.empty() && inbox.congested(), "packet limit starts a gap");
    inbox.push({0,0,1,0x65,2},2);
    check(inbox.empty(), "bare IDR cannot restart a broken chain");
    const std::vector<std::uint8_t> idr{0,0,0,1,0x67,1,0,0,1,0x68,2,0,0,1,0x65,3};
    check(inbox.push(idr,1000), "recover after a gap");
    check(inbox.front()==idr && inbox.recoveries()==0, "candidate is not yet a successful recovery");
    check(inbox.pop() && inbox.recoveries()==1, "accepted recovery counted once");
    inbox.push(std::vector<std::uint8_t>(inbox.max_bytes,1),1001);
    inbox.push({2},1002);
    bool bounded=false;
    try { inbox.check(3002); } catch(const std::runtime_error&) { bounded=true; }
    check(bounded, "byte limit and missing keyframe deadline");
    netgo::remote::VideoFlow flow;
    check(flow.receiveWait(true, 990) == 20 && flow.receiveWait(false, 990) == 0, "no idle wait while draining queued frames");
    check(!flow.accepted(NG_REMOTE_VIDEO_RETRY, 1000), "congestion is recoverable");
    check(flow.receiveWait(false, 1002) == 3 && !flow.receiveWait(false, 1005), "respect decoder retry budget");
    check(!flow.ready(1004) && flow.ready(1005), "bound retry rate while servicing other messages");
    check(!flow.stalled(1099) && flow.stalled(1100), "transient pressure does not force a keyframe");
    check(!flow.accepted(NG_REMOTE_VIDEO_RETRY, 1749), "reference frame retained within budget");
    check(flow.accepted(NG_REMOTE_VIDEO_ACCEPTED, 1749), "recovery accepted");
    check(!flow.accepted(NG_REMOTE_VIDEO_RETRY, 2000), "next frame gets independent budget");
    check(!flow.stalled(2000), "accepted frame cleared pressure");
    bool stalled = false;
    check(!flow.accepted(NG_REMOTE_VIDEO_RETRY, 2750), "wait for next random access unit");
    try { flow.accepted(NG_REMOTE_VIDEO_RETRY, 4200); }
    catch (const std::runtime_error &e) { stalled = std::string(e.what()) == "remote_decoder_stalled"; }
    check(stalled, "permanent pressure is bounded");
    bool failed = false;
    try { flow.accepted(NG_REMOTE_VIDEO_FAILED, 3000); }
    catch (const std::runtime_error &e) { failed = std::string(e.what()) == "remote_decoder_failed"; }
    check(failed, "decoder failure remains terminal");

    netgo::remote::VideoInbox recovery;
    recovery.push({1}, 10);
    check(!recovery.push({0,0,1,0x41,4}, 21, true), "keep valid references during retry");
    check(recovery.push(idr, 22, true), "complete IDR replaces blocked frames");
    check(recovery.push(idr, 23, true) && recovery.recoveries()==0, "superseded IDR does not inflate stats");
    check(recovery.front()==idr && recovery.pop() && recovery.empty() && recovery.recoveries()==1,
          "only the accepted recovery IDR carries the reset marker");

    netgo::remote::KeyframeRequestPacer pacer;
    check(pacer.due(true, 100), "first keyframe request is immediate");
    check(!pacer.due(true, 849), "keyframe requests are coalesced");
    check(pacer.due(true, 850), "keyframe request repeats after its interval");
    check(!pacer.due(false, 851) && !pacer.due(true, 852), "a candidate keyframe does not reset request pacing");
    pacer.reset();
    check(pacer.due(true, 853), "successful decode resets request pacing");
}
