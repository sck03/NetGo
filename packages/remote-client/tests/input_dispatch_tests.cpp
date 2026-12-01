#include "remote_input_dispatch.hpp"
#include "remote_input_sequence.hpp"
#include <stdexcept>
#include <iostream>

using namespace netgo::remote;
void check(bool value, const char* message) { if (!value) throw std::runtime_error(message); }
int main() {
    InputSequence<unsigned> sequence;
    std::vector<std::pair<unsigned, bool>> text(16384, {65, true});
    sequence.assign(text);
    unsigned calls = 0;
    auto result = sequence.step([&](unsigned, bool) { ++calls; }, [&] { return calls < 2; }, [] { return 1u; });
    check(result == NG_REMOTE_INPUT_INTERRUPTED && calls == 2 && !sequence.pending(), "input after cancellation");
    sequence.assign(text);
    std::uint64_t now = 0;
    result = sequence.step([&](unsigned, bool) { ++now; }, [] { return true; }, [&] { return now; });
    check(result == NG_REMOTE_INPUT_PENDING && now == 8 && sequence.pending(), "media slice exceeded");
    sequence.clear();
    check(!sequence.pending(), "release retained text");

    InputDispatch input;
    const auto batch = InputEvent::array({{{"type", "text"}, {"text", "hello"}, {"id", std::uint64_t(42)}}});
    input.submit(batch);
    unsigned releases = 0, parts = 0;
    auto apply = [&](const InputEvent& event, std::function<bool()>& active) {
        if (event.at("type") == "release") { ++releases; return int(NG_REMOTE_INPUT_APPLIED); }
        check(active(), "missing authorization probe");
        return ++parts == 1 ? int(NG_REMOTE_INPUT_PENDING) : int(NG_REMOTE_INPUT_APPLIED);
    };
    check(input.step(apply, [] { return true; }).is_null() && input.pending(), "pending event acknowledged early");
    auto report = input.step(apply, [] { return true; });
    check(!input.pending() && report.size() == 1 && report[0]["id"] == 42 && !report[0].contains("error"), "text acknowledgement");
    input.submit(batch);
    report = input.step([](const InputEvent& event, std::function<bool()>&) {
        return event.at("type") == "release" ? NG_REMOTE_INPUT_APPLIED : NG_REMOTE_INPUT_UNSUPPORTED;
    }, [] { return true; });
    check(report[0]["error"] == "remote_input_unsupported", "unsupported input lost");
    input.submit(batch);
    input.interrupt();
    report = input.step(apply, [] { return true; });
    check(report[0]["error"] == "remote_input_interrupted" && parts == 2, "focus release continued text");
    input.submit(batch);
    report = input.step(apply, [] { return false; });
    check(report[0]["error"] == "remote_input_interrupted" && releases == 1 && parts == 2, "revocation did not release input");
    std::cout << "PASS input cancellation, slices, acknowledgements, unsupported and focus release\n";
}
