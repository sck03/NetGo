//! Shared desktop presentation. Business operations are sent to the Rust runtime.
mod bookmarks;
mod caption;
pub use caption::window_options;
mod connection;
mod devices;
mod inventory;
#[cfg(all(test, windows))]
#[path = "../../../tests/desktop/gui_loopback.rs"]
mod loopback;
mod preferences;
mod session;
mod settings;
mod sharing;
mod shell;
mod site;
mod transfers;
mod tray;
mod viewer;

use crate::runtime::{RemoteJob, Runtime, SessionState, ShareSettings};
use gpui_kit::{
    component::{
        button::*,
        checkbox::Checkbox,
        input::{Input, InputState},
        *,
    },
    prelude::*,
    *,
};
use netgo_domain::{
    CAP_AUDIO, CAP_CLIPBOARD, CAP_DOWNLOAD, CAP_INPUT, CAP_UPLOAD, CAP_VIEW, HostStatus,
    HostSummary, Profile,
};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
actions!(
    netgo,
    [
        Fullscreen,
        Quit,
        CloseViewer,
        SearchDevices,
        ShowTransfers,
        ReleaseKeys
    ]
);
#[derive(Clone, Copy, PartialEq)]
enum Page {
    Devices,
    Sharing,
    Site,
    Transfers,
    Settings,
}
pub struct Workspace {
    runtime: Arc<Runtime>,
    remote_only: bool,
    page: Page,
    dark: bool,
    message: String,
    pending: bool,
    site_revision: u64,
    follow_system: bool,
    site_error: String,
    service_down: bool,
    replace_session: bool,
    review: Option<Profile>,
    site_share: bool,
    shared_address: String,
    expanded: bool,
    recent: Vec<String>,
    bookmarks: bookmarks::Bookmarks,
    inventory: inventory::DeviceList,
    focus: FocusHandle,
    list_focus: FocusHandle,
    viewer_window: Option<(AnyWindowHandle, WeakEntity<session::SessionWindow>)>,
    next_file: String,
    files_loaded: bool,
    stats: String,
    picture: viewer::PictureSettings,
    files: Vec<Value>,
    transfers: Vec<Value>,
    quitting: bool,
    profiles: Vec<netgo_core::client::ProfileSummary>,
    selected: String,
    site_status: netgo_core::Status,
    host_filter: Entity<InputState>,
    reset_filter: bool,
    invitation: Entity<InputState>,
    alias: Entity<InputState>,
    password: Entity<InputState>,
    bind: Entity<InputState>,
    site_json: Entity<InputState>,
    requested: u32,
    internet: bool,
    remember: bool,
    unattended: bool,
    show_import: bool,
    viewer: Option<RemoteJob>,
    sharing: Option<RemoteJob>,
    viewer_state: SessionState,
    sharing_state: SessionState,
    displays: Vec<crate::runtime::Display>,
    share_settings: ShareSettings,
    scanning: bool,
    main_window: AnyWindowHandle,
    tray: Option<crate::tray::Tray>,
    login_startup: bool,
    minimize_on_close: bool,
}
fn input_state(
    window: &mut Window,
    cx: &mut Context<Workspace>,
    placeholder: &str,
    masked: bool,
) -> Entity<InputState> {
    cx.new(|cx| {
        InputState::new(window, cx)
            .placeholder(placeholder)
            .masked(masked)
    })
}
impl Workspace {
    pub fn new(
        runtime: Arc<Runtime>,
        remote_only: bool,
        resume: bool,
        background: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        set_theme(is_dark(window.appearance()), Some(window), cx);
        window.set_window_title(caption::workspace_title(remote_only));
        let host_filter = input_state(window, cx, "搜索站点内的设备名称、系统或编号", false);
        cx.observe(&host_filter, |this, field, cx| {
            this.search_hosts(field.read(cx).value().trim().to_owned(), cx);
        })
        .detach();
        let invitation = input_state(window, cx, "粘贴远程设备的邀请", false);
        cx.observe(&invitation, |_, _, cx| cx.notify()).detach();
        let mut this = Self {
            host_filter,
            reset_filter: false,
            bookmarks: bookmarks::Bookmarks::load(&runtime.root),
            inventory: inventory::DeviceList::default(),
            focus: cx.focus_handle(),
            list_focus: cx.focus_handle(),
            viewer_window: None,
            next_file: String::new(),
            files_loaded: false,
            runtime,
            remote_only,
            page: Page::Devices,
            dark: is_dark(window.appearance()),
            message: String::new(),
            pending: false,
            site_revision: 0,
            follow_system: true,
            site_error: String::new(),
            service_down: false,
            replace_session: false,
            review: None,
            site_share: false,
            shared_address: String::new(),
            expanded: false,
            recent: vec![],
            stats: String::new(),
            picture: viewer::PictureSettings::default(),
            files: vec![],
            transfers: vec![],
            quitting: false,
            profiles: vec![],
            selected: String::new(),
            site_status: netgo_core::Status::default(),
            invitation,
            alias: input_state(window, cx, "账号", false),
            password: input_state(window, cx, "密码", true),
            bind: input_state(window, cx, "留空自动选择本机地址", false),
            site_json: input_state(window, cx, "粘贴管理员提供的站点配置", false),
            requested: CAP_VIEW,
            internet: false,
            remember: false,
            unattended: false,
            show_import: false,
            viewer: None,
            sharing: None,
            viewer_state: SessionState::default(),
            sharing_state: SessionState::default(),
            displays: Vec::new(),
            share_settings: ShareSettings::default(),
            scanning: false,
            main_window: window.window_handle(),
            tray: None,
            login_startup: false,
            minimize_on_close: true,
        };
        this.restore_preferences(window, cx);
        if !remote_only {
            this.load_profiles(cx);
            this.observe_site(cx);
        }
        cx.observe_window_appearance(window, |this, window, cx| {
            if this.follow_system {
                this.dark = is_dark(window.appearance());
                set_theme(this.dark, Some(window), cx);
                cx.notify();
            }
        })
        .detach();
        let weak = cx.weak_entity();
        window.on_window_should_close(cx, move |window, cx| {
            weak.update(cx, |this, cx| this.close_to_tray(window, cx))
                .is_err()
        });
        if let Ok(snapshot) = this.runtime.device.snapshot()
            && let Some(address) = snapshot["resume"].as_str().filter(|v| !v.is_empty())
        {
            this.bind
                .update(cx, |state, cx| state.set_value(address, window, cx));
            if resume {
                this.page = Page::Sharing;
                this.start_sharing(cx);
            }
        }
        this.initialize_tray(cx);
        window.focus(&this.focus, cx);
        if background {
            cx.defer_in(window, |this, window, _| {
                crate::tray::hide(window, this.tray.is_some())
            });
        }
        this
    }
    fn colors(&self) -> (u32, u32, u32, u32, u32) {
        if self.dark {
            (0x111515, 0x1b2020, 0x353e3d, 0xf1f5f4, 0xaebbb9)
        } else {
            (0xf6f7f7, 0xffffff, 0xdde3e2, 0x182423, 0x546462)
        }
    }
    fn accent(&self) -> u32 {
        if self.dark { 0x64ddc6 } else { 0x00695c }
    }
    fn value(&self, state: &Entity<InputState>, cx: &App) -> String {
        state.read(cx).value().to_string()
    }
    fn quit(&mut self, cx: &mut Context<Self>) {
        if self.quitting {
            return;
        }
        self.quitting = true;
        self.inventory.cancel();
        let sessions = [self.viewer.take(), self.sharing.take()];
        if sessions.iter().all(Option::is_none) {
            cx.quit();
            return;
        }
        for job in sessions.iter().flatten() {
            job.stop();
        }
        cx.notify();
        // Never block the UI thread on capture, codec or network teardown.
        let stopped = netgo_core::runtime().spawn(async move {
            let cleanup = tokio::task::spawn_blocking(move || {
                for job in sessions.into_iter().flatten() {
                    job.shutdown();
                }
            });
            let _ = tokio::time::timeout(std::time::Duration::from_secs(3), cleanup).await;
        });
        cx.spawn(async move |_, cx| {
            let _ = stopped.await;
            cx.update(|cx| cx.quit());
        })
        .detach();
    }
}
pub fn is_dark(appearance: WindowAppearance) -> bool {
    matches!(
        appearance,
        WindowAppearance::Dark | WindowAppearance::VibrantDark
    )
}
pub fn set_theme(dark: bool, window: Option<&mut Window>, cx: &mut App) {
    Theme::change(
        if dark {
            ThemeMode::Dark
        } else {
            ThemeMode::Light
        },
        window,
        cx,
    );
    Theme::update(cx, |theme| {
        theme.primary = rgb(if dark { 0x62dec3 } else { 0x00695c }).into();
        theme.primary_foreground = rgb(if dark { 0x102b25 } else { 0xffffff }).into();
        theme.primary_hover = rgb(if dark { 0x84ead3 } else { 0x005b50 }).into();
        theme.primary_active = rgb(if dark { 0x4bc6ac } else { 0x00493f }).into();
        theme.ring = theme.primary;
        theme.button_primary = theme.primary;
        theme.button_primary_foreground = theme.primary_foreground;
        theme.button_primary_hover = theme.primary_hover;
        theme.button_primary_active = theme.primary_active;
    });
}
fn keycode(key: &str) -> Option<u32> {
    if let Some(number) = key
        .strip_prefix('f')
        .and_then(|s| s.parse::<u32>().ok())
        .filter(|n| (1..=24).contains(n))
    {
        return Some(111 + number);
    }
    if key.len() == 1 {
        let value = key.as_bytes()[0].to_ascii_uppercase();
        if value.is_ascii_alphanumeric() {
            return Some(value as u32);
        }
    }
    Some(match key {
        "insert" => 45,
        "capslock" => 20,
        ";" | ":" => 186,
        "=" | "+" => 187,
        "," | "<" => 188,
        "-" | "_" => 189,
        "." | ">" => 190,
        "/" | "?" => 191,
        "`" | "~" => 192,
        "[" | "{" => 219,
        "\\" | "|" => 220,
        "]" | "}" => 221,
        "'" | "\"" => 222,
        "enter" => 13,
        "backspace" => 8,
        "tab" => 9,
        "escape" => 27,
        "space" => 32,
        "left" => 37,
        "up" => 38,
        "right" => 39,
        "down" => 40,
        "delete" => 46,
        "home" => 36,
        "end" => 35,
        "pageup" => 33,
        "pagedown" => 34,
        _ => return None,
    })
}
fn host_state(state: HostStatus) -> &'static str {
    match state {
        HostStatus::Ready => "可连接",
        HostStatus::Busy => "正在使用",
        HostStatus::Offline => "主机失联",
        HostStatus::Disabled => "共享已关闭",
        HostStatus::VpnDisconnected => "VPN 未连接",
    }
}
pub fn human(code: &str) -> String {
    static MESSAGES: std::sync::LazyLock<std::collections::HashMap<String, String>> =
        std::sync::LazyLock::new(|| {
            [
                include_str!("../../../assets/i18n/connection.json"),
                include_str!("../../../assets/i18n/remote-status.json"),
                include_str!("../../../assets/i18n/control-errors.json"),
            ]
            .into_iter()
            .flat_map(|catalog| {
                serde_json::from_str::<std::collections::HashMap<String, String>>(catalog)
                    .expect("validated UI messages")
            })
            .collect()
        });
    if let Some(message) = MESSAGES.get(code) {
        return message.clone();
    }
    match code {
        "numeric_direct_address_required" => "请填写本机可用的 IP 地址",
        "network_service_unavailable" => "网络服务未启动，请先启动客户端后台服务",
        "platform_media_incompatible" => "媒体组件版本不一致，请同步更新客户端和媒体库",
        "remote_invalid_display" => "无法获取显示器，请重新选择",
        "platform_media_unavailable" => "媒体组件不可用，请重新安装客户端",
        "invalid_direct_invitation" => "邀请无效，请重新复制对方的邀请",
        "cannot_connect_this_device" => "请选择另一台远程设备",
        _ => code,
    }
    .into()
}
