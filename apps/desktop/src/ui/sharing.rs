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
        if self.recovery_task.is_some() {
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
        let choice = |label: &'static str, allowed, days| {
            Button::new(label)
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
                    .child(choice("拒绝", 0, 0))
                    .child(choice("仅允许观看", CAP_VIEW, 0))
                    .when(caps != CAP_VIEW, |v| {
                        v.child(choice("本次允许全部", caps, 0))
                    }),
            )
            .when(direct, |v| {
                v.child(div().text_sm().child(
                    "无人值守 · 核对设备码后，可在下列期限内允许该设备按上述权限免确认连接。",
                ))
                .child(
                    h_flex()
                        .gap_2()
                        .flex_wrap()
                        .child(choice("信任 1 天", caps, 1))
                        .child(choice("信任 7 天", caps, 7))
                        .child(choice("信任 30 天", caps, 30)),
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

    pub(super) fn sharing_page(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let (_, _, _, _, muted) = self.colors();
        let active = self.sharing.is_some() || self.recovery_task.is_some();
        v_flex()
            .gap_5()
            .child(
                self.panel()
                    .child(
                        div()
                            .text_lg()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(if active {
                                self.share_label()
                            } else {
                                "选择共享方式"
                            }),
                    )
                    .when(!self.recovery_note.is_empty(), |v| v.child(div().text_sm().child(self.recovery_note.clone())))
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
                    .when(!active, |v| {
                        v.child(self.display_picker(cx)).child(
                            Checkbox::new("remote-display-switch")
                                .label("允许获得键鼠权限的连接方切换到其他屏幕")
                                .checked(self.share_settings.allow_display_switch)
                                .on_click(cx.listener(|this, checked, _, cx| {
                                    this.share_settings.allow_display_switch = *checked;
                                    cx.notify();
                                })),
                        )
                    })
                    .when(!self.site_share && !active, |v| {
                        v.child(Input::new(&self.bind))
                            .child(div().text_sm().child("对方连接地址（可选）"))
                            .child(Input::new(&self.mapping))
                            .child(div().text_sm().text_color(rgb(muted)).child(
                                "只修改邀请内容，不会创建端口转发。使用已有映射时请固定本机 IP。"))
                    })
                    .when(self.site_share && !active, |v| {
                        v.child(
                            Checkbox::new("auto")
                                .label("允许站点已授权的用户免确认连接")
                                .checked(self.unattended)
                                .on_click(cx.listener(|this, checked, _, cx| {
                                    this.unattended = *checked;
                                    cx.notify();
                                })),
                        )
                    })
                    .child(
                        div()
                            .text_sm()
                            .text_color(rgb(muted))
                            .child(if self.recovery_task.is_some() {
                                "停止本次恢复不会修改下次登录设置。".into()
                            } else if self.site_share {
                                if self.site_connected() {
                                    format!("当前站点  {}", self.selected)
                                } else {
                                    "请先连接站点网络。".into()
                                }
                            } else if active {
                                let local = self.shared_address.parse().map(|ip| std::net::SocketAddr::new(ip, 29991).to_string()).unwrap_or_default();
                                let remote = device::mapping_socket(&self.shared_mapping).map_or_else(|_| local.clone(), |a| a.to_string());
                                format!("本机监听  {local}   ·   对方连接  {remote}")
                            } else {
                                "开启后可复制邀请。请仅发送给认识的人。".into()
                            }),
                    )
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
                            .when(active, |v| {
                                v.child(Button::new("stop").danger().label(if self.recovery_task.is_some() { "停止本次恢复" } else { "停止共享" }).on_click(
                                    cx.listener(|this, _, _, cx| {
                                        this.stop_sharing(cx);
                                    }),
                                ))
                            }),
                    ),
            )
            .when(self.site_share, |page| page.child(self.site_recovery_panel(cx)))
            .when(!self.site_share, |page| {
                let count = self.device_snapshot.devices.len();
                page.child(self.panel()
                    .child(h_flex().gap_3()
                        .child(div().flex_1().font_weight(FontWeight::SEMIBOLD).child(format!("无人值守 · {count} 台可信设备")))
                        .child(Button::new("trusted-settings").label("管理授权与登录恢复").on_click(
                            cx.listener(|this, _, window, cx| this.navigate(Page::Settings, window, cx)))))
                    .child(div().text_sm().text_color(rgb(muted)).child(if count == 0 {
                        "首次连接时选择信任期限。共享开启期间，该设备可在已授权范围内免确认连接。"
                    } else if self.device_snapshot.resume.is_empty() {
                        "仅在共享开启时接受连接。重启登录后需手动开启共享。"
                    } else {
                        "已开启登录恢复。停止共享会立即断开连接，下次登录仍会恢复。"
                    })))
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
