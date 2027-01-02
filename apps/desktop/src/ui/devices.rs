use super::inventory::{Group, available};
use super::*;
use gpui_kit::assets::IconName as Symbol;

type InvitationTarget = netgo_domain::Result<(std::net::SocketAddr, [u8; 32])>;

pub(super) fn access_label(caps: u32) -> String {
    let mut labels = vec!["观看"];
    for (bit, label) in EXTRA {
        if caps & bit != 0 {
            labels.push(label);
        }
    }
    labels.join(" · ")
}
pub(super) const EXTRA: [(u32, &str); 5] = [
    (CAP_INPUT, "键鼠"),
    (CAP_AUDIO, "声音"),
    (CAP_CLIPBOARD, "剪贴板"),
    (CAP_UPLOAD, "上传"),
    (CAP_DOWNLOAD, "下载"),
];

impl Workspace {
    pub(super) fn select_direct_permissions(&mut self, invitation: &str) {
        // A recent device can be selected without a keyboard change event.
        self.direct_secret = None;
        self.requested = self
            .recent
            .iter()
            .find(|entry| entry.invitation == invitation)
            .map_or(DEFAULT_REMOTE_CAPS, |entry| entry.permissions);
    }

    fn permissions(&self, host: Option<u32>, cx: &mut Context<Self>) -> impl IntoElement {
        let requested = if host.is_some() {
            self.inventory.extras
        } else {
            self.requested
        };
        h_flex().gap_4().flex_wrap().children(
            EXTRA
                .into_iter()
                .filter(move |(bit, _)| host.is_none_or(|caps| caps & bit != 0))
                .map(|(bit, label)| {
                    Checkbox::new(if host.is_some() {
                        format!("site-{bit}")
                    } else {
                        format!("direct-{bit}")
                    })
                    .label(label)
                    .checked(requested & bit != 0)
                    .on_click(cx.listener(move |this, checked, _, cx| {
                        let target = if host.is_some() {
                            &mut this.inventory.extras
                        } else {
                            &mut this.requested
                        };
                        if *checked {
                            *target |= bit;
                        } else {
                            *target &= !bit;
                        }
                        cx.notify();
                    }))
                }),
        )
    }
    pub(super) fn invitation_target(&self, cx: &Context<Self>) -> Option<InvitationTarget> {
        let value = self.invitation.read(cx).value();
        let value = value.trim();
        (!value.is_empty()).then(|| self.runtime.device.identity.destination(value))
    }

    fn bind_direct_secret(&mut self, field: Entity<InputState>, cx: &mut Context<Self>) {
        cx.subscribe(&field, |this, input, event: &InputEvent, cx| {
            if matches!(event, InputEvent::PressEnter { .. })
                && this.direct_secret.as_ref() == Some(&input)
                && this.viewer.is_none()
                && this.page == Page::Devices
            {
                this.start_view(None, cx);
            }
        })
        .detach();
        self.direct_secret = Some(field);
    }
    fn password_field(window: &mut Window, cx: &mut App) -> Entity<InputState> {
        input_state(window, cx, "访问密码（可选，仅本次连接）", true)
    }
    pub(super) fn retry_with_password(
        &mut self,
        invitation: String,
        caps: u32,
        cx: &mut Context<Self>,
    ) {
        self.set_page(Page::Devices);
        self.direct_secret = None;
        let input = self.invitation.clone();
        // Programmatic set_value emits no Change event. Restore this target's
        // narrowed permissions explicitly, and never reuse another draft.
        let field = self.main_window.update(cx, |_, window, cx| {
            input.update(cx, |state, cx| state.set_value(invitation, window, cx));
            let field = Self::password_field(window, cx);
            field.update(cx, |state, cx| state.focus(window, cx));
            field
        });
        if let Ok(field) = field {
            self.requested = caps;
            self.bind_direct_secret(field, cx);
            self.message = "请核对设备码并重新输入本次访问密码。".into();
        } else {
            self.message = "未能恢复连接目标，请重新粘贴邀请。".into();
        }
        self.show_main(cx);
        cx.notify();
    }

