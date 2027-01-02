//! Presentation for the site workspace. IPC and selection changes stay in site.rs.
use super::*;

impl Workspace {
    pub(in crate::ui) fn site(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let running = self.site_running();
        let status = &self.site_status;
        v_flex()
            .gap_4()
            .child(self.site_actions(running, cx))
            .when(self.runtime.managed_network(), |v| {
                v.child(div().text_sm().child(if self.service_down {
                    "系统网络服务暂不可用，请检查服务状态和安装账号。"
                } else {
                    "系统网络服务已就绪 · 站点登录和桌面共享分别授权"
                }))
            })
            .when(!self.site_error.is_empty() || self.service_down, |v| {
                let message = if self.site_error.is_empty() {
                    human("network_service_unavailable")
                } else {
                    self.site_error.clone()
                };
                v.child(div().text_sm().child(message))
            })
            .when(self.show_import && !running, |v| {
                v.child(
                    h_flex()
                        .gap_2()
                        .child(Input::new(&self.site_json).flex_1())
                        .child(
                            Button::new("preview")
                                .label("检查配置")
                                .disabled(self.pending)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.review_profile(
                                        this.value(&this.site_json, cx).as_bytes(),
                                        cx,
                                    );
                                })),
                        ),
                )
            })
            .when_some(self.review.as_ref().filter(|_| !running), |v, profile| {
                v.child(self.profile_review(profile, cx))
            })
            .when(self.selected.is_empty() && !self.service_down, |v| {
                v.child(
                    self.panel()
                        .child("导入管理员提供的站点配置，即可登录并查看授权设备。"),
                )
            })
            .when(!self.selected.is_empty(), |v| {
                v.child(self.site_picker(running, cx))
                    .child(self.connection_panel(running, cx))
                    .when(status.remote_active, |v| v.child(self.peer_panel()))
                    .when_some(
                        status.lease.as_ref().filter(|_| self.site_connected()),
                        |v, lease| {
                            let (_, _, _, _, muted) = self.colors();
                            v.child(
                                self.panel()
                                    .child(div().font_weight(FontWeight::SEMIBOLD).child(format!(
                                        "已授权网络资源  {}",
                                        lease.resources.len()
                                    )))
                                    .children(lease.resources.iter().map(|resource| {
                                        let target = if resource.protocol == "internet" {
                                            if status.internet {
                                                "互联网出口 · 已启用".into()
                                            } else {
                                                "互联网出口 · 未启用".into()
                                            }
                                        } else {
                                            let ports = resource
                                                .ports
                                                .iter()
                                                .map(u16::to_string)
                                                .collect::<Vec<_>>()
                                                .join(", ");
                                            format!(
                                                "{}  ·  {}  {ports}",
                                                resource.cidr,
                                                resource.protocol.to_uppercase()
                                            )
                                        };
                                        h_flex()
                                            .gap_3()
                                            .flex_wrap()
                                            .child(resource.name.clone())
                                            .child(
                                                div()
                                                    .text_sm()
                                                    .text_color(rgb(muted))
                                                    .child(target),
                                            )
                                    })),
                            )
                        },
                    )
            })
    }

    fn site_actions(&self, running: bool, cx: &mut Context<Self>) -> Div {
        let disabled = self.pending || running;
        h_flex()
            .gap_2()
            .flex_wrap()
            .when(self.service_down, |v| {
                v.child(
                    Button::new("start-service")
                        .label("启动网络服务")
                        .disabled(self.pending)
                        .on_click(cx.listener(|this, _, _, cx| this.start_service(cx))),
                )
            })
            .child(
                Button::new("refresh")
                    .label("刷新")
                    .disabled(self.pending)
                    .on_click(cx.listener(|this, _, _, cx| this.load_profiles(cx))),
            )
            .child(div().flex_1())
            .child(
                Button::new("import-file")
                    .label("从文件导入")
                    .disabled(disabled)
                    .on_click(cx.listener(|this, _, _, cx| this.import_file(cx))),
            )
            .child(
                Button::new("paste-site")
                    .label("粘贴配置")
                    .disabled(disabled)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.show_import = !this.show_import;
                        cx.notify();
                    })),
            )
    }

    fn profile_review(&self, profile: &Profile, cx: &mut Context<Self>) -> Div {
        let digest = netgo_domain::crypto::hash(profile.ca.as_bytes());
        let previous = self.profiles.iter().find(|p| p.id == profile.id);
        let changed = previous.is_some_and(|p| {
            p.requires_import || p.ca_digest != digest || p.origin != profile.origin
        });
        self.panel()
            .child(if previous.is_some_and(|p| p.requires_import) {
                "原配置不可用，请核对站点和证书后导入更高修订号的配置"
            } else if changed {
                "站点地址或证书已变化，请先向管理员核对"
            } else {
                "确认站点来源"
            })
            .child(format!("{}   {}", profile.name, profile.origin))
            .child(div().text_sm().child(format!("证书摘要  {digest}")))
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new("accept")
                            .label("信任并保存")
                            .disabled(self.pending || self.service_down)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.save_profile(changed, window, cx);
                            })),
                    )
                    .child(
                        Button::new("cancel")
                            .label("取消")
                            .disabled(self.pending)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.review = None;
                                cx.notify();
                            })),
                    ),
            )
    }

    fn site_picker(&self, running: bool, cx: &mut Context<Self>) -> Div {
        h_flex()
            .gap_3()
            .flex_wrap()
            .children(self.profiles.iter().map(|profile| {
                let id = profile.id.clone();
                let selected = id == self.selected;
                Button::new(id.clone())
                    .disabled(self.pending || running)
                    .label(profile.name.clone())
                    .when(selected, |button| button.primary())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.cancel_site_recovery();
                        this.reset_credentials(window, cx);
                        this.select_site(id.clone(), cx);
                        cx.notify();
                    }))
            }))
    }

    fn connection_panel(&self, running: bool, cx: &mut Context<Self>) -> Div {
        let (_, _, _, _, muted) = self.colors();
        let profile = self.profiles.iter().find(|p| p.id == self.selected);
        let usable = profile.is_some_and(|p| !p.requires_import);
        let status = &self.site_status;
        let data = &status.data;
        let label = if status.site_id == self.selected {
            format!("{}  {}", human(&status.state), human(&status.error))
        } else {
            "未连接".into()
        };
        self.panel()
            .child(
                h_flex()
                    .justify_between()
                    .child(
                        div()
                            .text_lg()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("站点连接"),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(rgb(if self.site_connected() {
                                self.accent()
                            } else {
                                muted
                            }))
                            .child(label),
                    ),
            )
            .when_some(profile, |row, profile| {
                row.child(div().text_sm().text_color(rgb(muted)).child(
                    if profile.requires_import {
                        human("invalid_profile")
                    } else {
                        profile.origin.clone()
                    },
                ))
            })
            .when(!running && usable, |v| v.child(self.login_fields(cx)))
            .child(self.connection_actions(running, usable, cx))
            .when(self.site_connected(), |v| {
                v.child(
                    h_flex()
                        .gap_4()
                        .flex_wrap()
                        .child(format!("{}  ·  {}", status.user_name, data.ip))
                        .child(
                            div()
                                .text_color(rgb(self.accent()))
                                .child(connection::path_label(&status.path)),
                        )
                        .child(if status.internet {
                            "使用互联网出口"
                        } else {
                            "仅站点资源"
                        }),
                )
                .child(div().text_sm().text_color(rgb(muted)).child(format!(
                    "接收 {:.2} MiB   ·   发送 {:.2} MiB   ·   入口 {}",
                    data.total_rx as f64 / 1048576.,
                    data.total_tx as f64 / 1048576.,
                    status.control_candidate
                )))
                .child(
                    Button::new("site-devices")
                        .primary()
                        .label("查看站点设备")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.navigate(Page::Devices, window, cx)
                        })),
                )
            })
    }

    fn login_fields(&self, cx: &mut Context<Self>) -> Div {
        let status = &self.site_status;
        let conflict = status.error == "session_conflict" && status.site_id == self.selected;
        v_flex()
            .gap_3()
            .child(Input::new(&self.alias))
            .child(Input::new(&self.password))
            .child(
                h_flex()
                    .gap_5()
                    .flex_wrap()
                    .child(
                        Checkbox::new("internet")
                            .label("使用互联网出口")
                            .checked(self.internet)
                            .on_click(cx.listener(|this, checked, _, cx| {
                                this.internet = *checked;
                                cx.notify();
                            })),
                    )
                    .child(
                        Checkbox::new("remember")
                            .label("记住登录")
                            .checked(self.remember)
                            .on_click(cx.listener(|this, checked, _, cx| {
                                this.remember = *checked;
                                cx.notify();
                            })),
                    ),
            )
            .when(conflict, |v| {
                v.child(
                    Checkbox::new("replace")
                        .label("断开此账号的其他连接并重试")
                        .checked(self.replace_session)
                        .on_click(cx.listener(|this, checked, _, cx| {
                            this.replace_session = *checked;
                            cx.notify();
                        })),
                )
            })
    }

    fn connection_actions(&self, running: bool, usable: bool, cx: &mut Context<Self>) -> Div {
        let disabled = self.pending || self.service_down;
        let cleanup_pending = self.site_status.error == "engine_cleanup_failed";
        h_flex()
            .gap_2()
            .flex_wrap()
            .when(!running && !cleanup_pending, |v| {
                v.child(
                    Button::new("login")
                        .primary()
                        .label("连接")
                        .disabled(disabled || !usable)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.connect_site(cx);
                            this.password
                                .update(cx, |field, cx| field.set_value("", window, cx));
                        })),
                )
                .child(
                    Button::new("restore")
                        .label("恢复登录")
                        .disabled(disabled || !usable)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.request(
                                ClientRequest::Restore {
                                    site: this.selected.clone(),
                                },
                                cx,
                                Self::set_status,
                            );
                        })),
                )
                .child(
                    Button::new("forget")
                        .ghost()
                        .label("忘记登录")
                        .disabled(disabled)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.request(
                                ClientRequest::Forget {
                                    site: this.selected.clone(),
                                },
                                cx,
                                |this, _, cx| {
                                    this.remember = false;
                                    if this
                                        .site_resume
                                        .as_ref()
                                        .is_some_and(|s| s.site == this.selected)
                                    {
                                        this.set_site_resume(None, cx);
                                    }
                                    this.message = "已清除该站点的登录记录".into();
                                },
                            );
                        })),
                )
            })
            .when(running || cleanup_pending, |v| {
                v.child(
                    Button::new("disconnect")
                        .label(if cleanup_pending {
                            "重试清理"
                        } else {
                            "断开"
                        })
                        .disabled(disabled || self.site_status.state == "disconnecting")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.request(ClientRequest::Disconnect, cx, Self::set_status);
                        })),
                )
            })
            .child(
                Button::new("admin")
                    .ghost()
                    .label("打开管理台")
                    .disabled(!usable)
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(profile) = this
                            .profiles
                            .iter()
                            .find(|p| p.id == this.selected && !p.requires_import)
                        {
                            cx.open_url(&profile.origin);
                        }
                    })),
            )
    }
}
