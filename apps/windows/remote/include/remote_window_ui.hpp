#pragma once
#include "display_layout.hpp"
#include <windows.h>

namespace netgo::desktop::remote_ui {
// All rectangles are in client pixels. Painting and input mapping use the same viewport.
struct Layout {
    UINT dpi{96};
    RECT client{};
    bool fullscreen{};
    int px(int value) const { return MulDiv(value, int(dpi), 96); }
    int width() const { return MulDiv(client.right, 96, int(dpi)); }
    int height() const { return MulDiv(client.bottom, 96, int(dpi)); }
    RECT rect(int x, int y, int width, int height) const;
    RECT sidebar() const;
    RECT session() const;
    RECT viewport() const;
    layout::Rect image(unsigned width, unsigned height) const;
};

class Theme {
public:
    Theme() = default;
    ~Theme();
    Theme(const Theme &) = delete;
    Theme &operator=(const Theme &) = delete;
    void refresh(UINT dpi);
    HFONT body() const { return body_; }
    HBRUSH canvas() const { return canvas_; }
    HBRUSH surface() const { return surface_; }
    COLORREF text() const;
    void paintBackground(HDC dc, const Layout &layout, const RECT &dirty, bool direct,
                         layout::Rect image) const;
    void empty(HDC dc, RECT area, bool listing, bool connecting) const;
    void button(const DRAWITEMSTRUCT &item, bool primary, bool danger) const;
private:
    HFONT body_{}, small_{}, heading_{}, brand_{};
    HBRUSH canvas_{}, surface_{};
    bool contrast_{};
    UINT dpi_{96};
    int px(int value) const { return MulDiv(value, int(dpi_), 96); }
    void reset();
    void paintChrome(HDC dc, const Layout &layout, bool direct) const;
};
} // namespace netgo::desktop::remote_ui
