#include "host_picker.hpp"
#include "remote_viewport.hpp"
#include "remote_viewer_session.hpp"
#include <cstdlib>
#include <limits>

using namespace netgo::desktop_linux;
using Json = nlohmann::json;
static void check(bool ok) { if (!ok) std::abort(); }

int main() {
    netgo::remote::ViewerSession session;
    check(!session.accepts(session.current()));
    auto first = session.begin();
    check(first && session.accepts(*first) && !session.begin() && !session.finish(*first));
    const auto files = NG_REMOTE_VIEW | NG_REMOTE_UPLOAD | NG_REMOTE_DOWNLOAD;
    session.permissions(files | NG_REMOTE_AUDIO);
    const auto revoked = session.transfer();
    session.permissions(files);
    check(session.acceptsTransfer(revoked));
    session.permissions(NG_REMOTE_VIEW);
    session.permissions(files);
    check(!session.acceptsTransfer(revoked));
    auto cancelled = session.transfer();
    check(session.acceptsTransfer(cancelled));
    session.cancelTransfers();
    check(!session.acceptsTransfer(cancelled) && session.accepts(*first));
    auto dialog = session.transfer();
    check(session.acceptsTransfer(dialog));
    session.stop();
    session.stop(); // Explicit stop can overlap natural completion.
    check(!session.accepts(*first) && !session.begin() && session.finish(*first));
    check(!session.acceptsTransfer(dialog) && !session.capabilities());
    auto next = session.begin();
    // A late file picker, clipboard read or completion belongs to the old viewer.
    check(next && !session.accepts(*first) && !session.finish(*first) && session.accepts(*next));
    check(!session.acceptsTransfer(dialog) && session.acceptsTransfer(session.transfer()) && !session.capabilities());
    session.stop();
    check(!session.finish(*first) && session.finish(*next) && !session.finish(*next));

    HostPicker picker;
    const auto none = std::numeric_limits<unsigned>::max();
    Json a{{"id", "a"}, {"name", "A"}, {"status", "ready"}, {"available_capabilities", 1}};
    Json b = a;
    b["id"] = "b";
    b["name"] = "B";
    check(picker.merge({{"hosts", Json::array({a, b})}, {"next_after", "b"}}, false, none) == 0);
    check(picker.after() == "b" && picker.target(0) == "a");
    check(picker.merge({{"hosts", Json::array({b, a})}}, false, 1) == 0);
    check(picker.target(0) == "b" && picker.target(none).empty());
    b["status"] = "busy";
    check(picker.merge({{"hosts", Json::array({b})}}, true, 0) == 0);
    check(picker.target(0).empty());
    b["available_capabilities"] = 0;
    check(!picker.merge({{"hosts", Json::array({b})}}, true, 0));
    check(picker.target(0) == "a" && picker.target(1).empty());
    int count = 0;
    picker.labels([&](const auto &label) { ++count; check(label.starts_with("A · 可连接")); });
    check(count == 1);

    check(!framePoint(0, 480, 640, 480, 1, 1, false));
    check(!framePoint(640, 480, 0, 480, 1, 1, true));
    check(!framePoint(640, 480, 640, 480, std::numeric_limits<double>::quiet_NaN(), 1, true));
    check(!framePoint(1920, 1080, 800, 800, 400, 174, false));
    check(!framePoint(1080, 1920, 800, 800, 625, 400, false));
    auto center = framePoint(1920, 1080, 800, 800, 400, 400, false);
    check(center && center->x == 32767 && center->y == 32767);
    auto edge = framePoint(1080, 1920, 800, 800, -5, 801, true);
    check(edge && edge->x == 0 && edge->y == 65535);
}
