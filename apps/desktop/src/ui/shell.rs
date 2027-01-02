use super::*;
use gpui_kit::assets::IconName as Symbol;

impl Workspace {
    pub(super) fn panel(&self) -> Div {
        let (_, surface, border, _, _) = self.colors();
        v_flex()
            .gap_4()
            .p_4()
            .rounded_xl()
            .border_1()
            .border_color(rgb(border))
            .bg(rgb(surface))
    }
    pub(super) fn navigate(&mut self, page: Page, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        self.select_page(page, cx);
    }
    // Tray actions, host prompts and the viewer can also change pages.
    pub(super) fn set_page(&mut self, page: Page) -> bool {
        if self.page == page {
            return false;
        }
        self.direct_secret = None;
        self.access = Default::default();
        self.page = page;
        true
    }
    fn select_page(&mut self, page: Page, cx: &mut Context<Self>) {
        if self.set_page(page) {
            self.message.clear();
            if matches!(page, Page::Settings | Page::Sharing) {
                self.refresh_device_settings(cx);
            }
            cx.notify();
        }
    }
    fn sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let (bg, surface, border, fg, muted) = self.colors();
        let nav = |page: Page, icon: Symbol, title: &'static str| {
            let selected = page == self.page;
            gpui_kit::base::Button::new(title)
                .selected(selected)
                .w_full()
                .justify_start()
                .px_3()
                .h(px(42.))
                .gap_3()
                .rounded_lg()
                .border_1()
                .border_color(rgb(surface))
                .focus_visible(|style| style.border_color(rgb(self.accent())))
                .cursor_pointer()
                .text_color(rgb(if selected { self.accent() } else { fg }))
                .when(selected, |v| {
                    v.bg(rgb(if self.dark { 0x163d36 } else { 0xe2f2ed }))
                        .font_weight(FontWeight::SEMIBOLD)
                })
                .when(!selected, |v| v.hover(|style| style.bg(rgb(bg))))
                .child(Icon::new(icon).size_4())
                .child(title)
                .when(page == Page::Sharing && self.sharing.is_some(), |v| {
                    v.child(div().size_2().rounded_full().bg(rgb(self.accent())))
                })
                .on_click(cx.listener(move |this, _, _, cx| this.select_page(page, cx)))
        };
        v_flex()
            .w(px(186.))
            .flex_shrink_0()
            .h_full()
            .border_r_1()
            .border_color(rgb(border))
            .bg(rgb(surface))
            .p_3()
            .gap_1()
            .child(
                h_flex()
                    .gap_2()
                    .px_2()
                    .py_4()
                    .child(img("netgo.svg").size_9())
                    .child(
                        v_flex()
                            .child(div().text_xl().font_weight(FontWeight::BOLD).child("NetGo"))
                            .child(div().text_xs().text_color(rgb(muted)).child(
                                if self.runtime.remote_only() {
                                    "远程版"
                                } else {
                                    "桌面版"
                                },
                            )),
                    ),
            )
            .child(nav(Page::Devices, Symbol::Monitor, "设备与连接"))
            .when(self.viewer.is_some(), |v| {
                v.child(
                    Button::new("return-view")
                        .primary()
                        .label("返回远程桌面")
                        .on_click(cx.listener(|this, _, _, cx| this.raise_view(cx))),
                )
            })
            .child(nav(Page::Sharing, Symbol::MonitorUp, "共享本机"))
            .when(!self.runtime.remote_only(), |v| {
                v.child(nav(Page::Site, Symbol::Network, "站点网络"))
            })
            .child(nav(Page::Transfers, Symbol::ArrowRightLeft, "文件传输"))
            .child(div().flex_1())
            .when(!self.runtime.remote_only(), |v| {
                let active = self.site_status.remote_active;
                let name = self
                    .profiles
                    .iter()
                    .find(|p| p.id == self.site_status.site_id)
                    .map(|p| p.name.clone())
                    .unwrap_or_else(|| "站点网络".into());
                v.child(
                    v_flex()
                        .gap_1()
                        .p_3()
                        .rounded_lg()
                        .bg(rgb(bg))
                        .child(div().text_sm().child(name))
                        .child(
                            div()
                                .text_xs()
                                .text_color(rgb(if active { self.accent() } else { muted }))
                                .child(if active {
                                    format!(
                                        "{}  {}",
                                        human(&self.site_status.state),
                                        self.site_status.data.ip
                                    )
                                } else if self.service_down {
                                    "后台服务未启动".into()
                                } else {
                                    human(&self.site_status.state)
                                }),
                        ),
                )
            })
            .child(nav(Page::Settings, Symbol::Settings, "偏好设置"))
            .child(
                Button::new("background")
                    .label(if cfg!(target_os = "linux") {
                        "最小化到后台"
                    } else {
                        "收起到托盘"
                    })
                    .on_click(cx.listener(|this, _, window, cx| this.close_to_tray(window, cx))),
            )
            .child(
                gpui_kit::base::Button::new("quit")
                    .justify_start()
                    .cursor_pointer()
                    .px_3()
                    .h(px(42.))
                    .gap_3()
                    .rounded_lg()
                    .border_1()
                    .border_color(rgb(surface))
                    .focus_visible(|style| style.border_color(rgb(self.accent())))
                    .text_color(rgb(muted))
                    .hover(|style| style.bg(rgb(bg)))
                    .child(Icon::new(Symbol::Power).size_4())
                    .child("退出程序")
                    .on_click(cx.listener(|this, _, _, cx| this.quit(cx))),
            )
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_tray();
        if self.quitting {
            let (bg, _, _, fg, _) = self.colors();
            return h_flex()
                .size_full()
                .bg(rgb(bg))
                .text_color(rgb(fg))
                .justify_center()
                .child("正在保存设置并结束会话…")
                .into_any_element();
        }
        if std::mem::take(&mut self.reset_filter) {
            self.host_filter
                .update(cx, |field, cx| field.set_value("", window, cx));
        }
        if self.page != Page::Devices {
            self.direct_secret = None;
        }
        if self.page != Page::Settings {
            self.access = Default::default();
        }
        let (bg, _, border, fg, muted) = self.colors();
        let (title, body) = match self.page {
            Page::Devices => ("设备与连接", self.devices(window, cx).into_any_element()),
            Page::Sharing => ("共享本机", self.sharing_page(cx).into_any_element()),
            Page::Site => ("站点网络", self.site(cx).into_any_element()),
            Page::Transfers => ("文件传输", self.transfers(cx).into_any_element()),
            Page::Settings => ("偏好设置", self.settings(cx).into_any_element()),
        };
        let saves = self.persistence.status();
        v_flex()
            .size_full()
            .bg(rgb(bg))
            .text_color(rgb(fg))
            .text_base()
            .children(caption::bar(
                window,
                caption::workspace_title(self.runtime.remote_only()),
                self.colors().1,
                cx.listener(|this, _, window, cx| this.close_to_tray(window, cx)),
            ))
            .on_action(|_: &Fullscreen, window, _| window.toggle_fullscreen())
            .on_action(cx.listener(|this, _: &Quit, _, cx| this.quit(cx)))
            .key_context("Workspace")
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &ShowTransfers, window, cx| {
                this.navigate(Page::Transfers, window, cx)
            }))
            .on_action(cx.listener(|this, _: &SearchDevices, window, cx| {
                this.navigate(Page::Devices, window, cx);
                let field = if this.site_connected() {
                    &this.host_filter
                } else {
                    &this.invitation
                };
                field.update(cx, |state, cx| state.focus(window, cx));
            }))
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .child(self.sidebar(cx))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .gap_4()
                            .p_6()
                            .child(
                                h_flex()
                                    .justify_between()
                                    .child(
                                        div()
                                            .text_2xl()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(title),
                                    )
                                    .child(
                                        h_flex()
                                            .gap_2()
                                            .text_sm()
                                            .text_color(rgb(muted))
                                            .child(div().size_2().rounded_full().bg(rgb(
                                                if self.sharing.is_some() {
                                                    self.accent()
                                                } else {
                                                    muted
                                                },
                                            )))
                                            .child(self.share_label()),
                                    ),
                            )
                            .when(!self.message.is_empty(), |v| {
                                v.child(
                                    h_flex()
                                        .px_3()
                                        .py_2()
                                        .gap_2()
                                        .rounded_lg()
                                        .bg(rgb(if self.dark { 0x333735 } else { 0xfef6e4 }))
                                        .border_1()
                                        .border_color(rgb(border))
                                        .child(div().flex_1().child(self.message.clone()))
                                        .child(
                                            Button::new("close-tip")
                                                .ghost()
                                                .icon(Symbol::X)
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.message.clear();
                                                    cx.notify();
                                                })),
                                        ),
                                )
                            })
                            .when(saves.pending, |v| {
                                v.child(
                                    h_flex()
                                        .gap_2()
                                        .text_sm()
                                        .text_color(rgb(muted))
                                        .child(div().flex_1().child(if saves.error.is_some() {
                                            "偏好设置或收藏尚未保存，请检查数据目录后重试。"
                                        } else {
                                            "正在保存…"
                                        }))
                                        .when(saves.error.is_some(), |row| {
                                            row.child(
                                                Button::new("retry-save")
                                                    .label("重试保存")
                                                    .on_click(cx.listener(|this, _, _, _| {
                                                        this.persistence.retry()
                                                    })),
                                            )
                                        }),
                                )
                            })
                            .when_some(
                                self.sharing_state.consent.clone(),
                                |v, (id, peer, caps, seconds)| {
                                    v.child(self.consent(id, peer, caps, seconds, cx))
                                },
                            )
                            .child(
                                div()
                                    .id(title)
                                    .flex_1()
                                    .min_h_0()
                                    .overflow_y_scroll()
                                    .child(body),
                            )
                            .when(
                                !self.runtime.remote_only() && self.site_status.remote_active,
                                |v| {
                                    let data = &self.site_status.data;
                                    let degraded = self.site_status.state == "degraded";
                                    let ready = self.site_connected();
                                    v.child(
                                        h_flex()
                                            .gap_3()
                                            .flex_wrap()
                                            .text_sm()
                                            .text_color(rgb(muted))
                                            .child(
                                                div()
                                                    .text_color(rgb(if degraded || !ready {
                                                        if self.dark { 0xf2c66d } else { 0x986500 }
                                                    } else {
                                                        self.accent()
                                                    }))
                                                    .child(if degraded {
                                                        "连接降级，部分网络能力受限".into()
                                                    } else {
                                                        human(&self.site_status.state)
                                                    }),
                                            )
                                            .child(data.ip.clone())
                                            .child(connection::path_label(&self.site_status.path))
                                            .when(ready && !data.stats_stale, |bar| {
                                                bar.child(format!(
                                                    "↓ {}    ↑ {}",
                                                    connection::rate(data.rx),
                                                    connection::rate(data.tx)
                                                ))
                                            }),
                                    )
                                },
                            ),
                    ),
            )
            .into_any_element()
    }
}
