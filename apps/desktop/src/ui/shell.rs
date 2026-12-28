use super::*;
use gpui_kit::assets::IconName as Symbol;

impl Workspace {
    pub(super) fn panel(&self) -> Div {
        let (_, surface, border, _, _) = self.colors();
        v_flex()
            .gap_4()
            .p_5()
            .rounded_xl()
            .border_1()
            .border_color(rgb(border))
            .bg(rgb(surface))
    }
    pub(super) fn navigate(&mut self, page: Page, cx: &mut Context<Self>) {
        if self.page != page {
            self.send_input(json!({"type":"release"}));
            self.modifiers = 0;
            if let Some(viewer) = &self.viewer {
                viewer
                    .context
                    .display_frames
                    .store(page == Page::Devices, std::sync::atomic::Ordering::Release);
            }
            self.page = page;
            self.message.clear();
            cx.notify();
        }
    }
    fn sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let (bg, surface, border, fg, muted) = self.colors();
        let nav = |page: Page, icon: Symbol, title: &'static str| {
            let selected = page == self.page;
            h_flex()
                .id(title)
                .w_full()
                .px_3()
                .h(px(42.))
                .gap_3()
                .rounded_lg()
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
                .on_click(cx.listener(move |this, _, _, cx| this.navigate(page, cx)))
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
                                if self.remote_only {
                                    "远程版"
                                } else {
                                    "桌面版"
                                },
                            )),
                    ),
            )
            .child(nav(
                Page::Devices,
                Symbol::Monitor,
                if self.viewer.is_some() {
                    "返回会话"
                } else {
                    "远程连接"
                },
            ))
            .child(nav(Page::Sharing, Symbol::MonitorUp, "共享本机"))
            .when(!self.remote_only, |v| {
                v.child(nav(Page::Site, Symbol::Network, "站点网络"))
            })
            .child(nav(Page::Transfers, Symbol::ArrowRightLeft, "文件传输"))
            .child(div().flex_1())
            .when(!self.remote_only, |v| {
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
                h_flex()
                    .id("quit")
                    .cursor_pointer()
                    .px_3()
                    .h(px(42.))
                    .gap_3()
                    .rounded_lg()
                    .text_color(rgb(muted))
                    .hover(|style| style.bg(rgb(bg)))
                    .child(Icon::new(Symbol::Power).size_4())
                    .child("退出程序")
                    .on_click(cx.listener(|this, _, _, cx| this.quit(cx))),
            )
    }
}

impl Render for Workspace {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (bg, _, border, fg, muted) = self.colors();
        let viewing = self.viewer.is_some() && self.page == Page::Devices;
        let (title, body) = match self.page {
            Page::Devices if viewing => ("远程桌面", self.viewport(cx).into_any_element()),
            Page::Devices => ("远程连接", self.devices(cx).into_any_element()),
            Page::Sharing => ("共享本机", self.sharing_page(cx).into_any_element()),
            Page::Site => ("站点网络", self.site(cx).into_any_element()),
            Page::Transfers => ("文件传输", self.transfers(cx).into_any_element()),
            Page::Settings => ("偏好设置", self.settings(cx).into_any_element()),
        };
        let ready = self.sharing_state.status == "remote_host_ready" && self.sharing.is_some();
        h_flex()
            .size_full()
            .bg(rgb(bg))
            .text_color(rgb(fg))
            .text_base()
            .on_action(|_: &Fullscreen, window, _| window.toggle_fullscreen())
            .on_action(cx.listener(|this, _: &Quit, _, cx| this.quit(cx)))
            .when(!viewing, |v| v.child(self.sidebar(cx)))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .gap_4()
                    .when(!viewing, |v| {
                        v.p_6().child(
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
                                        .child(div().size_2().rounded_full().bg(rgb(if ready {
                                            self.accent()
                                        } else {
                                            muted
                                        })))
                                        .child(if ready {
                                            "本机正在共享"
                                        } else if self.sharing.is_some() {
                                            "正在准备共享"
                                        } else {
                                            "本机未共享"
                                        }),
                                ),
                        )
                    })
                    .when(viewing, |v| v.p_2())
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
                                .child(Button::new("close-tip").ghost().icon(Symbol::X).on_click(
                                    cx.listener(|this, _, _, cx| {
                                        this.message.clear();
                                        cx.notify();
                                    }),
                                )),
                        )
                    })
                    .when_some(self.sharing_state.consent.clone(), |v, (id, peer, caps)| {
                        v.child(self.consent(id, peer, caps, cx))
                    })
                    .child(
                        div()
                            .id(title)
                            .flex_1()
                            .min_h_0()
                            .when(!viewing, |v| v.overflow_y_scroll())
                            .child(body),
                    ),
            )
    }
}
