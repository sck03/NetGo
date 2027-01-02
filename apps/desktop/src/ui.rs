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
mod path;
mod persistence;
mod preferences;
mod recovery;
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
        input::{Input, InputEvent, InputState},
        *,
    },
    prelude::*,
    *,
};
use netgo_core::remote::engine::ViewerCommand;
use netgo_domain::{
    CAP_ALL, CAP_AUDIO, CAP_CLIPBOARD, CAP_DOWNLOAD, CAP_INPUT, CAP_UPLOAD, CAP_VIEW,
    DEFAULT_REMOTE_CAPS, HostStatus, HostSummary, Profile,
};
use serde_json::Value;
use std::sync::Arc;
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
    shared_mapping: String,
    site_resume: Option<netgo_core::remote::recovery::SiteResume>,
    recovery: netgo_core::remote::recovery::Recovery,
    recovery_task: Option<Task<()>>,
    path_task: Option<Task<()>>,
    recovery_note: String,
    restored: bool,
    expanded: bool,
    recent: Vec<viewer::RecentDirect>,
    bookmarks: bookmarks::Bookmarks,
    persistence: persistence::Persistence,
    inventory: inventory::DeviceList,
    focus: FocusHandle,
    list_focus: FocusHandle,
    viewer_window: Option<(AnyWindowHandle, WeakEntity<session::SessionWindow>)>,
    view: viewer::ViewerPresentation,
    quitting: bool,
    profiles: Vec<netgo_core::client::ProfileSummary>,
    selected: String,
    site_status: netgo_core::Status,
    host_filter: Entity<InputState>,
    reset_filter: bool,
    invitation: Entity<InputState>,
    direct_secret: Option<Entity<InputState>>,
    access: settings::AccessDraft,
    advanced_network: bool,
    alias: Entity<InputState>,
    password: Entity<InputState>,
    bind: Entity<InputState>,
    mapping: Entity<InputState>,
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
    device_snapshot: netgo_core::remote::device::DeviceSnapshot,
    grant_expiry: Option<Task<()>>,
    device_pending: bool,
    device_refresh_queued: bool,
    device_completion: Option<settings::DeviceCompletion>,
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
        resume: bool,
        background: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let remote_only = runtime.remote_only();
        set_theme(is_dark(window.appearance()), Some(window), cx);
        window.set_window_title(caption::workspace_title(remote_only));
        let host_filter = input_state(window, cx, "搜索站点内的设备名称、系统或编号", false);
        cx.observe(&host_filter, |this, field, cx| {
            this.search_hosts(field.read(cx).value().trim().to_owned(), cx);
        })
        .detach();
        let invitation = input_state(window, cx, "粘贴远程设备的邀请", false);
        cx.observe(&invitation, |_, _, cx| cx.notify()).detach();
        cx.subscribe(&invitation, |this, field, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.select_direct_permissions(field.read(cx).value().trim());
            } else if matches!(event, InputEvent::PressEnter { .. })
                && this.page == Page::Devices
                && this.viewer.is_none()
                && this.invitation_target(cx).is_some_and(|r| r.is_ok())
            {
                this.start_view(None, cx);
            }
        })
        .detach();
        let mut this = Self {
            host_filter,
            reset_filter: false,
            bookmarks: bookmarks::Bookmarks::load(&runtime.root),
            persistence: persistence::Persistence::new(runtime.root.clone()),
            inventory: inventory::DeviceList::default(),
            focus: cx.focus_handle(),
            list_focus: cx.focus_handle(),
            viewer_window: None,
            view: viewer::ViewerPresentation::default(),
            runtime,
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
            shared_mapping: String::new(),
            site_resume: None,
            recovery: Default::default(),
            recovery_task: None,
            path_task: None,
            recovery_note: String::new(),
            restored: false,
            expanded: false,
            recent: vec![],
            quitting: false,
            profiles: vec![],
            selected: String::new(),
            site_status: netgo_core::Status::default(),
            invitation,
            direct_secret: None,
            access: Default::default(),
            advanced_network: false,
            alias: input_state(window, cx, "账号", false),
            password: input_state(window, cx, "密码", true),
            bind: input_state(window, cx, "本机监听 IP，留空自动选择", false),
            mapping: input_state(window, cx, "已有映射时填写，例如 192.0.2.88:45202", false),
            site_json: input_state(window, cx, "粘贴管理员提供的站点配置", false),
            requested: DEFAULT_REMOTE_CAPS,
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
            device_snapshot: Default::default(),
            grant_expiry: None,
            device_pending: false,
            device_refresh_queued: false,
            device_completion: None,
            minimize_on_close: true,
        };
        this.restore_preferences(window, cx);
        let mut saves = this.persistence.subscribe();
        cx.spawn(async move |this, cx| {
            while saves.changed().await.is_ok() {
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        })
        .detach();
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
        this.initialize_tray(cx);
        this.initialize_device_settings(resume, cx);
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
        self.cancel_recovery();
        self.inventory.cancel();
        let sessions = [self.viewer.take(), self.sharing.take()];
        if sessions[0].is_some() {
            self.finish_view(SessionState {
                status: "remote_disconnected".into(),
                finished: true,
                ..SessionState::default()
            });
        }
        self.sharing_state = SessionState::default();
        self.sync_tray();
        for job in sessions.iter().flatten() {
            job.stop();
        }
        cx.notify();
        // Never block the UI thread on capture, codec or network teardown.
        let persistence = self.persistence.clone();
        let mut device_completion = self.device_completion.clone();
        let stopped = netgo_core::runtime().spawn(async move {
            let cleanup = tokio::task::spawn_blocking(move || {
                for job in sessions.into_iter().flatten() {
                    job.shutdown();
                }
            });
            let (saved, _) = tokio::join!(
                persistence.flush(),
                tokio::time::timeout(std::time::Duration::from_secs(3), cleanup)
            );
            let device_saved = if let Some(completion) = &mut device_completion {
                loop {
                    if let Some(result) = completion.borrow_and_update().clone() {
                        break result;
                    }
                    if completion.changed().await.is_err() {
                        break Err("设备设置操作中断，请重试".into());
                    }
                }
            } else {
                Ok(())
            };
            saved.and(device_saved)
        });
        cx.spawn(async move |this, cx| match stopped.await {
            Ok(Ok(())) => cx.update(|cx| cx.quit()),
            result => {
                let error = match result {
                    Ok(Err(error)) => error,
                    Err(error) => error.to_string(),
                    Ok(Ok(())) => unreachable!(),
                };
                let _ = this.update(cx, |this, cx| {
                    this.quitting = false;
                    this.message =
                        format!("设置尚未保存，退出已暂停。请检查数据目录后重试：{error}");
                    this.show_main(cx);
                    cx.notify();
                });
            }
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
        "network_service_unavailable" => "暂时无法连接网络服务，请检查服务状态",
        "network_service_owner_invalid" => "系统网络服务的安装账号记录无效，请联系管理员核对安装。",
        "network_service_start_denied" => "无法启动系统网络服务，请联系管理员检查服务和启动权限。",
        "network_service_start_cancelled" => "网络服务未启动，请在系统提示中确认授权。",
        "network_service_timeout" => "网络服务响应超时，请稍后重试。",
        "platform_media_incompatible" => "媒体组件版本不一致，请同步更新客户端和媒体库",
        "remote_invalid_display" => "无法获取显示器，请重新选择",
        "platform_media_unavailable" => "媒体组件不可用，请重新安装客户端",
        "invalid_direct_invitation" => "邀请无效，请重新复制对方的邀请",
        "cannot_connect_this_device" => "请选择另一台远程设备",
        "direct_device_limit" => "信任设备已达 12 台，本次连接已拒绝。请先在设置中撤销旧设备。",
        "direct_storage_failed" => "未能保存本机授权，请检查安全存储后重试。",
        "direct_startup_failed" => "无法更新系统登录启动项，请检查当前账号的启动权限。",
        "direct_startup_unavailable" => "当前环境不允许设置登录启动，请在正常桌面环境中重试。",
        "direct_identity_corrupt" => "无法读取本机设备身份，请检查安全存储。",
        "invalid_direct_grant" => "可信设备授权无效，请刷新设备列表后重试。",
        "invalid_direct_capabilities" => "授权范围无效，请重新选择权限。",
        "invalid_direct_port" => "端口无效，请检查连接地址。",
        "home_unavailable" => "无法读取当前账号的主目录。",
        "sharing_failed" => "无法开启共享，请检查网络和屏幕权限。",
        _ => code,
    }
    .into()
}
