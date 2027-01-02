use super::*;
use netgo_core::remote::{device, recovery::SiteResume};

impl Workspace {
    pub(super) fn bind_choice(&self, cx: &App) -> String {
        let address = self.value(&self.bind, cx);
        if address.trim().is_empty() {
            device::AUTO_ADDRESS.into()
        } else {
            address.trim().into()
        }
    }

    pub(super) fn direct_mapping(&self, cx: &App) -> netgo_domain::Result<String> {
        let mapping = self.value(&self.mapping, cx);
        if !mapping.trim().is_empty() && self.bind_choice(cx) == device::AUTO_ADDRESS {
            return Err(netgo_domain::Error::Invalid("sharing_mapping_needs_bind"));
        }
        device::mapping_from_socket(mapping.trim())
    }

    pub(super) fn share_ready(&self) -> bool {
        self.sharing.is_some() && self.sharing_state.status == "remote_host_ready"
    }

    pub(super) fn can_copy_invitation(&self) -> bool {
        self.share_ready()
            && !self.site_share
            && !self.sharing_state.capturing
            && self.sharing_state.consent.is_none()
    }

    pub(super) fn share_label(&self) -> &'static str {
        if self.recovering() {
            "共享已暂停，等待恢复"
        } else if self.sharing.is_none() {
            "本机未共享"
        } else if self.sharing_state.capturing {
            "正在共享本机画面"
        } else if self.sharing_state.consent.is_some() {
            "有连接请求待确认"
        } else if self.share_ready() {
            "共享已开启，等待连接"
        } else {
            "正在准备共享"
        }
    }

    pub(super) fn copy_invitation(&mut self, cx: &mut Context<Self>) {
        if !self.can_copy_invitation() {
            return;
        }
        self.message = match netgo_core::remote::device::invitation(
            &self.runtime.device.identity,
            &self.shared_address,
            29991,
            &self.shared_mapping,
        ) {
            Ok(invitation) => {
                cx.write_to_clipboard(ClipboardItem::new_string(invitation));
                "已复制连接邀请".into()
            }
            Err(error) => human(&error.to_string()),
        };
        cx.notify();
    }

    pub(super) fn start_sharing(&mut self, cx: &mut Context<Self>) {
        if self.sharing.is_some() {
            return;
        }
        self.cancel_recovery();
        match self.open_sharing(cx) {
            Ok(()) => self.arm_active_share(cx),
            Err(error) => self.message = human(&error.to_string()),
        }
        cx.notify();
    }

    pub(super) fn open_sharing(&mut self, cx: &mut Context<Self>) -> netgo_domain::Result<()> {
        let site = self
            .site_share
            .then(|| (self.selected.clone(), self.site_status.generation));
        let (address, mapping) = if self.site_share {
            if !self.site_connected() {
                return Err(netgo_domain::Error::Unavailable("remote_site_disconnected"));
            }
            (String::new(), String::new())
        } else {
            (
                device::local_address(&self.bind_choice(cx))?,
                self.direct_mapping(cx)?,
            )
        };
        let job = self.runtime.share(
            &address,
            site,
            CAP_ALL,
            self.site_share && self.unattended,
            self.share_settings,
        )?;
        self.share_settings.allow_display_switch = false;
        self.shared_address = address;
        self.shared_mapping = mapping;
        self.watch(job, false, cx);
        self.message.clear();
        Ok(())
    }

    pub(super) fn consent(
        &self,
        id: u64,
        peer: String,
        caps: u32,
        seconds: u64,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let direct = self
            .sharing
            .as_ref()
            .is_some_and(|job| job.context.site.is_none());
        let choice = |label: SharedString, allowed, days| {
            Button::new(label.clone())
                .label(label)
                .when(allowed == CAP_VIEW && days == 0, |b| b.primary())
                .on_click(cx.listener(move |this, _, _, _| {
                    if let Some(job) = &this.sharing {
                        job.context.decide(id, allowed, days);
                    }
                }))
        };
        self.panel()
            .border_color(rgb(self.accent()))
            .child(div().font_weight(FontWeight::SEMIBOLD).child(format!(
                "{} {} 请求连接",
                if direct { "设备" } else { "站点用户" },
                peer
            )))
            .child(format!("请求权限  {}", devices::access_label(caps)))
            .child(
                div()
                    .text_sm()
                    .child(format!("剩余 {seconds} 秒 · 超时将自动取消")),
            )
            .child(
                h_flex()
                    .gap_2()
                    .flex_wrap()
                    .child(choice("拒绝".into(), 0, 0))
                    .child(choice("仅允许观看".into(), CAP_VIEW, 0))
                    .when(caps != CAP_VIEW, |v| {
                        v.child(choice("本次允许全部".into(), caps, 0))
                    }),
            )
            .when(direct, |v| {
                v.child(div().text_sm().child(
                    "无人值守 · 核对设备码后，可在下列期限内允许该设备按上述权限免确认连接。",
                ))
                .child(
                    h_flex().gap_2().flex_wrap().children(
                        device::TRUST_DAYS
                            .map(|days| choice(format!("信任 {days} 天").into(), caps, days)),
                    ),
                )
            })
    }

    fn load_displays(&mut self, cx: &mut Context<Self>) {
        if self.scanning || self.sharing.is_some() {
            return;
        }
        self.scanning = true;
        cx.spawn(async move |this, cx| {
            let result = netgo_core::runtime()
                .spawn_blocking(Runtime::displays)
                .await;
            let _ = this.update(cx, |this, cx| {
                this.scanning = false;
                match result {
                    Ok(Ok(displays)) => {
                        if displays.is_empty() {
                            this.message = "由系统提供屏幕选择或使用默认桌面".into();
                        }
                        this.displays = displays;
                    }
                    Ok(Err(error)) => this.message = human(&error.to_string()),
                    Err(_) => this.message = human("remote_invalid_display"),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    fn display_picker(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let selected = self
            .displays
            .iter()
            .find(|d| d.id == self.share_settings.display);
        v_flex()
            .gap_2()
            .child(
                h_flex()
                    .justify_between()
                    .child(if self.share_settings.display == 0 {
                        "共享范围 · 系统默认屏幕或系统选屏器"
                    } else if selected.is_some() {
                        "共享范围 · 仅所选屏幕"
                    } else {
                        "所选屏幕已断开，请重新选择"
                    })
                    .child(
                        Button::new("displays")
                            .label(if self.scanning {
                                "读取中…"
                            } else {
                                "选择屏幕"
                            })
                            .disabled(self.scanning)
                            .on_click(cx.listener(|this, _, _, cx| this.load_displays(cx))),
                    ),
            )
            .when(
                !self.displays.is_empty() || self.share_settings.display != 0,
                |v| {
                    v.child(
                        h_flex()
                            .gap_2()
                            .flex_wrap()
                            .child(
                                Button::new("default-display")
                                    .label("系统默认")
                                    .when(self.share_settings.display == 0, |b| b.primary())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.share_settings.display = 0;
                                        cx.notify();
                                    })),
                            )
                            .children(self.displays.iter().enumerate().map(|(i, d)| {
                                let id = d.id;
                                Button::new(("display", i))
                                    .label(format!(
                                        "屏幕 {} · {}×{} ({}, {})",
                                        i + 1,
                                        d.width,
                                        d.height,
                                        d.left,
                                        d.top
                                    ))
                                    .when(id == self.share_settings.display, |b| b.primary())
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.share_settings.display = id;
                                        cx.notify();
                                    }))
                            })),
                    )
                },
            )
    }

    fn readiness(&self) -> String {
        if self.sharing_state.consent.is_some() {
            return "等待本机决定是否允许这次连接".into();
        }
        if self.sharing_state.capturing {
            return format!(
                "当前连接  ·  {}",
                devices::access_label(self.sharing_state.capabilities)
            );
        }
        if self.recovering() {
            return self.recovery_note.clone();
        }
        if self.site_share && !self.site_connected() {
            return if self.service_down {
                "网络服务未启动，请到站点网络检查服务"
            } else {
                "请先连接站点网络"
            }
            .into();
        }
        if !self.share_ready() {
            return if self.sharing.is_some() {
                "正在检查桌面权限和监听地址"
            } else {
                "尚不可接入，开启共享后检测屏幕和键鼠权限"
            }
            .into();
        }
        let unattended = if self.site_share {
            self.unattended
        } else {
            self.device_snapshot.unattended()
        };
        let access = if self.sharing_state.capabilities & CAP_INPUT != 0 {
            "可申请键鼠控制"
        } else {
            "仅观看，键鼠权限不可用"
        };
        let approval = if unattended {
            "授权范围内可免确认"
        } else {
            "需要现场确认"
        };
        format!("{approval}  ·  {access}")
    }

    fn direct_policy(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let snapshot = &self.device_snapshot;
        let password = snapshot.password_caps.map_or_else(
            || "密码未启用".into(),
            |caps| format!("密码可用 · {}", devices::access_label(caps)),
        );
        let recovery = if snapshot.resume.is_empty() {
            "登录后需手动共享"
        } else if !self.login_startup {
            "启动项未就绪"
        } else if netgo_media::system_selects_display() {
            "登录后尝试恢复，可能需现场选屏"
        } else {
            "登录并解锁后恢复默认屏幕"
        };
        v_flex()
            .gap_2()
            .child(
                h_flex()
                    .gap_2()
                    .flex_wrap()
                    .child(div().flex_1().text_sm().child(format!(
                        "无人值守  ·  {} 台可信设备  ·  {password}",
                        snapshot.devices.len()
                    )))
                    .child(
                        Button::new("trusted-settings")
                            .label("管理授权与登录恢复")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.navigate(Page::Settings, window, cx)
                            })),
                    ),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(self.colors().4))
                    .child(format!("临时协助需现场批准  ·  {recovery}")),
            )
    }

    pub(super) fn sharing_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = self.colors().4;
        let active = self.sharing.is_some() || self.recovering();
        let portal = netgo_media::system_selects_display();
        v_flex().gap_4()
            .child(self.panel().gap_3()
                .child(h_flex().gap_3().flex_wrap()
                    .child(v_flex().flex_1().gap_1()
                        .child(div().text_lg().font_weight(FontWeight::SEMIBOLD).child(self.share_label()))
                        .child(div().text_sm().text_color(rgb(muted)).child(self.readiness())))
                    .child(
                        h_flex()
                            .gap_3()
                            .when(!active, |v| {
                                v.child(
                                    Button::new("start")
                                        .primary()
                                        .label("开启共享")
                                        .disabled(
                                            self.scanning
                                                || (self.site_share && !self.site_connected())
                                                || (self.share_settings.display != 0
                                                    && !self.displays.iter().any(|d| {
                                                        d.id == self.share_settings.display
                                                    })),
                                        )
                                        .on_click(
                                            cx.listener(|this, _, _, cx| this.start_sharing(cx)),
                                        ),
                                )
                            })
                            .when(self.can_copy_invitation(), |v| {
                                v.child(
                                    Button::new("copy-invitation")
                                        .primary()
                                        .label("复制邀请")
                                        .on_click(
                                            cx.listener(|this, _, _, cx| this.copy_invitation(cx)),
                                        ),
                                )
                            })
                            .when(self.recovering(), |v| v.child(Button::new("retry-resume").primary()
                                .label("立即重试").disabled(self.pending || self.device_pending)
                                .on_click(cx.listener(|this, _, _, cx| this.wake_recovery(cx)))))
                            .when(active, |v| {
                                v.child(Button::new("stop").danger().label(if self.recovering() { "停止本次恢复" } else { "停止共享" }).on_click(
                                    cx.listener(|this, _, _, cx| {
                                        this.stop_sharing(cx);
                                    }),
                                ))
                            }),
                    ),
                )
                .when(!self.recovering() && !self.recovery_note.is_empty(), |v|
                    v.child(div().text_sm().child(self.recovery_note.clone())))
                    .when(!self.runtime.remote_only() && !active, |v| {
                        v.child(h_flex().gap_2().children(
                            [(false, "直连邀请"), (true, "通过站点")].into_iter().map(
                                |(site, label)| {
                                    Button::new(label)
                                        .label(label)
                                        .when(self.site_share == site, |b| b.primary())
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.cancel_recovery();
                                            this.site_share = site;
                                            this.unattended = false;
                                            cx.notify();
                                        }))
                                },
                            ),
                        ))
                    })
                .when(!self.site_share, |v| v.child(self.direct_policy(cx)))
                .when(self.site_share && !active, |v| v.child(
                    Checkbox::new("auto").label("允许站点已授权的用户免确认连接")
                        .checked(self.unattended).on_click(cx.listener(|this, checked, _, cx| {
                            this.unattended = *checked;
                            cx.notify();
                        }))))
                .when(!active && portal, |v| v.child(div().text_sm()
                    .child("Wayland 通过系统选屏器决定共享范围。重新开启时可能需要在本机选择屏幕。")))
                .when(!active && !portal, |v| {
                    v.child(self.display_picker(cx)).child(
                        Checkbox::new("remote-display-switch")
                            .label("仅本次允许获得键鼠权限的连接方切换屏幕")
                            .checked(self.share_settings.allow_display_switch)
                            .on_click(cx.listener(|this, checked, _, cx| {
                                this.share_settings.allow_display_switch = *checked;
                                cx.notify();
                            })))
                })
                .when(self.site_share && self.site_connected(), |v|
                    v.child(div().text_sm().child(format!("当前站点  {}", self.selected))))
                .when(!self.site_share && self.share_ready(), |v| {
                    let local = self.shared_address.parse().map(|ip| std::net::SocketAddr::new(ip, 29991).to_string()).unwrap_or_default();
                    let remote = device::mapping_socket(&self.shared_mapping).map_or_else(|_| local.clone(), |a| a.to_string());
                    v.child(div().text_sm().text_color(rgb(muted)).child(format!("本机监听  {local}   ·   对方连接  {remote}")))
                }))
            .when(self.site_share, |page| page.child(self.site_recovery_panel(cx)))
            .when(!self.site_share && !active, |page| {
                let summary = if self.mapping.read(cx).value().trim().is_empty() {
                    if self.bind.read(cx).value().trim().is_empty() { "自动选择本机地址" } else { "使用固定地址" }
                } else { "使用已有端口映射" };
                page.child(self.panel().gap_2()
                    .child(h_flex().gap_3()
                        .child(Button::new("advanced-network").ghost()
                            .label(if self.advanced_network { "收起高级网络设置" } else { "高级网络设置" })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.advanced_network = !this.advanced_network;
                                cx.notify();
                            })))
                        .child(div().text_sm().text_color(rgb(muted)).child(summary)))
                    .when(self.advanced_network, |v| {
                        v.child(Input::new(&self.bind))
                            .child(div().text_sm().child("对方连接地址（可选）"))
                            .child(Input::new(&self.mapping))
                            .child(div().text_sm().text_color(rgb(muted)).child(
                                "只修改邀请内容，不会创建端口转发。使用已有映射时请固定本机 IP。"))
                    }))
            })
    }

    pub(super) fn site_recovery_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let saved = self.site_resume.as_ref();
        let can_enable = self.site_share
            && self.share_ready()
            && self.site_connected()
            && !self.site_status.host_binding.is_empty()
            && self.share_settings.display == 0
            && self.device_snapshot.resume.is_empty();
        let hint = if let Some(choice) = saved {
            let mode = if choice.unattended {
                "按站点授权免确认"
            } else {
                "每次确认"
            };
            format!(
                "站点 {} · {mode} · 仅系统默认屏幕。停止本次共享不影响下次登录。",
                choice.site
            )
        } else if !self.device_snapshot.resume.is_empty() {
            "如要改为站点恢复，请先关闭直连登录恢复。".into()
        } else if !can_enable {
            "连接站点时选择“记住登录”，再使用默认屏幕开启站点共享。".into()
        } else if self.unattended {
            "恢复时沿用本次免确认选择，仍须通过站点授权。只共享默认屏幕，不保留切屏许可。".into()
        } else {
            "恢复后每次连接仍需确认。只共享默认屏幕，不保留切屏许可。".into()
        };
        self.panel()
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("通过站点恢复共享"),
            )
            .child(
                Checkbox::new("site-resume")
                    .label("登录系统后连接此站点并恢复共享")
                    .checked(saved.is_some())
                    .disabled(self.device_pending || (saved.is_none() && !can_enable))
                    .on_click(cx.listener(|this, enabled, _, cx| {
                        if !*enabled {
                            this.set_site_resume(None, cx);
                        } else if this.site_share
                            && this.share_ready()
                            && this.site_connected()
                            && this.share_settings.display == 0
                        {
                            match SiteResume::new(&this.site_status, this.unattended) {
                                Ok(choice) => this.set_site_resume(Some(choice), cx),
                                Err(error) => {
                                    this.message = human(&error.to_string());
                                    cx.notify();
                                }
                            }
                        }
                    })),
            )
            .child(div().text_sm().text_color(rgb(self.colors().4)).child(hint))
    }
}
