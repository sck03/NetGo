#include "remote_window_ui.hpp"
#include <algorithm>
#include <iterator>

namespace netgo::desktop::remote_ui {
namespace {
constexpr COLORREF background = RGB(244, 247, 251), paperColor = RGB(255, 255, 255);
constexpr COLORREF ink = RGB(30, 41, 59), muted = RGB(100, 116, 139), border = RGB(222, 229, 238);
constexpr COLORREF blue = RGB(37, 99, 235), stage = RGB(17, 24, 39);
void fill(HDC dc, const RECT &r, COLORREF color) {
    SetDCBrushColor(dc, color);
    FillRect(dc, &r, static_cast<HBRUSH>(GetStockObject(DC_BRUSH)));
}
void box(HDC dc, RECT r, COLORREF color, COLORREF edge, int radius) {
    auto brush = CreateSolidBrush(color);
    auto pen = CreatePen(PS_SOLID, 1, edge);
    auto oldBrush = SelectObject(dc, brush), oldPen = SelectObject(dc, pen);
    RoundRect(dc, r.left, r.top, r.right, r.bottom, radius, radius);
    SelectObject(dc, oldBrush); SelectObject(dc, oldPen);
    DeleteObject(brush); DeleteObject(pen);
}
void label(HDC dc, RECT r, const wchar_t *value, HFONT font, COLORREF color, UINT flags = DT_LEFT) {
    auto old = SelectObject(dc, font ? font : GetStockObject(DEFAULT_GUI_FONT));
    SetBkMode(dc, TRANSPARENT); SetTextColor(dc, color);
    DrawTextW(dc, value, -1, &r, flags | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX);
    SelectObject(dc, old);
}
} // namespace
RECT Layout::rect(int x, int y, int w, int h) const { return {px(x), px(y), px(x + w), px(y + h)}; }
RECT Layout::sidebar() const { return rect(16, 88, 300, height() - 104); }
RECT Layout::session() const { return rect(332, 88, width() - 348, height() - 104); }
RECT Layout::viewport() const {
    return fullscreen ? client : rect(348, 156, width() - 380, height() - 254);
}
layout::Rect Layout::image(unsigned width, unsigned height) const {
    const auto area = viewport();
    return layout::fit({area.left, area.top, area.right, area.bottom}, width, height);
}
void Theme::reset() {
    for (auto font : {body_, small_, heading_, brand_}) if (font) DeleteObject(font);
    for (auto brush : {canvas_, surface_}) if (brush) DeleteObject(brush);
    body_ = small_ = heading_ = brand_ = nullptr;
    canvas_ = surface_ = nullptr;
}
Theme::~Theme() { reset(); }
void Theme::refresh(UINT dpi) {
    reset(); dpi_ = dpi;
    HIGHCONTRASTW contrast{};
    contrast.cbSize = sizeof(contrast);
    contrast_ = SystemParametersInfoW(SPI_GETHIGHCONTRAST, sizeof(contrast), &contrast, 0) &&
                (contrast.dwFlags & HCF_HIGHCONTRASTON);
    auto font = [&](int size, int weight) {
        return CreateFontW(-px(size), 0, 0, 0, weight, FALSE, FALSE, FALSE, DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY, DEFAULT_PITCH, L"Microsoft YaHei UI");
    };
    body_ = font(14, FW_NORMAL); small_ = font(12, FW_NORMAL);
    heading_ = font(16, FW_SEMIBOLD); brand_ = font(22, FW_SEMIBOLD);
    canvas_ = CreateSolidBrush(contrast_ ? GetSysColor(COLOR_WINDOW) : background);
    surface_ = CreateSolidBrush(contrast_ ? GetSysColor(COLOR_WINDOW) : paperColor);
}
COLORREF Theme::text() const { return contrast_ ? GetSysColor(COLOR_WINDOWTEXT) : ink; }
void Theme::paintBackground(HDC dc, const Layout &l, const RECT &dirty, bool direct,
                            layout::Rect image) const {
    // Keep the previous frame visible until the decoded replacement is blitted.
    // This also applies when Windows invalidates the entire window during a resize.
    if (dirty.left >= image.left && dirty.top >= image.top &&
        dirty.right <= image.right && dirty.bottom <= image.bottom) return;
    const auto area = l.viewport();
    const int saved = SaveDC(dc);
    if (!saved) return;
    if (image.right > image.left && image.bottom > image.top)
        ExcludeClipRect(dc, image.left, image.top, image.right, image.bottom);
    if (!l.fullscreen && (dirty.left < area.left || dirty.top < area.top ||
                          dirty.right > area.right || dirty.bottom > area.bottom))
        paintChrome(dc, l, direct);
    fill(dc, area, l.fullscreen ? RGB(0, 0, 0) : contrast_ ? GetSysColor(COLOR_WINDOW) : stage);
    RestoreDC(dc, saved);
}
void Theme::paintChrome(HDC dc, const Layout &l, bool direct) const {
    const auto foreground = text(), subtle = contrast_ ? foreground : muted;
    FillRect(dc, &l.client, canvas_);
    const auto paper = contrast_ ? GetSysColor(COLOR_WINDOW) : paperColor;
    const auto edge = contrast_ ? foreground : border;
    box(dc, l.sidebar(), paper, edge, px(16));
    box(dc, l.session(), paper, edge, px(16));
    label(dc, l.rect(24, 16, 300, 30), L"NetGo 远程桌面", brand_, foreground);
    label(dc, l.rect(24, 48, 292, 22), direct ? L"独立直连 · 无需站点账号" : L"站点连接 · 已授权设备", small_, subtle);
    label(dc, l.rect(32, 104, 268, 26), L"连接远程设备", heading_, foreground);
    label(dc, l.rect(32, 136, 268, 20), direct ? L"对方的直连邀请" : L"选择已授权的主机", small_, subtle);
    const auto divider = l.rect(32, 294, 268, 1);
    fill(dc, divider, edge);
    label(dc, l.rect(32, 304, 268, 26), L"共享此电脑", heading_, foreground);
    label(dc, l.rect(32, 334, 268, 20), direct ? L"本机监听地址" : L"仅共享当前已登录的用户桌面", small_, subtle);
    label(dc, l.rect(348, 104, 104, 32), L"远程会话", heading_, foreground);
    fill(dc, l.rect(348, 146, l.width() - 380, 1), edge);
}
void Theme::empty(HDC dc, RECT area, bool listing, bool connecting) const {
    const int center = (area.left + area.right) / 2, middle = (area.top + area.bottom) / 2;
    const auto foreground = contrast_ ? text() : RGB(226, 232, 240);
    const auto subtle = contrast_ ? foreground : RGB(148, 163, 184);
    const RECT screen{center - px(34), middle - px(68), center + px(34), middle - px(24)};
    box(dc, screen, contrast_ ? GetSysColor(COLOR_WINDOW) : RGB(30, 41, 59), subtle, px(8));
    fill(dc, {center - px(2), middle - px(24), center + px(2), middle - px(14)}, subtle);
    fill(dc, {center - px(18), middle - px(14), center + px(18), middle - px(12)}, subtle);
    RECT title{area.left + px(12), middle + px(4), area.right - px(12), middle + px(32)};
    label(dc, title, listing ? L"正在读取主机状态…" : connecting ? L"正在建立远程连接…" : L"尚未连接远程桌面", heading_, foreground, DT_CENTER);
    RECT hint{title.left, middle + px(38), title.right, middle + px(62)};
    label(dc, hint, connecting ? L"连接成功后，画面将自动适应窗口" : L"从左侧连接设备，或开启本机共享", small_, subtle, DT_CENTER);
}
void Theme::button(const DRAWITEMSTRUCT &i, bool primary, bool danger) const {
    const int saved = SaveDC(i.hDC);
    const bool disabled = i.itemState & ODS_DISABLED, pressed = i.itemState & ODS_SELECTED;
    COLORREF paper = paperColor, foreground = ink, edge = border;
    if (disabled) { paper = RGB(241, 245, 249); foreground = muted; edge = paper; }
    else if (primary) { paper = pressed ? RGB(29, 78, 216) : blue; foreground = paperColor; edge = paper; }
    else if (danger) { paper = RGB(254, 242, 242); foreground = RGB(185, 28, 28); edge = RGB(254, 202, 202); }
    else if (pressed) paper = background;
    if (contrast_) {
        paper = GetSysColor(primary && !disabled ? COLOR_HIGHLIGHT : COLOR_WINDOW);
        foreground = GetSysColor(disabled ? COLOR_GRAYTEXT : primary ? COLOR_HIGHLIGHTTEXT : COLOR_WINDOWTEXT);
        edge = foreground;
    }
    fill(i.hDC, i.rcItem, contrast_ ? GetSysColor(COLOR_WINDOW) : paperColor);
    RECT r = i.rcItem; InflateRect(&r, -1, -1);
    box(i.hDC, r, paper, edge, px(10));
    wchar_t caption[160]{}; GetWindowTextW(i.hwndItem, caption, int(std::size(caption)));
    InflateRect(&r, -px(8), 0);
    label(i.hDC, r, caption, body_, foreground, DT_CENTER);
    if ((i.itemState & ODS_FOCUS) && !(i.itemState & ODS_NOFOCUSRECT)) {
        r = i.rcItem; InflateRect(&r, -px(4), -px(4)); DrawFocusRect(i.hDC, &r);
    }
    if (saved) RestoreDC(i.hDC, saved);
}
} // namespace netgo::desktop::remote_ui
