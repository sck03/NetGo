//! Shared desktop presentation. Business operations are sent to the Rust runtime.
mod devices;
mod settings;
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
    CAP_AUDIO, CAP_CLIPBOARD, CAP_DOWNLOAD, CAP_INPUT, CAP_UPLOAD, CAP_VIEW, Profile,
};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
actions!(netgo, [Fullscreen, Quit]);
#[derive(Clone, Copy, PartialEq)]
enum Page {
    Devices,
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
    epoch: u64,
    profiles: Vec<Profile>,
    selected: String,
    site_status: Value,
    hosts: Vec<Value>,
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
        window.set_window_title(if remote_only { "NetGo Remote" } else { "NetGo" });
        let mut this = Self {
            runtime,
            remote_only,
            page: Page::Devices,
            dark: false,
            message: String::new(),
            pending: false,
            epoch: 0,
            profiles: vec![],
            selected: String::new(),
            site_status: json!({"state":"disconnected"}),
            hosts: vec![],
            next_host: String::new(),
            invitation: input_state(window, cx, "粘贴远程设备的邀请", false),
            alias: input_state(window, cx, "账号", false),
            password: input_state(window, cx, "密码", true),
            bind: input_state(window, cx, "共享的本机 IP 地址", false),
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
            let runtime = this.runtime.clone();
            cx.spawn(async move |this, cx| {
                loop {
                    let runtime = runtime.clone();
                    let result = netgo_core::runtime()
                        .spawn(async move {
                            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
                            runtime.execute(json!({"operation":"status"})).await
                        })
                        .await;
                    if this
                        .update(cx, |this, cx| {
                            if let Ok(Ok(value)) = result {
                                if value["site_id"] == this.selected || this.selected.is_empty() {
                                    this.site_status = value;
                                    cx.notify();
                                }
                            }
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            })
            .detach();
        }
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
        window.on_window_should_close(cx, |window, _| {
            window.minimize_window();
            false
        });
        if resume {
            if let Ok(snapshot) = this.runtime.device.snapshot() {
                if let Some(address) = snapshot["resume"].as_str().filter(|v| !v.is_empty()) {
                    this.bind
                        .update(cx, |state, cx| state.set_value(address, window, cx));
                    this.start_sharing(cx);
                }
            }
        }
        this
    }
    fn colors(&self) -> (u32, u32, u32, u32, u32) {
        if self.dark {
            (0x10141c, 0x171e2a, 0x263244, 0xe5eaf3, 0x94a3b8)
        } else {
            (0xf5f7fb, 0xffffff, 0xe4e9f2, 0x18243a, 0x64748b)
        }
    }
    fn value(&self, state: &Entity<InputState>, cx: &App) -> String {
        state.read(cx).value().to_string()
    }
    fn request(
        &mut self,
        request: Value,
        cx: &mut Context<Self>,
        apply: impl FnOnce(&mut Self, Value, &mut Context<Self>) + Send + 'static,
    ) {
        self.epoch += 1;
        let epoch = self.epoch;
        let runtime = self.runtime.clone();
        self.pending = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = netgo_core::runtime()
                .spawn(async move { runtime.execute(request).await })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.epoch != epoch {
                    return;
                }
                this.pending = false;
                match result {
                    Ok(Ok(value)) => apply(this, value, cx),
                    Ok(Err(error)) => this.message = human(&error.to_string()),
                    Err(_) => this.message = "操作中断，请重试".into(),
                }
                cx.notify();
            });
        })
        .detach();
    }
}
impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (background, _, _, fg, muted) = self.colors();
        let content = if self.viewer.is_some() && self.page == Page::Devices {
            self.viewport(cx).into_any_element()
        } else {
            match self.page {
                Page::Devices => self.devices(cx).into_any_element(),
                Page::Site => self.site(cx).into_any_element(),
                Page::Transfers => self.transfers(cx).into_any_element(),
                Page::Settings => self.settings(cx).into_any_element(),
            }
        };
        let _ = window;
        h_flex()
            .size_full()
            .bg(rgb(background))
            .text_color(rgb(fg))
            .text_base()
            .on_action(|_: &Fullscreen, window, _| window.toggle_fullscreen())
            .on_action(cx.listener(|this, _: &Quit, _, cx| {
                let viewer = this.viewer.take();
                let sharing = this.sharing.take();
                cx.spawn(async move |this, cx| {
                    let _ = netgo_core::runtime()
                        .spawn_blocking(move || {
                            if let Some(job) = viewer {
                                job.shutdown();
                            }
                            if let Some(job) = sharing {
                                job.shutdown();
                            }
                        })
                        .await;
                    let _ = this.update(cx, |_, cx| cx.quit());
                })
                .detach();
            }))
            .child(self.sidebar(cx))
            .child(
                v_flex()
                    .flex_1()
                    .h_full()
                    .p_6()
                    .gap_5()
                    .child(
                        h_flex()
                            .justify_between()
                            .child(div().text_2xl().font_weight(FontWeight::SEMIBOLD).child(
                                if self.viewer.is_some() {
                                    "远程桌面"
                                } else {
                                    match self.page {
                                        Page::Devices => "连接，让距离更近",
                                        Page::Site => "站点网络",
                                        Page::Transfers => "文件传输",
                                        Page::Settings => "设置",
                                    }
                                },
                            ))
                            .child(div().text_sm().text_color(rgb(muted)).child(
                                if self.sharing.is_some() {
                                    "本机共享已开启"
                                } else {
                                    "本机共享已关闭"
                                },
                            )),
                    )
                    .when(!self.message.is_empty(), |view| {
                        view.child(
                            div()
                                .p_3()
                                .bg(rgb(if self.dark { 0x1e3558 } else { 0xeaf1ff }))
                                .rounded_lg()
                                .child(self.message.clone()),
                        )
                    })
                    .child(
                        div()
                            .id("content")
                            .flex_1()
                            .overflow_y_scroll()
                            .child(content),
                    )
                    .when_some(
                        self.sharing_state.consent.clone(),
                        |view, (peer, offered)| {
                            view.child(
                                v_flex()
                                    .p_4()
                                    .gap_3()
                                    .bg(rgb(0xfff4db))
                                    .text_color(rgb(0x594017))
                                    .rounded_lg()
                                    .child(format!("设备 {} 请求连接本机", peer))
                                    .child(
                                        h_flex()
                                            .gap_3()
                                            .child(
                                                Button::new("consent-view")
                                                    .label("允许仅观看")
                                                    .on_click(cx.listener(|this, _, _, _| {
                                                        if let Some(job) = &this.sharing {
                                                            job.context.decide(CAP_VIEW, 0);
                                                        }
                                                    })),
                                            )
                                            .child(
                                                Button::new("consent-once")
                                                    .label("允许本次请求")
                                                    .on_click(cx.listener(move |this, _, _, _| {
                                                        if let Some(job) = &this.sharing {
                                                            job.context.decide(offered, 0);
                                                        }
                                                    })),
                                            )
                                            .child(
                                                Button::new("consent-remember")
                                                    .label("记住 1 天")
                                                    .on_click(cx.listener(move |this, _, _, _| {
                                                        if let Some(job) = &this.sharing {
                                                            job.context.decide(offered, 1);
                                                        }
                                                    })),
                                            )
                                            .children(
                                                [(7, "记住 7 天"), (30, "记住 30 天")]
                                                    .into_iter()
                                                    .map(|(days, label)| {
                                                        Button::new(label).label(label).on_click(
                                                            cx.listener(move |this, _, _, _| {
                                                                if let Some(job) = &this.sharing {
                                                                    job.context
                                                                        .decide(offered, days);
                                                                }
                                                            }),
                                                        )
                                                    }),
                                            )
                                            .child(
                                                Button::new("consent-deny").label("拒绝").on_click(
                                                    cx.listener(|this, _, _, _| {
                                                        if let Some(job) = &this.sharing {
                                                            job.context.decide(0, 0);
                                                        }
                                                    }),
                                                ),
                                            ),
                                    ),
                            )
                        },
                    ),
            )
    }
}
fn keycode(key: &str) -> Option<u32> {
    if key.len() == 1 {
        let value = key.as_bytes()[0].to_ascii_uppercase();
        if value.is_ascii_alphanumeric() {
            return Some(value as u32);
        }
    }
    Some(match key {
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
fn host_state(state: &str) -> &'static str {
    match state {
        "ready" => "可连接",
        "busy" => "正在使用",
        "offline" => "主机失联",
        "disabled" => "共享已关闭",
        "vpn_disconnected" => "VPN 未连接",
        _ => "状态待刷新",
    }
}
pub fn human(code: &str) -> String {
    match code {
        "remote_connected" | "connected" => "已连接",
        "remote_host_ready" => "本机共享已开启",
        "remote_waiting_consent" => "等待对方确认…",
        "remote_disconnected" | "remote_closed" | "disconnected" => "连接已结束",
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
