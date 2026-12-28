use super::*;
use gpui_kit::assets::IconName as Symbol;

pub(super) fn access_label(caps: u32) -> String {
    let mut labels = vec!["观看"];
    for (bit, label) in EXTRA {
        if caps & bit != 0 {
            labels.push(label);
        }
    }
    labels.join(" · ")
}
const EXTRA: [(u32, &str); 5] = [
    (CAP_INPUT, "键鼠"),
    (CAP_AUDIO, "声音"),
    (CAP_CLIPBOARD, "剪贴板"),
    (CAP_UPLOAD, "上传"),
    (CAP_DOWNLOAD, "下载"),
];
#[derive(Copy, Clone, PartialEq)]
pub(super) enum Group {
    All,
    Favorites,
    Recent,
}

fn available(host: &HostSummary) -> bool {
    host.status == HostStatus::Ready
        && host.capabilities & CAP_VIEW != 0
        && host.connect_error.as_deref().unwrap_or_default().is_empty()
}

impl Workspace {
    fn permissions(&self, cx: &mut Context<Self>) -> impl IntoElement {
        h_flex()
            .gap_4()
            .flex_wrap()
            .children(EXTRA.into_iter().map(|(bit, label)| {
                Checkbox::new(label)
                    .label(label)
                    .checked(self.requested & bit != 0)
                    .on_click(cx.listener(move |this, checked, _, cx| {
                        if *checked {
                            this.requested |= bit;
                        } else {
                            this.requested &= !bit;
                        }
                        cx.notify();
                    }))
            }))
    }
    pub(super) fn devices(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let (_, _, _, _, muted) = self.colors();
        v_flex()
            .gap_5()
            .child(
                self.panel()
                    .child(
                        h_flex()
                            .gap_2()
                            .child(Icon::new(Symbol::Link).text_color(rgb(self.accent())))
                            .child(
                                div()
                                    .text_lg()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child("快速连接"),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap_3()
                            .child(Input::new(&self.invitation).large().flex_1())
                            .child(
                                Button::new("connect")
                                    .large()
                                    .primary()
                                    .label("连接")
                                    .disabled(
                                        self.viewer.is_some()
                                            || self.value(&self.invitation, cx).trim().is_empty(),
                                    )
                                    .icon(Symbol::ArrowRight)
                                    .on_click(
                                        cx.listener(|this, _, _, cx| this.start_view(None, cx)),
                                    ),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap_3()
                            .child(div().text_sm().text_color(rgb(muted)).flex_1().child(
                                if self.requested == CAP_VIEW {
                                    "仅观看画面，不控制对方设备".into()
                                } else {
                                    devices::access_label(self.requested)
                                },
                            ))
                            .child(
                                Button::new("extras")
                                    .ghost()
                                    .label(if self.expanded {
                                        "收起权限"
                                    } else {
                                        "请求更多权限"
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
                    .when(self.expanded, |v| v.child(self.permissions(cx))),
            )
            .when(!self.recent.is_empty(), |v| {
                v.child(
                    v_flex()
                        .gap_2()
                        .child(
                            h_flex()
                                .justify_between()
                                .child(
                                    div()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child("最近使用 · 仅本次运行"),
                                )
                                .child(Button::new("clear").ghost().label("清空").on_click(
                                    cx.listener(|this, _, _, cx| {
                                        this.recent.clear();
                                        cx.notify();
                                    }),
                                )),
                        )
                        .children(self.recent.iter().enumerate().map(|(index, invitation)| {
                            let address =
                                invitation.split('@').nth(1).unwrap_or_default().to_owned();
                            let invitation = invitation.clone();
                            h_flex()
                                .gap_3()
                                .child(Icon::new(Symbol::Monitor))
                                .child(div().flex_1().child(address))
                                .child(Button::new(("recent", index)).label("填入邀请").on_click(
                                    cx.listener(move |this, _, window, cx| {
                                        this.invitation.update(cx, |input, cx| {
                                            input.set_value(invitation.clone(), window, cx)
                                        });
                                    }),
                                ))
                        })),
                )
            })
            .when(!self.remote_only, |v| v.child(self.inventory(cx)))
            .child(
                h_flex()
                    .gap_3()
                    .child(Icon::new(Symbol::MonitorUp).text_color(rgb(muted)))
                    .child(
                        div()
                            .text_sm()
                            .flex_1()
                            .text_color(rgb(muted))
                            .child("要让对方连接这台电脑？"),
                    )
                    .child(
                        Button::new("go-share").label("共享本机").on_click(
                            cx.listener(|this, _, _, cx| this.navigate(Page::Sharing, cx)),
                        ),
                    ),
            )
    }

    fn inventory(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let (bg, surface, border, _, muted) = self.colors();
        let connected = self.site_connected();
        let query = self.value(&self.host_filter, cx).trim().to_lowercase();
        let account = self.bookmark_account();
        let favorite = |host: &HostSummary| self.bookmarks.favorite(&account, &host.id);
        let rank = |host: &HostSummary| self.bookmarks.rank(&account, &host.id);
        let ready_count = self.hosts.iter().filter(|h| available(h)).count();
        let mut filtered: Vec<_> = self
            .hosts
            .iter()
            .filter(|h| {
                (!self.ready_only || available(h))
                    && match self.group {
                        Group::All => true,
                        Group::Favorites => favorite(h),
                        Group::Recent => rank(h).is_some(),
                    }
                    && (query.is_empty()
                        || [&h.name, &h.platform, &h.id]
                            .iter()
                            .any(|field| field.to_lowercase().contains(&query)))
            })
            .collect();
        filtered.sort_by_cached_key(|h| (!available(h), rank(h).unwrap_or(usize::MAX)));
        let chosen = filtered
            .iter()
            .copied()
            .find(|h| h.id == self.selected_host)
            .or_else(|| filtered.first().copied());
        v_flex()
            .gap_3()
            .child(
                h_flex()
                    .justify_between()
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(if connected {
                        format!(
                            "站点设备    {ready_count} 台可连接 / 已加载 {} 台",
                            self.hosts.len()
                        )
                    } else {
                        "站点设备".into()
                    }))
                    .when(connected, |v| {
                        v.child(
                            Button::new("refresh")
                                .ghost()
                                .icon(Symbol::RefreshCw)
                                .label("刷新")
                                .disabled(self.pending)
                                .on_click(cx.listener(|this, _, _, cx| this.load_hosts(false, cx))),
                        )
                    }),
            )
            .when(!connected || self.hosts.is_empty(), |v| {
                v.child(
                    self.panel().child(
                        h_flex()
                            .gap_3()
                            .child(Icon::new(Symbol::Network))
                            .child(
                                div().flex_1().text_color(rgb(muted)).child(
                                    if !connected {
                                        "连接站点后，可以选择已授权的电脑。"
                                    } else if self.pending {
                                        "正在加载设备…"
                                    } else if !self.site_error.is_empty() {
                                        &self.site_error
                                    } else {
                                        "暂无已授权设备，请联系站点管理员。"
                                    }
                                    .to_owned(),
                                ),
                            )
                            .when(!connected, |row| {
                                row.child(Button::new("go-site").label("前往站点").on_click(
                                    cx.listener(|this, _, _, cx| this.navigate(Page::Site, cx)),
                                ))
                            }),
                    ),
                )
            })
            .when(!self.hosts.is_empty(), |v| {
                v.child(
                    h_flex()
                        .gap_3()
                        .child(Input::new(&self.host_filter).flex_1())
                        .child(
                            Checkbox::new("ready-only")
                                .label("只看可连接")
                                .checked(self.ready_only)
                                .on_click(cx.listener(|this, value, _, cx| {
                                    this.ready_only = *value;
                                    cx.notify();
                                })),
                        ),
                )
                .child(
                    h_flex()
                        .gap_2()
                        .children(
                            [
                                (Group::All, "全部设备"),
                                (Group::Favorites, "我的收藏"),
                                (Group::Recent, "最近连接"),
                            ]
                            .map(|(group, label)| {
                                Button::new(label)
                                    .label(label)
                                    .when(self.group == group, |b| b.primary())
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.group = group;
                                        cx.notify();
                                    }))
                            }),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(rgb(muted))
                                .child("仅筛选已加载设备"),
                        ),
                )
                .when(filtered.is_empty(), |v| {
                    v.child(
                        div()
                            .text_color(rgb(muted))
                            .child("没有匹配项，请调整分组或筛选条件。"),
                    )
                })
            })
            .when_some(chosen, |v, selected| {
                v.child(
                    h_flex()
                        .items_start()
                        .gap_3()
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .gap_1()
                                .max_h(px(368.))
                                .id("hosts")
                                .overflow_y_scroll()
                                .children(filtered.into_iter().map(|host| {
                                    let id = host.id.clone();
                                    let active = selected.id == id;
                                    let color = if available(host) {
                                        self.accent()
                                    } else {
                                        muted
                                    };
                                    h_flex()
                                        .id(id.clone())
                                        .gap_3()
                                        .p_3()
                                        .rounded_lg()
                                        .cursor_pointer()
                                        .border_1()
                                        .border_color(rgb(if active {
                                            self.accent()
                                        } else {
                                            border
                                        }))
                                        .bg(rgb(if active { surface } else { bg }))
                                        .hover(|s| s.bg(rgb(surface)))
                                        .child(Icon::new(Symbol::Monitor).text_color(rgb(color)))
                                        .child(
                                            v_flex()
                                                .flex_1()
                                                .min_w_0()
                                                .gap_1()
                                                .child(div().truncate().child(host.name.clone()))
                                                .child(
                                                    div().text_sm().text_color(rgb(muted)).child(
                                                        format!(
                                                            "{} · {}{}",
                                                            host.platform,
                                                            host_state(host.status),
                                                            if favorite(host) {
                                                                " · 已收藏"
                                                            } else {
                                                                ""
                                                            }
                                                        ),
                                                    ),
                                                ),
                                        )
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.selected_host = id.clone();
                                            cx.notify();
                                        }))
                                })),
                        )
                        .child(self.host_details(selected, favorite(selected), cx)),
                )
            })
            .when(!self.next_host.is_empty(), |v| {
                v.child(
                    Button::new("more-hosts")
                        .label("加载更多")
                        .disabled(self.pending)
                        .on_click(cx.listener(|this, _, _, cx| this.load_hosts(true, cx))),
                )
            })
    }
    fn host_details(
        &self,
        host: &HostSummary,
        saved: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let (_, _, _, _, muted) = self.colors();
        let id = host.id.clone();
        let bookmark = id.clone();
        let caps = self.requested & host.capabilities;
        let reason = host
            .connect_error
            .as_deref()
            .filter(|code| !code.is_empty());
        self.panel()
            .flex_1()
            .min_w_0()
            .gap_3()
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
            )))
            .child(self.peer_label(&id))
            .child(
                div()
                    .text_sm()
                    .child(format!("可用权限    {}", access_label(host.capabilities))),
            )
            .child(
                div()
                    .text_sm()
                    .child(format!("本次请求    {}", access_label(caps))),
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
            .when_some(reason, |v, code| v.child(human(code)))
            .child(
                h_flex()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        Button::new("connect-host")
                            .primary()
                            .label("连接设备")
                            .disabled(
                                !available(host) || !self.site_connected() || self.viewer.is_some(),
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.start_view(Some((id.clone(), caps)), cx)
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
    }
}
