//! Native tray presentation. Commands wake the UI through a bounded channel.
use std::sync::Arc;
use tokio::sync::mpsc;
use tray_icon::{
    Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent,
    menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem},
};

#[derive(Clone, Copy)]
pub enum Command {
    Show,
    Share,
    CopyInvitation,
    StopSharing,
    Settings,
    ToggleStartup,
    Quit,
}

pub struct Tray {
    _icon: TrayIcon,
    status: MenuItem,
    copy: MenuItem,
    stop: MenuItem,
    startup: CheckMenuItem,
    state: Option<(bool, bool, bool)>,
}

impl Tray {
    pub fn new() -> Result<(Self, mpsc::Receiver<Command>), Box<dyn std::error::Error>> {
        let menu = Menu::new();
        let status = MenuItem::new("本机共享已关闭", false, None);
        let show = MenuItem::with_id("netgo.show", "打开主窗口", true, None);
        let share = MenuItem::with_id("netgo.share", "共享本机…", true, None);
        let copy = MenuItem::with_id("netgo.copy", "复制直连邀请", false, None);
        let stop = MenuItem::with_id("netgo.stop", "停止本机共享", false, None);
        let settings = MenuItem::with_id("netgo.settings", "偏好设置…", true, None);
        let startup = CheckMenuItem::with_id("netgo.startup", "登录系统时启动", true, false, None);
        let quit = MenuItem::with_id("netgo.quit", "退出 NetGo", true, None);
        menu.append_items(&[
            &status,
            &PredefinedMenuItem::separator(),
            &show,
            &share,
            &copy,
            &stop,
            &PredefinedMenuItem::separator(),
            &startup,
            &settings,
            &quit,
        ])?;
        let pixels = image::load_from_memory_with_format(
            include_bytes!("../../../assets/netgo.ico"),
            image::ImageFormat::Ico,
        )?
        .into_rgba8();
        let (width, height) = pixels.dimensions();
        let icon = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_tooltip("NetGo · 本机共享已关闭")
            .with_icon(Icon::from_rgba(pixels.into_raw(), width, height)?)
            .build()?;
        let (sender, receiver) = mpsc::channel(32);
        let clicks = sender.clone();
        TrayIconEvent::set_event_handler(Some(move |event| {
            if matches!(
                event,
                TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                }
            ) {
                let _ = clicks.try_send(Command::Show);
            }
        }));
        MenuEvent::set_event_handler(Some(Arc::new(move |event: MenuEvent| {
            let command = match event.id.as_ref() {
                "netgo.show" => Command::Show,
                "netgo.share" => Command::Share,
                "netgo.copy" => Command::CopyInvitation,
                "netgo.stop" => Command::StopSharing,
                "netgo.settings" => Command::Settings,
                "netgo.startup" => Command::ToggleStartup,
                "netgo.quit" => Command::Quit,
                _ => return,
            };
            let _ = sender.try_send(command);
        })));
        Ok((
            Self {
                _icon: icon,
                status,
                copy,
                stop,
                startup,
                state: None,
            },
            receiver,
        ))
    }

    pub fn sync(&mut self, sharing: bool, can_copy: bool, startup: bool) {
        let state = (sharing, can_copy, startup);
        if self.state == Some(state) {
            // Native check items toggle before dispatch; always reconcile failures.
            self.startup.set_checked(startup);
            return;
        }
        let label = if sharing {
            "本机共享运行中"
        } else {
            "本机共享已关闭"
        };
        self.status.set_text(label);
        let _ = self._icon.set_tooltip(Some(format!("NetGo · {label}")));
        self.copy.set_enabled(can_copy);
        self.stop.set_enabled(sharing);
        self.startup.set_checked(startup);
        self.state = Some(state);
    }
}

#[cfg(windows)]
fn native_window(window: &gpui_kit::Window) -> Option<windows::Win32::Foundation::HWND> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows::Win32::Foundation::HWND;
    match HasWindowHandle::window_handle(window).ok()?.as_raw() {
        RawWindowHandle::Win32(raw) => Some(HWND(raw.hwnd.get() as *mut _)),
        _ => None,
    }
}

pub fn hide(window: &gpui_kit::Window, available: bool) {
    #[cfg(target_os = "macos")]
    if available && let Some(native) = cocoa_window(window) {
        native.orderOut(None);
        return;
    }
    #[cfg(windows)]
    if available && let Some(hwnd) = native_window(window) {
        use windows::Win32::UI::WindowsAndMessaging::{SW_HIDE, ShowWindow};
        // SAFETY: the window is borrowed on its owning UI thread.
        unsafe {
            let _ = ShowWindow(hwnd, SW_HIDE);
        }
        return;
    }
    let _ = available;
    // Keep a taskbar/dock recovery path when the desktop has no tray host.
    window.minimize_window();
}

pub fn show(handle: gpui_kit::AnyWindowHandle, cx: &mut gpui_kit::App) {
    let _ = handle.update(cx, |_, window, _cx| {
        restore(window);
        #[cfg(not(windows))]
        _cx.activate(true);
    });
}

pub fn restore(window: &gpui_kit::Window) {
    #[cfg(target_os = "macos")]
    if let Some(native) = cocoa_window(window) {
        native.deminiaturize(None);
        native.makeKeyAndOrderFront(None);
    }
    #[cfg(windows)]
    if let Some(hwnd) = native_window(window) {
        use windows::Win32::UI::WindowsAndMessaging::{
            IsIconic, IsWindowVisible, SW_RESTORE, SW_SHOW, SetForegroundWindow, ShowWindow,
        };
        // GPUI simulates an Alt tap on Windows activation. Respect normal
        // foreground rules so a viewer never forwards a synthetic key.
        // SAFETY: the window is borrowed on its owning UI thread.
        unsafe {
            if IsIconic(hwnd).as_bool() {
                let _ = ShowWindow(hwnd, SW_RESTORE);
            } else if !IsWindowVisible(hwnd).as_bool() {
                let _ = ShowWindow(hwnd, SW_SHOW);
            }
            let _ = SetForegroundWindow(hwnd);
        }
    }
    #[cfg(not(windows))]
    window.activate_window();
}

#[cfg(target_os = "macos")]
fn cocoa_window(window: &gpui_kit::Window) -> Option<objc2::rc::Retained<objc2_app_kit::NSWindow>> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    if let Ok(handle) = HasWindowHandle::window_handle(window)
        && let RawWindowHandle::AppKit(raw) = handle.as_raw()
    {
        // SAFETY: GPUI supplies a live NSView; tray commands execute on the AppKit UI thread.
        let view: &objc2_app_kit::NSView = unsafe { raw.ns_view.cast().as_ref() };
        return view.window();
    }
    None
}
