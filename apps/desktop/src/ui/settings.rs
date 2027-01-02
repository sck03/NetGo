use super::*;
use netgo_core::remote::device::AUTO_ADDRESS;
use netgo_core::remote::recovery::SiteResume;
mod access;
pub(super) use access::AccessDraft;

pub(super) type DeviceCompletion = tokio::sync::watch::Receiver<Option<Result<(), String>>>;

enum DeviceSettingsAction {
    Refresh,
    Initialize(bool),
    LoginStartup(bool),
    Resume(String, String),
    SiteResume(Option<SiteResume>),
    Revoke(String),
    Edit(String, u32, Option<u32>),
    Password(zeroize::Zeroizing<String>, u32),
    DisablePassword,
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

    pub(super) fn set_site_resume(&mut self, choice: Option<SiteResume>, cx: &mut Context<Self>) {
        self.update_device_settings(DeviceSettingsAction::SiteResume(choice), cx);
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
        let ticket = self.recovery.ticket();
        let runtime = self.runtime.clone();
        let (completed, completion) = tokio::sync::watch::channel(None);
        self.device_completion = Some(completion);
        let task = netgo_core::runtime().spawn_blocking(move || {
            let result = match &action {
                DeviceSettingsAction::LoginStartup(enabled) => runtime.set_login_startup(*enabled),
                DeviceSettingsAction::Resume(address, mapping) => {
                    runtime.set_direct_resume(address, mapping)
                }
                DeviceSettingsAction::SiteResume(choice) => {
                    runtime.set_site_resume(choice.as_ref())
                }
                DeviceSettingsAction::Revoke(id) => runtime.device.revoke(id),
                DeviceSettingsAction::Edit(id, caps, days) => {
                    runtime.device.edit_grant(id, *caps, *days)
                }
                DeviceSettingsAction::Password(password, caps) => {
                    runtime.device.set_access_password(password, *caps)
                }
                DeviceSettingsAction::DisablePassword => runtime.device.disable_access_password(),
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
            let site = runtime.site_resume().map_err(|e| human(&e.to_string()));
            (result, snapshot, startup, site, action)
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            completed.send_replace(Some(match &result {
                Ok((operation, ..)) => operation.clone(),
                Err(error) => Err(error.to_string()),
            }));
            let _ = this.update(cx, |this, cx| {
                this.device_pending = false;
                this.device_completion = None;
                match result {
                    Ok((operation, snapshot, startup, site, action)) => {
                        let succeeded = operation.is_ok();
                        let mut errors = Vec::new();
                        if let Err(error) = operation {
                            errors.push(format!("无法更新设备设置：{error}"));
                        }
                        match snapshot {
                            Ok(snapshot) => {
                                this.device_snapshot = snapshot;
                                this.schedule_grant_expiry(cx);
                            }
                            Err(error) => errors.push(format!("无法读取设备设置：{error}")),
                        }
                        match startup {
                            Ok(startup) => this.login_startup = startup,
                            Err(error) => errors.push(format!("无法读取登录启动设置：{error}")),
                        }
                        match site {
                            Ok(choice) => this.site_resume = choice,
                            Err(error) => errors.push(format!("无法读取站点恢复设置：{error}")),
                        }
                        this.reconcile_recovery(cx);
                        if !errors.is_empty() {
                            this.message = errors.join("；");
                        } else if succeeded && !this.quitting {
                            match action {
                                DeviceSettingsAction::Initialize(resume)
                                    if ticket == this.recovery.ticket() =>
                                {
                                    this.restore_sharing(resume, cx)
                                }
                                DeviceSettingsAction::Resume(..)
                                | DeviceSettingsAction::SiteResume(_) => {
                                    if this.sharing.is_some() {
                                        this.arm_active_share(cx);
                                    }
                                }
                                DeviceSettingsAction::Revoke(_) => {
                                    this.message = "已撤销该设备的授权".into();
                                }
                                DeviceSettingsAction::Edit(..) => {
                                    this.message = "可信设备授权已更新".into()
                                }
                                DeviceSettingsAction::Password(..) => {
                                    this.message =
                                        "访问密码与权限已保存，请将密码与邀请分开发送。".into()
                                }
                                DeviceSettingsAction::DisablePassword => {
                                    this.message = "已关闭密码访问并终止相应连接。".into()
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

    fn schedule_grant_expiry(&mut self, cx: &mut Context<Self>) {
        // Refresh at the first deadline, even with the settings page left open.
        // Replacing the GPUI task cancels the previous timer on a grant change.
        self.grant_expiry = self
            .device_snapshot
            .devices
            .values()
            .map(|v| v.expires)
            .min()
            .map(|deadline| {
                let remaining = (deadline - netgo_domain::now().timestamp()).max(0);
                cx.spawn(async move |this, cx| {
                    cx.background_executor()
                        .timer(std::time::Duration::from_secs(remaining as u64))
                        .await;
                    let _ = this.update(cx, |this, cx| this.refresh_device_settings(cx));
                })
            });
    }

    pub(super) fn settings(&self, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex().gap_4()
            .child(self.trusted_devices(cx))
            .when(!self.runtime.remote_only(), |v| v.child(self.site_recovery_panel(cx)))
            .child(self.panel()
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
            )
    }

    fn trusted_devices(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let snapshot = &self.device_snapshot;
        let enabled = !snapshot.resume.is_empty();
        // Display handles are session-local. Never persist a non-default
        // selection or the single-session permission to change displays.
        let can_enable =
            snapshot.unattended() && self.share_settings.display == 0 && self.site_resume.is_none();
        let address = if enabled {
            snapshot.resume.as_str()
        } else {
            ""
        };
        let mode = if address == AUTO_ADDRESS
            || (!enabled && self.bind.read(cx).value().trim().is_empty())
        {
            "自动选择本机地址".to_owned()
        } else if enabled {
            format!("固定地址 {address}")
        } else {
            format!("固定地址 {}", self.bind.read(cx).value().trim())
        };
        let hint = if enabled && !self.login_startup {
            "登录启动项不可用。请检查系统设置后重新启用登录恢复。"
        } else if self.site_resume.is_some() {
            "已选择通过站点恢复。如要改为直连，请先关闭站点恢复。"
        } else if !enabled && !snapshot.unattended() {
            "请先设置访问密码，或在首次连接确认时信任一台设备。"
        } else if !enabled && self.share_settings.display != 0 {
            "指定屏幕仅本次有效。若要登录后自动共享，请先选择系统默认屏幕。"
        } else {
            "登录恢复只共享系统默认屏幕，仍遵循系统选屏与权限提示。关闭登录启动会同时关闭恢复。"
        };
        self.panel()
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("无人值守 · 直连"),
                    )
                    .child(
                        Button::new("refresh-device-settings")
                            .ghost()
                            .label(if self.device_pending {
                                "正在更新…"
                            } else {
                                "刷新"
                            })
                            .disabled(self.device_pending)
                            .on_click(
                                cx.listener(|this, _, _, cx| this.refresh_device_settings(cx)),
                            ),
                    )
                    .child(Button::new("manage-sharing").label("管理共享").on_click(
                        cx.listener(|this, _, window, cx| this.navigate(Page::Sharing, window, cx)),
                    )),
            )
            .child(div().text_sm().child(format!(
                "{}  ·  本机设备码 {}",
                self.share_label(),
                snapshot.host
            )))
            .child(
                Checkbox::new("resume-sharing")
                    .label(format!("登录系统后恢复直连共享 · {mode}"))
                    .checked(enabled)
                    .disabled(self.device_pending || (!enabled && !can_enable))
                    .on_click(cx.listener(|this, checked, _, cx| {
                        let address = if !checked {
                            String::new()
                        } else if this.bind.read(cx).value().trim().is_empty() {
                            AUTO_ADDRESS.to_owned()
                        } else {
                            this.value(&this.bind, cx).trim().to_owned()
                        };
                        let mapping = if *checked {
                            match this.direct_mapping(cx) {
                                Ok(mapping) => mapping,
                                Err(error) => {
                                    this.message = human(&error.to_string());
                                    cx.notify();
                                    return;
                                }
                            }
                        } else {
                            String::new()
                        };
                        this.update_device_settings(
                            DeviceSettingsAction::Resume(address, mapping),
                            cx,
                        );
                    })),
            )
            .child(div().text_sm().text_color(rgb(self.colors().4)).child(hint))
            .child(self.password_access(cx))
            .when_some(snapshot.last_access.as_ref(), |panel, last| {
                panel.child(self.last_access(last))
            })
            .when(!snapshot.devices.is_empty(), |panel| {
                panel.child(div().text_sm().child(
                    "修改或撤销会终止该设备的可信连接。最后一项无人值守授权失效时关闭登录恢复。",
                ))
            })
            .children(snapshot.devices.iter().map(|(code, grant)| {
                let id = code.clone();
                let edit = code.clone();
                let caps = grant.caps;
                let expiry = chrono::DateTime::from_timestamp(grant.expires, 0)
                    .map(|t| {
                        t.with_timezone(&chrono::Local)
                            .format("%Y-%m-%d %H:%M")
                            .to_string()
                    })
                    .unwrap_or_else(|| "时间无效".into());
                v_flex()
                    .gap_2()
                    .child(
                        h_flex()
                            .gap_3()
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap_1()
                                    .child(div().text_sm().child(code.clone()))
                                    .child(div().text_xs().text_color(rgb(self.colors().4)).child(
                                        format!(
                                            "{}  ·  {expiry} 到期",
                                            devices::access_label(grant.caps)
                                        ),
                                    )),
                            )
                            .child(
                                Button::new(format!("edit-{id}"))
                                    .label("编辑")
                                    .disabled(self.device_pending)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.access.edit(&edit, caps);
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new(id.clone())
                                    .label("撤销")
                                    .disabled(self.device_pending)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.access = Default::default();
                                        this.update_device_settings(
                                            DeviceSettingsAction::Revoke(id.clone()),
                                            cx,
                                        );
                                    })),
                            ),
                    )
                    .when(self.access.editing(code), |v| {
                        v.child(self.grant_editor(code, caps, cx))
                    })
            }))
    }
}
