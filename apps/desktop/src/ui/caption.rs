//! Keep Windows controls in the client area. A native caption can lose
//! non-client clicks before GPUI even receives a mouse-down event.
use super::*;

pub const VIEWER_TITLE: &str = "NetGo · 远程桌面";

pub fn workspace_title(remote_only: bool) -> &'static str {
    if remote_only { "NetGo Remote" } else { "NetGo" }
}

pub fn window_options() -> WindowOptions {
    if cfg!(windows) {
        TitleBar::window_options()
    } else {
        WindowOptions::default()
    }
}

fn toggle_maximized(window: &Window) {
    // GPUI 0.3 always sends SW_MAXIMIZE for zoom() on Windows.
    #[cfg(windows)]
    if window.is_maximized() {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        use windows::Win32::{
            Foundation::HWND,
            UI::WindowsAndMessaging::{SW_RESTORE, ShowWindowAsync},
        };

        if let Ok(handle) = HasWindowHandle::window_handle(window)
            && let RawWindowHandle::Win32(win32) = handle.as_raw()
        {
            // SAFETY: the borrowed handle belongs to this live GPUI window.
            unsafe {
                let _ = ShowWindowAsync(HWND(win32.hwnd.get() as *mut _), SW_RESTORE);
            }
        }
        return;
    }
    window.zoom_window();
}

pub fn bar(
    window: &Window,
    title: &'static str,
    surface: u32,
    close: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Option<impl IntoElement> {
    if !cfg!(windows) || window.is_fullscreen() {
        return None;
    }
    let button = |name: &'static str, icon: IconName| {
        h_flex()
            .id(name)
            .role(Role::Button)
            .aria_label(name)
            .justify_center()
            .flex_shrink_0()
            .w(px(46.))
            .h_full()
            .child(Icon::new(icon).small())
            .hover(move |style| {
                if name == "关闭" {
                    style.bg(rgb(0xc42b1c)).text_color(rgb(0xffffff))
                } else {
                    style.bg(rgba(0x85858533))
                }
            })
            .active(|style| style.bg(rgba(0x85858555)))
    };
    let (label, icon) = if window.is_maximized() {
        ("还原", IconName::WindowRestore)
    } else {
        ("最大化", IconName::WindowMaximize)
    };
    Some(
        h_flex()
            .w_full()
            .h(px(34.))
            .flex_shrink_0()
            .bg(rgb(surface))
            .child(
                h_flex()
                    .flex_1()
                    .h_full()
                    .pl_3()
                    .gap_2()
                    .text_sm()
                    .window_control_area(WindowControlArea::Drag)
                    .child(img("netgo.svg").size_4())
                    .child(title),
            )
            .child(
                button("最小化", IconName::WindowMinimize)
                    .on_click(|_, window, _| window.minimize_window()),
            )
            .child(button(label, icon).on_click(|_, window, _| toggle_maximized(window)))
            .child(button("关闭", IconName::WindowClose).on_click(close)),
    )
}