    fn invitation_panel(
        &mut self,
        compact: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let muted = self.colors().4;
        let target = self.invitation_target(cx);
        let can_connect = self.viewer.is_none() && target.as_ref().is_some_and(Result::is_ok);
        if !can_connect {
            self.direct_secret = None;
        } else if self.direct_secret.is_none() {
            self.bind_direct_secret(Self::password_field(window, cx), cx);
        }
        let hint = match target {
            Some(Ok((address, key))) => {
                let id = netgo_domain::crypto::encode(&key);
                format!(
                    "连接目标  {address}  ·  设备码 {}…",
                    id.chars().take(12).collect::<String>()
                )
            }
            Some(Err(error)) => human(&error.to_string()),
            None => "请对方在「共享本机」中开启共享并复制邀请。".into(),
        };
        self.panel()
            .when(!compact, |v| v.flex_1())
            .min_w_0()
            .gap_3()
            .child(
                h_flex()
                    .gap_2()
                    .child(Icon::new(Symbol::Link).text_color(rgb(self.accent())))
                    .child(
                        div()
                            .text_lg()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("连接远程电脑"),
                    ),
            )
            .child(div().text_sm().text_color(rgb(muted)).child(hint))
            .child(
                h_flex()
                    .gap_3()
                    .child(Input::new(&self.invitation).large().flex_1())
                    .child(
                        Button::new("connect")
                            .large()
                            .primary()
                            .label("连接")
                            .disabled(!can_connect)
                            .icon(Symbol::ArrowRight)
                            .on_click(cx.listener(|this, _, _, cx| this.start_view(None, cx))),
                    ),
            )
            .when_some(self.direct_secret.as_ref(), |panel, input| {
                panel.child(Input::new(input)).child(
                    div()
                        .text_xs()
                        .text_color(rgb(muted))
                        .child("请先核对设备码。留空时使用已有信任或请求现场确认。"),
                )
            })
            .child(
                h_flex()
                    .gap_2()
                    .child(div().text_sm().text_color(rgb(muted)).flex_1().child(
                        if self.requested == CAP_VIEW {
                            "仅观看画面，不控制对方设备".into()
                        } else {
                            access_label(self.requested)
                        },
                    ))
                    .child(
                        Button::new("extras")
                            .ghost()
                            .label(if self.expanded {
                                "收起权限"
                            } else {
                                "调整权限"
                            })
                            .icon(if self.expanded {
                                Symbol::ChevronUp
                            } else {
                                Symbol::ChevronDown
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.expanded = !this.expanded;
                                cx.notify();
                            })),
                    ),
            )
            .when(self.expanded, |v| v.child(self.permissions(None, cx)))
    }

    fn local_device(&self, compact: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let sharing = self.sharing.is_some() || self.recovering();
        let detail = if self.recovering() {
            self.recovery_note.as_str()
        } else if self.sharing_state.capturing {
            "对方正在接收画面，可随时停止共享。"
        } else if self.sharing_state.consent.is_some() {
            "请先核对连接方和请求权限。"
        } else if self.can_copy_invitation() {
            "请只把邀请发送给信任的人。"
        } else if sharing {
            if self.site_share {
                "通过站点共享，按站点授权连接。"
            } else {
                "共享就绪后可复制邀请。"
            }
        } else {
            "选择要共享的屏幕，让对方连接这台电脑。"
        };
        self.panel()
            .when(!compact, |v| v.w(px(256.)).flex_shrink_0())
            .gap_3()
            .child(
                h_flex()
                    .gap_2()
                    .child(Icon::new(Symbol::MonitorUp).text_color(rgb(self.accent())))
                    .child(
                        div()
                            .text_lg()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("这台电脑"),
                    ),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(rgb(self.colors().4))
                    .flex_1()
                    .child(detail.to_owned()),
            )
            .child(
                h_flex()
                    .gap_2()
                    .flex_wrap()
                    .when(self.can_copy_invitation(), |v| {
                        v.child(
                            Button::new("quick-copy")
                                .label("复制邀请")
                                .on_click(cx.listener(|this, _, _, cx| this.copy_invitation(cx))),
                        )
                    })
                    .child(
                        Button::new("go-share")
                            .flex_1()
                            .label(if sharing {
                                "管理共享"
                            } else {
                                "共享本机"
                            })
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.navigate(Page::Sharing, window, cx)
                            })),
                    ),
            )
    }

    pub(super) fn devices(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let compact = window.viewport_size().width < px(944.);
        let muted = self.colors().4;
        v_flex()
            .gap_4()
            .child(
                h_flex()
                    .items_stretch()
                    .gap_4()
                    .when(compact, |v| v.flex_col())
                    .child(self.invitation_panel(compact, window, cx))
                    .child(self.local_device(compact, cx)),
            )
            .when(self.site_connected() && !self.runtime.remote_only(), |v| {
                v.child(self.inventory(compact, cx))
            })
            .when(!self.recent.is_empty(), |v| {
                v.child(
                    self.panel()
                        .gap_2()
                        .child(
                            h_flex()
                                .justify_between()
                                .child(
                                    div()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child("最近直连 · 仅本次运行"),
                                )
                                .child(Button::new("clear").ghost().label("清空").on_click(
                                    cx.listener(|this, _, _, cx| {
                                        this.recent.clear();
                                        cx.notify();
                                    }),
                                )),
                        )
                        .children(self.recent.iter().enumerate().map(|(index, entry)| {
                            let invitation = &entry.invitation;
                            let address = self
                                .runtime
                                .device
                                .identity
                                .destination(invitation)
                                .map(|(address, _)| address.to_string())
                                .unwrap_or_default();
                            let invitation = invitation.clone();
                            h_flex()
                                .gap_3()
                                .child(Icon::new(Symbol::Monitor))
                                .child(div().flex_1().min_w_0().truncate().child(address))
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(rgb(muted))
                                        .child(access_label(entry.permissions)),
                                )
                                .child(Button::new(("recent", index)).label("填入邀请").on_click(
                                    cx.listener(move |this, _, window, cx| {
                                        this.select_direct_permissions(&invitation);
                                        this.invitation.update(cx, |input, cx| {
                                            input.set_value(invitation.clone(), window, cx)
                                        });
                                    }),
                                ))
                        })),
                )
            })
            .when(!self.runtime.remote_only() && !self.site_connected(), |v| {
                v.child(
                    self.panel().child(
                        h_flex()
                            .gap_3()
                            .child(Icon::new(Symbol::Network))
                            .child(div().flex_1().text_color(rgb(muted)).child(
                                if self.site_status.remote_active {
                                    "站点网络恢复中，已有会话正在重连。"
                                } else {
                                    "连接站点后，可以查找已授权的电脑。"
                                },
                            ))
                            .child(
                                Button::new("go-site")
                                    .label("前往站点")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.navigate(Page::Site, window, cx)
                                    })),
                            ),
                    ),
                )
            })
    }

    fn inventory(&self, compact: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let (_, _, _, _, muted) = self.colors();
        let list = &self.inventory;
        let selected = list.selected_row();
        let count = list.rows.len();
        v_flex()
            .gap_3()
            .child(
                div()
                    .text_lg()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("我的设备"),
            )
            .child(
                h_flex()
                    .gap_3()
                    .child(Input::new(&self.host_filter).cleanable(true).flex_1())
                    .child(
                        Checkbox::new("ready-only")
                            .label("只看可连接")
                            .checked(list.ready_only)
                            .on_click(cx.listener(|this, value, _, cx| {
                                this.inventory.ready_only = *value;
                                this.update_rows();
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("refresh")
                            .ghost()
                            .icon(Symbol::RefreshCw)
                            .label(if list.loading() {
                                "查询中"
                            } else {
                                "刷新"
                            })
                            .disabled(list.loading())
                            .on_click(cx.listener(|this, _, _, cx| this.load_hosts(false, cx))),
                    ),
            )
            .child(
                h_flex()
                    .gap_2()
                    .flex_wrap()
                    .children(
                        [
                            (Group::All, "全部设备"),
                            (Group::Favorites, "我的收藏"),
                            (Group::Recent, "最近连接"),
                        ]
                        .map(|(group, label)| {
                            Button::new(label)
                                .label(label)
                                .when(list.group == group, |b| b.primary())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.inventory.group = group;
                                    this.update_rows();
                                    cx.notify();
                                }))
                        }),
                    )
                    .child(div().text_sm().text_color(rgb(muted)).child(format!(
                        "已加载 {} 台 · {} 台可连接",
                        list.hosts.len(),
                        list.ready_count
                    ))),
            )
            .when(!list.error.is_empty(), |v| v.child(list.error.clone()))
            .when(count == 0 && list.error.is_empty(), |v| {
                v.child(
                    self.panel()
                        .text_color(rgb(muted))
                        .child(if list.loading() {
                            "正在查询站点设备…"
                        } else if !list.query.is_empty() {
                            "没有匹配的设备，请调整搜索词或筛选条件。"
                        } else if !list.hosts.is_empty() {
                            "已加载设备中没有匹配项，请调整分组或筛选条件。"
                        } else {
                            "暂无已授权设备，请联系站点管理员。"
                        }),
                )
            })
            .when_some(selected, |v, host| {
                let saved = self.bookmarks.favorite(&self.bookmark_account(), &host.id);
                v.child(
                    h_flex()
                        .gap_3()
                        .when(compact, |v| v.flex_col().items_stretch())
                        .when(!compact, |v| v.items_start())
                        .child(self.host_list(count, compact, cx))
                        .child(self.host_details(host, saved, compact, cx)),
                )
            })
            .when(!list.after.is_empty(), |v| {
                v.child(
                    Button::new("more-hosts")
                        .label("加载更多设备")
                        .disabled(list.loading())
                        .on_click(cx.listener(|this, _, _, cx| this.load_hosts(true, cx))),
                )
            })
    }

    fn host_list(&self, count: usize, compact: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let render = cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
            let account = this.bookmark_account();
            range
                .filter_map(|row| {
                    this.inventory
                        .rows
                        .get(row)
                        .map(|&idx| this.host_row(row, &this.inventory.hosts[idx], &account, cx))
                })
                .collect::<Vec<_>>()
        });
        div()
            .id("host-list")
            .min_w_0()
            .when(!compact, |v| v.flex_1())
            .track_focus(&self.list_focus)
            .tab_index(0)
            .rounded_lg()
            .border_1()
            .border_color(rgb(self.colors().2))
            .focus_visible(|style| style.border_color(rgb(self.accent())))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                match event.keystroke.key.as_str() {
                    "up" | "down" => this.inventory.move_selection(event.keystroke.key == "down"),
                    "home" => this.inventory.select(0),
                    "end" => this
                        .inventory
                        .select(this.inventory.rows.len().saturating_sub(1)),
                    "enter" => {
                        if let Some(host) = this.inventory.selected_row().filter(|h| available(h))
                            && this.site_connected()
                            && this.viewer.is_none()
                        {
                            let caps = (CAP_VIEW | this.inventory.extras) & host.capabilities;
                            this.start_view(Some((host.id.clone(), caps)), cx);
                        }
                    }
                    _ => return,
                }
                cx.stop_propagation();
                cx.notify();
            }))
            .child(
                uniform_list("hosts", count, render)
                    .track_scroll(&self.inventory.scroll)
                    .h(px(count.min(if compact { 3 } else { 6 }) as f32 * 68.))
                    .w_full(),
            )
    }

    fn host_row(
        &self,
        row: usize,
        host: &HostSummary,
        account: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (bg, surface, border, _, muted) = self.colors();
        let id = host.id.clone();
        let active = id == self.inventory.selected;
        let color = if available(host) {
            self.accent()
        } else {
            muted
        };
        let saved = self.bookmarks.favorite(account, &id);
        div()
            .h(px(68.))
            .pb_1()
            .child(
                h_flex()
                    .id(id.clone())
                    .gap_3()
                    .px_3()
                    .h_full()
                    .rounded_lg()
                    .cursor_pointer()
                    .border_1()
                    .border_color(rgb(if active { self.accent() } else { border }))
                    .bg(rgb(if active { surface } else { bg }))
                    .hover(|s| s.bg(rgb(surface)))
                    .child(Icon::new(Symbol::Monitor).text_color(rgb(color)))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_1()
                            .child(div().truncate().child(host.name.clone()))
                            .child(div().truncate().text_sm().text_color(rgb(muted)).child(
                                format!(
                                    "{} · {}{}",
                                    host.platform,
                                    host_state(host.status),
                                    if saved { " · 已收藏" } else { "" }
                                ),
                            )),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.inventory.select(row);
                        window.focus(&this.list_focus, cx);
                        cx.notify();
                    })),
            )
            .into_any_element()
    }
    fn host_details(
        &self,
        host: &HostSummary,
        saved: bool,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let (_, _, _, _, muted) = self.colors();
        let id = host.id.clone();
        let bookmark = id.clone();
        let copy_id = id.clone();
        let caps = (CAP_VIEW | self.inventory.extras) & host.capabilities;
        let connectable = available(host) && self.site_connected() && self.viewer.is_none();
        let expiry = match host.expires_at {
            Some(at) if netgo_domain::never(at) => "长期有效".to_owned(),
            Some(at) => format!(
                "{} 到期",
                at.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M")
            ),
            None => "有效期未知".to_owned(),
        };
        let reason = host
            .connect_error
            .as_deref()
            .filter(|code| !code.is_empty());
        let guidance = reason.map(human).unwrap_or_else(|| {
            match host.status {
                HostStatus::Ready if host.capabilities & CAP_VIEW == 0 => {
                    "尚未获得观看权限，请联系管理员授权。"
                }
                HostStatus::Ready if self.viewer.is_some() => "已有观看会话，可直接返回继续操作。",
                HostStatus::Ready if host.require_consent => "设备已就绪，连接后等待对方确认。",
                HostStatus::Ready => "设备已就绪，可使用现有授权连接。",
                HostStatus::Busy => "设备正在使用，请稍后刷新重试。",
                HostStatus::Offline => "主机已失联，请确认对方客户端仍在运行。",
                HostStatus::Disabled => "对方已关闭共享，请先在远程电脑开启共享。",
                HostStatus::VpnDisconnected => "远程设备的站点网络未连接。",
            }
            .into()
        });
        self.panel()
            .when(!compact, |v| v.flex_1())
            .min_w_0()
            .gap_3()
            .child(
                h_flex()
                    .gap_3()
                    .child(
                        Icon::new(Symbol::Monitor)
                            .size_6()
                            .text_color(rgb(self.accent())),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_1()
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .truncate()
                                    .child(host.name.clone()),
                            )
                            .child(div().text_sm().text_color(rgb(muted)).child(format!(
                                "{} · {}",
                                host.platform,
                                host_state(host.status)
                            ))),
                    ),
            )
            .child(div().text_sm().child(guidance))
            .child(
                h_flex()
                    .gap_2()
                    .flex_wrap()
                    .child(
                        Button::new("connect-host")
                            .large()
                            .primary()
                            .label(if self.viewer.is_some() {
                                "返回当前会话"
                            } else {
                                "连接远程桌面"
                            })
                            .disabled(!connectable && self.viewer.is_none())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if this.viewer.is_some() {
                                    this.raise_view(cx);
                                } else {
                                    this.start_view(Some((id.clone(), caps)), cx);
                                }
                            })),
                    )
                    .child(
                        Button::new("favorite")
                            .label(if saved { "取消收藏" } else { "收藏" })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.toggle_favorite(&bookmark, cx)
                            })),
                    ),
            )
            .child(
                h_flex()
                    .gap_2()
                    .flex_wrap()
                    .child(
                        div()
                            .flex_1()
                            .text_sm()
                            .child(format!("本次请求    {}", access_label(caps))),
                    )
                    .when(host.capabilities & !CAP_VIEW != 0, |row| {
                        row.child(
                            Button::new("host-permissions")
                                .ghost()
                                .label(if self.inventory.permissions_expanded {
                                    "收起权限"
                                } else {
                                    "调整权限"
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.inventory.permissions_expanded =
                                        !this.inventory.permissions_expanded;
                                    cx.notify();
                                })),
                        )
                    }),
            )
            .when(
                self.inventory.permissions_expanded && host.capabilities & !CAP_VIEW != 0,
                |v| v.child(self.permissions(Some(host.capabilities), cx)),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(rgb(muted))
                    .child(if host.require_consent {
                        "需对方确认"
                    } else {
                        "允许免确认连接"
                    }),
            )
            .child(
                Button::new("host-details")
                    .ghost()
                    .label(if self.inventory.details_expanded {
                        "收起设备信息"
                    } else {
                        "设备信息"
                    })
                    .icon(if self.inventory.details_expanded {
                        Symbol::ChevronUp
                    } else {
                        Symbol::ChevronDown
                    })
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.inventory.details_expanded = !this.inventory.details_expanded;
                        cx.notify();
                    })),
            )
            .when(self.inventory.details_expanded, |v| {
                v.child(
                    v_flex()
                        .gap_2()
                        .text_sm()
                        .text_color(rgb(muted))
                        .child(format!("网络路径    {}", self.peer_label(&host.id)))
                        .child(format!(
                            "最近在线    {}",
                            host.last_seen
                                .with_timezone(&chrono::Local)
                                .format("%m-%d %H:%M")
                        ))
                        .child(format!("桌面授权    {expiry}"))
                        .child(
                            Button::new("copy-host-id")
                                .ghost()
                                .label("复制设备编号")
                                .on_click(cx.listener(move |_, _, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                        copy_id.clone(),
                                    ))
                                })),
                        ),
                )
            })
    }
}
