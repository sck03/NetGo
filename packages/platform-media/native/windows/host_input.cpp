#include "host_input.hpp"

namespace netgo::desktop {
HostInput::~HostInput() { release(); }
void HostInput::release() {
    for (auto k : keys) {
        INPUT in{};
        in.type = INPUT_KEYBOARD;
        in.ki.wVk = WORD(k & 255);
        in.ki.dwFlags = KEYEVENTF_KEYUP | ((k & 256) ? KEYEVENTF_EXTENDEDKEY : 0);
        SendInput(1, &in, sizeof(in));
    }
    keys.clear();
    for (auto b : buttons) {
        INPUT in{};
        in.type = INPUT_MOUSE;
        in.mi.dwFlags = b == 1 ? MOUSEEVENTF_LEFTUP : b == 2 ? MOUSEEVENTF_RIGHTUP : MOUSEEVENTF_MIDDLEUP;
        SendInput(1, &in, sizeof(in));
    }
    buttons.clear();
}
void HostInput::apply(const Json &j) {
    INPUT in{};
    auto type = j.value("type", "");
    unsigned tracked = 0;
    bool down = false;
    if (type == "key") {
        auto code = j.at("code").get<unsigned>();
        if (code == 0 || code > 255)
            throw Error("remote_invalid_input");
        down = j.at("down").get<bool>();
        auto extended = j.value("extended", false);
        in.type = INPUT_KEYBOARD;
        in.ki.wVk = WORD(code);
        in.ki.dwFlags = (down ? 0 : KEYEVENTF_KEYUP) | (extended ? KEYEVENTF_EXTENDEDKEY : 0);
        tracked = code | (extended ? 256 : 0);
    } else if (type == "move") {
        auto x = j.at("x").get<unsigned>(), y = j.at("y").get<unsigned>();
        if (x > 65535 || y > 65535 || !screenWidth || !screenHeight)
            throw Error("remote_invalid_input");
        auto vw = GetSystemMetrics(SM_CXVIRTUALSCREEN), vh = GetSystemMetrics(SM_CYVIRTUALSCREEN);
        if (vw < 2 || vh < 2)
            throw Error("remote_invalid_display");
        auto px = left + int(std::uint64_t(x) * (screenWidth - 1) / 65535),
             py = top + int(std::uint64_t(y) * (screenHeight - 1) / 65535);
        in.type = INPUT_MOUSE;
        in.mi.dx = LONG(std::int64_t(px - GetSystemMetrics(SM_XVIRTUALSCREEN)) * 65535 / (vw - 1));
        in.mi.dy = LONG(std::int64_t(py - GetSystemMetrics(SM_YVIRTUALSCREEN)) * 65535 / (vh - 1));
        in.mi.dwFlags = MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK;
    } else if (type == "button") {
        auto b = j.at("button").get<unsigned>();
        if (b < 1 || b > 3)
            throw Error("remote_invalid_input");
        down = j.at("down").get<bool>();
        tracked = b;
        in.type = INPUT_MOUSE;
        in.mi.dwFlags = b == 1   ? (down ? MOUSEEVENTF_LEFTDOWN : MOUSEEVENTF_LEFTUP)
                        : b == 2 ? (down ? MOUSEEVENTF_RIGHTDOWN : MOUSEEVENTF_RIGHTUP)
                                 : (down ? MOUSEEVENTF_MIDDLEDOWN : MOUSEEVENTF_MIDDLEUP);
    } else if (type == "wheel") {
        auto delta = j.at("delta").get<int>();
        if (delta < -1200 || delta > 1200)
            throw Error("remote_invalid_input");
        in.type = INPUT_MOUSE;
        in.mi.dwFlags = j.value("horizontal", false) ? MOUSEEVENTF_HWHEEL : MOUSEEVENTF_WHEEL;
        in.mi.mouseData = DWORD(delta);
    } else if (type == "text") {
        auto text = j.at("text").get<std::string>();
        if (text.empty() || text.size() > 8192 || text.find('\0') != std::string::npos)
            throw Error("remote_invalid_input");
        auto unicode = wide(text);
        std::vector<INPUT> letters;
        letters.reserve(unicode.size() * 2);
        for (auto code : unicode) {
            INPUT letter{};
            letter.type = INPUT_KEYBOARD;
            letter.ki.wScan = WORD(code);
            letter.ki.dwFlags = KEYEVENTF_UNICODE;
            letters.push_back(letter);
            letter.ki.dwFlags |= KEYEVENTF_KEYUP;
            letters.push_back(letter);
        }
        if (SendInput(UINT(letters.size()), letters.data(), sizeof(INPUT)) != letters.size()) {
            release();
            throw Error("remote_input_unavailable");
        }
        return;
    } else if (type == "release") {
        release();
        return;
    } else
        throw Error("remote_invalid_input");
    if (SendInput(1, &in, sizeof(in)) != 1)
        throw Error("remote_input_unavailable");
    if (type == "key") {
        if (down)
            keys.insert(tracked);
        else
            keys.erase(tracked);
    }
    if (type == "button") {
        if (down)
            buttons.insert(tracked);
        else
            buttons.erase(tracked);
    }
}
}
