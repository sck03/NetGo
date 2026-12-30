use super::*;

pub(super) type DeviceCompletion = tokio::sync::watch::Receiver<Option<Result<(), String>>>;

#[derive(Clone)]
enum DeviceSettingsAction {
    Refresh,
    Initialize(bool),
    LoginStartup(bool),
    Resume(String),
    Revoke(String),
}

impl Workspace {
    pub(super) fn initialize_device_settings(&mut self, resume: bool, cx: &mut Context<Self>) {
        self.update_device_settings(DeviceSettingsAction::Initialize(resume), cx);
    }

    pub(super) fn refresh_device_settings(&mut self, cx: &mut Context<Self>) {
        self.update_device_settings(DeviceSettingsAction::Refresh, cx);
    }

    pub(super) fn set_login_startup(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.update_device_settings(DeviceSettingsAction::LoginStartup(enabled), cx);
    }

    fn update_device_settings(&mut self, action: DeviceSettingsAction, cx: &mut Context<Self>) {
        if self.quitting {
            return;
        }
        if self.device_pending {
            if matches!(action, DeviceSettingsAction::Refresh) {
                self.device_refresh_queued = true;
            } else {
                self.message = "设备设置正在更新，请稍候再试。".into();
                cx.notify();
            }
            return;
        }
        self.device_pending = true;
        let runtime = self.runtime.clone();
        let operation = action.clone();
        let (completed, completion) = tokio::sync::watch::channel(None);
        self.device_completion = Some(completion);
        let task = netgo_core::runtime().spawn_blocking(move || {
            let result = match operation {
                DeviceSettingsAction::LoginStartup(enabled) => runtime.set_login_startup(enabled),
                DeviceSettingsAction::Resume(address) => runtime.device.resume(&address, ""),
                DeviceSettingsAction::Revoke(id) => runtime.device.revoke(&id),
                DeviceSettingsAction::Refresh | DeviceSettingsAction::Initialize(_) => Ok(()),
            }
            .map_err(|error| human(&error.to_string()));
            // Snapshot may expire grants and persist them; it belongs off the
            // render thread just like the OS startup probe.
            let snapshot = runtime
                .device
                .snapshot()
                .map_err(|error| human(&error.to_string()));
            let startup = runtime
                .login_startup_enabled()
                .map_err(|error| human(&error.to_string()));
            (result, snapshot, startup)
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            completed.send_replace(Some(match &result {
                Ok((operation, _, _)) => operation.clone(),
                Err(error) => Err(error.to_string()),
            }));
            let _ = this.update(cx, |this, cx| {
                this.device_pending = false;
                this.device_completion = None;
                match result {
                    Ok((operation, snapshot, startup)) => {
                        let succeeded = operation.is_ok();
                        let mut errors = Vec::new();
                        if let Err(error) = operation {
                            errors.push(format!("无法更新设备设置：{error}"));
                        }
                        match snapshot {
                            Ok(snapshot) => this.device_snapshot = snapshot,
                            Err(error) => errors.push(format!("无法读取设备设置：{error}")),
                        }
                        match startup {
                            Ok(startup) => this.login_startup = startup,
                            Err(error) => errors.push(format!("无法读取登录启动设置：{error}")),
                        }
                        if !errors.is_empty() {
                            this.message = errors.join("；");
                        }
                        if succeeded && !this.quitting {
                            match action {
                                DeviceSettingsAction::Initialize(resume) => {
                                    if let Some(address) = this.device_snapshot["resume"]
                                        .as_str()
                                        .filter(|value| !value.is_empty())
                                    {
                                        let address = address.to_owned();
                                        let bind = this.bind.clone();
                                        let _ = this.main_window.update(cx, |_, window, cx| {
                                            if bind.read(cx).value().is_empty() {
                                                bind.update(cx, |state, cx| {
                                                    state.set_value(address, window, cx)
                                                });
                                            }
                                        });
                                        if resume && this.sharing.is_none() {
                                            this.page = Page::Sharing;
                                            this.start_sharing(cx);
                                        }
                                    }
                                }
                                DeviceSettingsAction::Revoke(_) if !this.site_share => {
                                    this.stop_sharing(cx);
                                }
                                _ => {}
                            }
                        }
                    }
                    Err(error) => this.message = format!("设备设置操作中断，请重试：{error}"),
                }
                this.sync_tray();
                if std::mem::take(&mut this.device_refresh_queued) {
                    this.refresh_device_settings(cx);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn settings(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let snapshot = &self.device_snapshot;
        let resume = snapshot["resume"].as_str().unwrap_or_default();
        self.panel()
            .child(div().font_weight(FontWeight::SEMIBOLD).child("外观"))
            .child(
                h_flex().gap_2().children(
                    [
                        (None, "跟随系统"),
                        (Some(false), "浅色"),
                        (Some(true), "深色"),
                    ]
                    .into_iter()
                    .map(|(mode, label)| {
                        Button::new(label)
                            .label(label)
                            .when(mode == (!self.follow_system).then_some(self.dark), |b| {
                                b.primary()
                            })
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.follow_system = mode.is_none();
                                this.dark = mode.unwrap_or_else(|| is_dark(window.appearance()));
                                set_theme(this.dark, Some(window), cx);
                                this.save_preferences();
                                cx.notify();
                            }))
                    }),
                ),
            )
            .child(div().child("共享画质（下次开启共享时生效）"))
            .child(
                h_flex().gap_3().children(
                    [
                        (0, "自动"),
                        (1, "流畅"),
                        (2, "均衡"),
                        (3, "清晰"),
                        (4, "高帧率"),
                    ]
                    .into_iter()
                    .map(|(quality, label)| {
                        Button::new(label)
                            .label(label)
                            .when(self.share_settings.quality == quality, |button| {
                                button.primary()
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.share_settings.quality = quality;
                                this.save_preferences();
                                cx.notify();
                            }))
                    }),
                ),
            )
            .child(div().child("视频编码"))
            .child(
                h_flex()
                    .gap_2()
                    .children([(false, "H.264"), (true, "优先 AV1")].into_iter().map(
                        |(av1, label)| {
                            Button::new(label)
                                .label(label)
                                .when(self.share_settings.prefer_av1 == av1, |button| {
                                    button.primary()
                                })
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.share_settings.prefer_av1 = av1;
                                    this.save_preferences();
                                    cx.notify();
                                }))
                        },
                    )),
            )
            .child(div().text_sm().text_color(rgb(self.colors().4)).child(
                if self.share_settings.prefer_av1 {
                    "AV1 可节省带宽，软件编码会增加 CPU 占用。任一端无法启动时自动回退至 H.264。"
                } else {
                    "优先使用硬件编码，适合低延迟操作。"
                },
            ))
            .child(
                Checkbox::new("login-startup")
                    .label("登录系统时启动 NetGo")
                    .checked(self.login_startup)
                    .disabled(self.device_pending)
                    .on_click(cx.listener(|this, checked, _, cx| this.set_login_startup(*checked, cx))),
            )
            .child(
                Checkbox::new("close-to-tray")
                    .label("关闭主窗口时保留后台运行")
                    .checked(self.minimize_on_close)
                    .on_click(cx.listener(|this, checked, _, cx| {
                        this.minimize_on_close = *checked;
                        this.save_preferences();
                        cx.notify();
                    })),
            )
            .child(div().text_sm().text_color(rgb(self.colors().4)).child(
                "后台运行时可通过系统托盘打开主窗口、停止共享或退出；托盘不可用时保留在任务栏。关闭此选项后，关闭主窗口会结束全部连接并退出。登录启动不会自动授权远程设备。",
            ))
            .child(
                Checkbox::new("resume-sharing")
                    .label(if resume.is_empty() {
                        "登录系统后恢复直连共享（需先授权可信设备）".to_owned()
                    } else {
                        format!("登录系统后恢复直连共享  {resume}")
                    })
                    .checked(!resume.is_empty())
                    .disabled(self.device_pending)
                    .on_click(cx.listener(|this, checked, _, cx| {
                        let address = if *checked {
                            this.direct_address(cx)
                        } else {
                            Ok(String::new())
                        };
                        match address {
                            Ok(address) => this.update_device_settings(DeviceSettingsAction::Resume(address), cx),
                            Err(error) => {
                                this.message = error;
                                cx.notify();
                            }
                        }
                    })),
            )
            .child(div().child(format!("本机设备码：{}", self.runtime.device_code())))
            .child(Button::new("refresh-device-settings")
                .ghost()
                .label(if self.device_pending { "正在更新设备设置…" } else { "刷新设备设置" })
                .disabled(self.device_pending)
                .on_click(cx.listener(|this, _, _, cx| this.refresh_device_settings(cx))))
            .child(
                div()
                    .text_sm()
                    .child("可信设备授权可随时撤销。共享与观看可以分别停止。"),
            )
            .children(
                snapshot["devices"]
                    .as_object()
                    .cloned()
                    .unwrap_or_default()
                    .into_iter()
                    .map(|(code, grant)| {
                        let id = code.clone();
                        h_flex()
                            .gap_3()
                            .child(
                                div()
                                    .flex_1()
                                    .child(format!("{} · 到期 {}", code, grant["expires"])),
                            )
                            .child(Button::new(id.clone()).label("撤销").disabled(self.device_pending).on_click(cx.listener(
                                move |this, _, _, cx| {
                                    this.update_device_settings(DeviceSettingsAction::Revoke(id.clone()), cx);
                                },
                            )))
                    }),
            )
    }
}
