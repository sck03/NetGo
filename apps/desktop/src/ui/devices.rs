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
        let (_, _, border, _, muted) = self.colors();
        let connected = self.site_connected();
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
                                    .child("使用邀请连接"),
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
                                        .child("本次使用过的设备"),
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
            .when(!self.remote_only, |v| {
                v.child(
                    v_flex()
                        .gap_3()
                        .child(
                            h_flex()
                                .justify_between()
                                .child(div().font_weight(FontWeight::SEMIBOLD).child("站点设备"))
                                .when(connected, |row| {
                                    row.child(
                                        Button::new("refresh")
                                            .ghost()
                                            .icon(Symbol::RefreshCw)
                                            .label("刷新")
                                            .disabled(self.pending)
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.load_hosts(false, cx)
                                            })),
                                    )
                                }),
                        )
                        .when(self.hosts.is_empty(), |v| {
                            v.child(
                                h_flex()
                                    .gap_4()
                                    .py_5()
                                    .border_t_1()
                                    .border_color(rgb(border))
                                    .child(
                                        Icon::new(Symbol::Network).size_6().text_color(rgb(muted)),
                                    )
                                    .child(
                                        div().flex_1().text_sm().text_color(rgb(muted)).child(
                                            if connected && self.pending {
                                                "正在加载站点设备…"
                                            } else if connected && !self.site_error.is_empty() {
                                                self.site_error.as_str()
                                            } else if connected {
                                                "暂无已授权的设备，请联系站点管理员。"
                                            } else {
                                                "连接站点后，可从列表选择已授权的电脑。"
                                            }
                                            .to_owned(),
                                        ),
                                    )
                                    .when(!connected, |row| {
                                        row.child(
                                            Button::new("go-site").label("前往站点").on_click(
                                                cx.listener(|this, _, _, cx| {
                                                    this.navigate(Page::Site, cx)
                                                }),
                                            ),
                                        )
                                    }),
                            )
                        })
                        .children(self.hosts.iter().map(|host| {
                            let id = host.id.clone();
                            let caps = host.capabilities & self.requested;
                            let error = host.connect_error.as_deref().unwrap_or_default();
                            let ready = connected
                                && host.status == HostStatus::Ready
                                && caps & CAP_VIEW != 0
                                && error.is_empty();
                            h_flex()
                                .gap_3()
                                .py_3()
                                .border_t_1()
                                .border_color(rgb(border))
                                .child(Icon::new(Symbol::Monitor))
                                .child(v_flex().gap_1().flex_1().child(host.name.clone()).child(
                                    div().text_sm().text_color(rgb(muted)).child(format!(
                                        "{}   {}",
                                        host_state(host.status),
                                        if ready {
                                            access_label(caps)
                                        } else if !error.is_empty() {
                                            human(error)
                                        } else {
                                            String::new()
                                        }
                                    )),
                                ))
                                .child(
                                    Button::new(id.clone())
                                        .label("连接")
                                        .disabled(!ready)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.start_view(Some((id.clone(), caps)), cx)
                                        })),
                                )
                        }))
                        .when(!self.next_host.is_empty(), |v| {
                            v.child(
                                Button::new("more-hosts")
                                    .label("加载更多")
                                    .disabled(self.pending)
                                    .on_click(
                                        cx.listener(|this, _, _, cx| this.load_hosts(true, cx)),
                                    ),
                            )
                        }),
                )
            })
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
}
