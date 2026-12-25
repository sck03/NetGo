#include "remote_window_ui.hpp"
#include "remote_dialogs.hpp"
#include "remote_files.hpp"
#include <array>
#include <iostream>
#include <stdexcept>

namespace {
using namespace netgo::desktop;

void check(bool ok, const char *message) {
    if (!ok) throw std::runtime_error(message);
}

// Use only a synthetic memory bitmap. Inspect the pixels between background
// painting and video presentation, where a screenshot of the final frame misses a flash.
void checkPaint(const remote_ui::Layout &window, unsigned width, unsigned height) {
    const auto area = window.viewport();
    const auto image = window.image(width, height);
    HDC dc = CreateCompatibleDC(nullptr);
    BITMAPINFO info{};
    info.bmiHeader.biSize = sizeof(BITMAPINFOHEADER);
    info.bmiHeader.biWidth = window.client.right;
    info.bmiHeader.biHeight = -window.client.bottom;
    info.bmiHeader.biPlanes = 1;
    info.bmiHeader.biBitCount = 32;
    void *bits = nullptr;
    auto bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &bits, nullptr, 0);
    check(dc && bitmap && bits, "memory bitmap");
    auto old = SelectObject(dc, bitmap);
    remote_ui::Theme theme;
    theme.refresh(window.dpi);
    constexpr COLORREF previous = RGB(169, 53, 219);
    for (const auto dirty : {window.client, area}) {
        SetDCBrushColor(dc, previous);
        FillRect(dc, &window.client, static_cast<HBRUSH>(GetStockObject(DC_BRUSH)));
        IntersectClipRect(dc, dirty.left, dirty.top, dirty.right, dirty.bottom);
        theme.paintBackground(dc, window, dirty, true, image);
        check(GetPixel(dc, image.left, image.top) == previous &&
              GetPixel(dc, image.right - 1, image.bottom - 1) == previous &&
              GetPixel(dc, (image.left + image.right) / 2, (image.top + image.bottom) / 2) == previous,
              "background overwrote a displayed frame");
        check(SetPixelV(dc, image.left, image.top, RGB(1, 2, 3)) &&
              GetPixel(dc, image.left, image.top) == RGB(1, 2, 3), "video still clipped");
        if (image.top > area.top || image.left > area.left) {
            const auto bar = GetPixel(dc, area.left, area.top);
            check(bar != previous && (!window.fullscreen || bar == RGB(0, 0, 0)), "letterbox not cleared");
            check(!layout::map(image, area.left, area.top), "letterbox accepted input");
        }
        SelectClipRgn(dc, nullptr);
    }
    theme.paintBackground(dc, window, window.client, true, {});
    check(GetPixel(dc, image.left, image.top) != RGB(1, 2, 3), "stale frame after disconnect");
    SelectObject(dc, old);
    DeleteObject(bitmap);
    DeleteDC(dc);
}
} // namespace

int main() try {
    const std::string self(43, 'A');
    std::array<uint8_t, 32> key{};
    key[0] = 247;
    key[31] = 255;
    const auto peer = netgo::remote::encode64(key.data(), key.size());
    const auto number = deviceNumber(peer);
    check(number.size() == 14 && number[4] == ' ' && number[9] == ' ' &&
          number.find_first_not_of(L"0123456789 ") == std::wstring::npos &&
          deviceNumber(peer) == number && deviceNumber(self) != number, "stable device number");
    check(validControllerCode(peer, self) && !validControllerCode(self, self) &&
          !validControllerCode(netgo::utf8(number), self) && !validControllerCode(peer + "A", self) &&
          !validControllerCode(peer.substr(0, 42) + "B", self) &&
          !validControllerCode(peer.substr(0, 42) + "!", self), "canonical controller identity");
    const remote_ui::Layout normal{96, {0, 0, 1040, 630}};
    const RECT embedded{348, 156, 1008, 532};
    const auto area = normal.viewport();
    check(EqualRect(&area, &embedded), "embedded viewport");
    checkPaint(normal, 1280, 720);
    checkPaint({144, {0, 0, 1560, 945}}, 720, 1280);
    for (UINT dpi : {96u, 120u, 144u, 192u}) {
        const remote_ui::Layout screen{dpi, {0, 0, 1365, 767}, true};
        const auto viewport = screen.viewport();
        check(EqualRect(&viewport, &screen.client), "fullscreen lost pixels to chrome or DPI rounding");
        const auto image = screen.image(1365, 767);
        const auto start = layout::map(image, 0, 0), end = layout::map(image, 1364, 766);
        check(start && !start->x && !start->y && end && end->x == 65535 && end->y == 65535,
              "fullscreen input bounds");
        checkPaint(screen, 1365, 767);
        checkPaint(screen, 1024, 768);
        checkPaint(screen, 2560, 1080);
    }
    std::cout << "PASS video repaint, fullscreen, DPI, letterbox and input bounds\n";
    return 0;
} catch (const std::exception &e) {
    std::cerr << e.what() << '\n';
    return 1;
}
