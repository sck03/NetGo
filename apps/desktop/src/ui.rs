//! Shared desktop presentation. Business operations are sent to the Rust runtime.
mod devices;
mod settings;
mod sharing;
mod shell;
mod site;
mod transfers;
mod viewer;

use crate::runtime::{RemoteJob, Runtime, SessionState};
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
actions!(netgo, [Fullscreen, Quit]);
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
    stats: String,
    files: Vec<Value>,
    transfers: Vec<Value>,
    quitting: bool,
    profiles: Vec<netgo_core::client::ProfileSummary>,
    selected: String,
    site_status: netgo_core::Status,
    host_filter: Entity<InputState>,
    ready_only: bool,
    hosts: Vec<HostSummary>,
    next_host: String,
    invitation: Entity<InputState>,
    alias: Entity<InputState>,
    password: Entity<InputState>,
    bind: Entity<InputState>,
    site_json: Entity<InputState>,
    text: Entity<InputState>,
    requested: u32,
    internet: bool,
    remember: bool,
    unattended: bool,
    show_import: bool,
    viewer: Option<RemoteJob>,
    sharing: Option<RemoteJob>,
    viewer_state: SessionState,
    sharing_state: SessionState,
    image: Option<Arc<RenderImage>>,
    frame_sequence: u64,
    viewport: Arc<Mutex<Bounds<Pixels>>>,
    focus: FocusHandle,
    modifiers: u32,
    quality: u32,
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
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        set_theme(is_dark(window.appearance()), Some(window), cx);
        window.set_window_title(if remote_only { "NetGo Remote" } else { "NetGo" });
        let host_filter = input_state(window, cx, "搜索已加载的设备名称、系统或编号", false);
        cx.observe(&host_filter, |_, _, cx| cx.notify()).detach();
        let mut this = Self {
            host_filter,
            ready_only: false,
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
            files: vec![],
            transfers: vec![],
            quitting: false,
            profiles: vec![],
            selected: String::new(),
            site_status: netgo_core::Status::default(),
            hosts: vec![],
            next_host: String::new(),
            invitation: input_state(window, cx, "粘贴远程设备的邀请", false),
            alias: input_state(window, cx, "账号", false),
            password: input_state(window, cx, "密码", true),
            bind: input_state(window, cx, "留空自动选择本机地址", false),
            site_json: input_state(window, cx, "粘贴管理员提供的站点配置", false),
            text: input_state(window, cx, "向远程电脑输入文字", false),
            requested: CAP_VIEW,
            internet: false,
            remember: false,
            unattended: false,
            show_import: false,
            viewer: None,
            sharing: None,
            viewer_state: SessionState::default(),
            sharing_state: SessionState::default(),
            image: None,
            frame_sequence: 0,
            viewport: Arc::new(Mutex::new(Bounds::default())),
            focus: cx.focus_handle(),
            modifiers: 0,
            quality: 0,
        };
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
        cx.observe_window_activation(window, |this, window, _| {
            if !window.is_window_active() {
                this.send_input(json!({"type":"release"}));
                this.modifiers = 0;
            }
        })
        .detach();
        cx.on_blur(&this.focus, window, |this, _, _| {
            this.send_input(json!({"type":"release"}));
            this.modifiers = 0;
        })
        .detach();
        let weak = cx.weak_entity();
        window.on_window_should_close(cx, move |_, cx| {
            weak.update(cx, |this, cx| this.quit(cx)).is_err()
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
        let sessions = [self.viewer.take(), self.sharing.take()];
        for job in sessions.iter().flatten() {
            job.stop();
        }
        cx.spawn(async move |this, cx| {
            let _ = netgo_core::runtime()
                .spawn_blocking(move || {
                    for job in sessions.into_iter().flatten() {
                        job.shutdown();
                    }
                })
                .await;
            let _ = this.update(cx, |_, cx| cx.quit());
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
            serde_json::from_str(include_str!("../../../assets/i18n/remote-status.json"))
                .expect("remote status messages")
        });
    if let Some(message) = MESSAGES.get(code) {
        return message.clone();
    }
    match code {
        "connected" => "已连接",
        "control_cancelled" => "已取消",
        "remote_clipboard_failed" => "无法访问远程剪贴板",
        "remote_invalid_file_name" => "文件名无效，请重新选择",
        "remote_file_offset" => "传输进度不一致，请重新传输",
        "remote_input_interrupted" => "远程输入未送达，请重试",
        "site_trust_changed" => "站点信任信息有变更，请核对后重新导入",
        "disconnect_before_forget" => "请先断开当前站点，再清除登录信息",
        "disconnect_before_import" => "请先断开当前站点，再导入配置",
        "profile_revision_conflict" => "同一版本的配置内容不一致",
        "profile_revision_rollback" => "配置版本过旧，请重新导出",
        "unattended_trust_changed" => "站点信任信息已变化，请重新登录",
        "numeric_direct_address_required" => "请填写本机可用的 IP 地址",
        "invalid_credentials" => "账号或密码错误",
        "session_ended" => "会话已结束，请确认授权后重新连接",
        "network_worker_stopped" => "网络接口已关闭，请重新连接",
        "internet_not_granted" => "没有互联网出口权限，请取消出口选项或联系管理员",
        "device_limit" => "已达到设备数上限，请联系管理员移除旧设备",
        "profile_too_large" => "站点配置不能超过 1 MiB",
        "session_conflict" => "已有在线会话，请确认是否替换",
        "remote_command_busy" => "操作队列已满，请稍后重试",
        "remote_site_disconnected" => "站点已断开，请重新连接",
        "invalid_remembered_login" | "not_found" => "未找到有效记录，请重新登录",
        "disconnecting" => "正在断开…",
        "failed" => "连接失败",
        "negotiating" => "正在建立网络路径…",
        "remote_host_ready" => "本机共享已开启",
        "disconnected" => "连接已结束",
        "probing" | "authenticating" | "connecting" => "正在连接…",
        "recovering" => "正在恢复连接…",
        "network_service_unavailable" => "网络服务未启动，请先启动客户端后台服务",
        "platform_media_unavailable" => "媒体组件不可用，请重新安装客户端",
        "invalid_direct_invitation" => "邀请无效，请重新复制对方的邀请",
        "cannot_connect_this_device" => "请选择另一台远程设备",
        "unauthorized" => "登录已失效，请重新连接",
        "forbidden" => "当前操作未获授权",
        _ => code,
    }
    .into()
}
