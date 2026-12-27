use super::*;

impl Workspace {
    pub(super) fn start_sharing(&mut self, cx: &mut Context<Self>) {
        let address = self.value(&self.bind, cx);
        let site = if address.is_empty() && !self.selected.is_empty() {
            Some(self.selected.clone())
        } else {
            None
        };
        match self.runtime.share(
            &address,
            site,
            if cfg!(windows) { 63 } else { 59 },
            self.unattended,
            self.quality,
        ) {
            Ok(job) => {
                self.watch(job, false, cx);
                self.message.clear();
            }
            Err(error) => self.message = human(&error.to_string()),
        }
        cx.notify();
    }
    pub(super) fn sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let (_, surface, border, fg, muted) = self.colors();
        let pages = if self.remote_only {
            vec![
                (Page::Devices, "远程设备"),
                (Page::Transfers, "文件传输"),
                (Page::Settings, "设置"),
            ]
        } else {
            vec![
                (Page::Devices, "远程设备"),
                (Page::Site, "站点网络"),
                (Page::Transfers, "文件传输"),
                (Page::Settings, "设置"),
            ]
        };
        v_flex()
            .w(px(220.))
            .h_full()
            .p_5()
            .gap_6()
            .bg(rgb(surface))
            .border_r_1()
            .border_color(rgb(border))
            .child(
                v_flex()
                    .gap_1()
                    .child(
                        div()
                            .text_2xl()
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(fg))
                            .child("NetGo"),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(rgb(muted))
                            .child(if self.remote_only {
                                "REMOTE"
                            } else {
                                "连接你的设备与网络"
                            }),
                    ),
            )
            .child(
                v_flex()
                    .gap_2()
                    .children(pages.into_iter().map(|(page, label)| {
                        let selected = self.page == page;
                        Button::new(label)
                            .label(label)
                            .w_full()
                            .when(selected, |button| button.primary())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.page = page;
                                this.send_input(json!({"type":"release"}));
                                this.modifiers = 0;
                                cx.notify();
                            }))
                    })),
            )
            .child(div().flex_1())
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(muted))
                    .child(format!("NetGo {}", netgo_domain::VERSION)),
            )
    }
    pub(super) fn permissions(&self, cx: &mut Context<Self>) -> impl IntoElement {
        h_flex().gap_4().flex_wrap().children(
            [
                (CAP_INPUT, "键鼠"),
                (CAP_AUDIO, "声音"),
                (CAP_CLIPBOARD, "剪贴板"),
                (CAP_UPLOAD, "上传"),
                (CAP_DOWNLOAD, "下载"),
            ]
            .into_iter()
            .map(|(bit, label)| {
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
            }),
        )
    }
    pub(super) fn devices(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let (_, surface, border, fg, muted) = self.colors();
        v_flex()
            .gap_5()
            .child(
                v_flex()
                    .p_5()
                    .gap_4()
                    .bg(rgb(surface))
                    .rounded_xl()
                    .border_1()
                    .border_color(rgb(border))
                    .child(
                        div()
                            .text_lg()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("连接远程设备"),
                    )
                    .child(
                        h_flex()
                            .gap_3()
                            .child(Input::new(&self.invitation).flex_1())
                            .child(
                                Button::new("direct-connect")
                                    .primary()
                                    .label("连接设备")
                                    .on_click(
                                        cx.listener(|this, _, _, cx| this.start_view(None, cx)),
                                    ),
                            ),
                    )
                    .child(self.permissions(cx))
                    .child(
                        div()
                            .text_sm()
                            .text_color(rgb(muted))
                            .child("默认仅观看。其他操作需要对方授权。"),
                    ),
            )
            .when(!self.remote_only, |view| {
                view.child(
                    v_flex()
                        .gap_3()
                        .child(
                            h_flex()
                                .justify_between()
                                .child(
                                    div()
                                        .text_lg()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child("站点中的设备"),
                                )
                                .child(
                                    Button::new("refresh-devices")
                                        .label("刷新")
                                        .disabled(self.pending || self.selected.is_empty())
                                        .on_click(
                                            cx.listener(|this, _, _, cx| {
                                                this.load_hosts(false, cx)
                                            }),
                                        ),
                                ),
                        )
                        .when(self.hosts.is_empty(), |view| {
                            view.child(
                                div()
                                    .p_6()
                                    .text_color(rgb(muted))
                                    .child("连接站点后，这里会显示已授权的远程电脑。"),
                            )
                        })
                        .children(self.hosts.iter().map(|host| {
                            let id = host["id"].as_str().unwrap_or("").to_owned();
                            let ready = host["status"] == "ready";
                            let name = host["name"].as_str().unwrap_or("远程电脑").to_owned();
                            h_flex()
                                .p_4()
                                .gap_4()
                                .bg(rgb(surface))
                                .rounded_lg()
                                .border_1()
                                .border_color(rgb(border))
                                .child(
                                    v_flex()
                                        .flex_1()
                                        .gap_1()
                                        .child(
                                            div()
                                                .text_color(rgb(fg))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .child(name),
                                        )
                                        .child(div().text_sm().text_color(rgb(muted)).child(
                                            host_state(host["status"].as_str().unwrap_or("")),
                                        )),
                                )
                                .child(
                                    Button::new(id.clone())
                                        .label("连接")
                                        .disabled(!ready)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.start_view(Some(id.clone()), cx)
                                        })),
                                )
                        }))
                        .when(!self.next_host.is_empty(), |view| {
                            view.child(
                                Button::new("more-hosts").label("加载更多").on_click(
                                    cx.listener(|this, _, _, cx| this.load_hosts(true, cx)),
                                ),
                            )
                        }),
                )
            })
            .child(
                v_flex()
                    .p_5()
                    .gap_3()
                    .bg(rgb(surface))
                    .rounded_xl()
                    .border_1()
                    .border_color(rgb(border))
                    .child(
                        div()
                            .text_lg()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("共享本机桌面"),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(rgb(muted))
                            .child("只共享当前已登录用户的桌面。"),
                    )
                    .child(
                        h_flex()
                            .gap_3()
                            .flex_wrap()
                            .child(Input::new(&self.bind).w(px(240.)))
                            .child(
                                Button::new("start-share")
                                    .primary()
                                    .label("开启共享")
                                    .disabled(self.sharing.is_some())
                                    .on_click(cx.listener(|this, _, _, cx| this.start_sharing(cx))),
                            )
                            .when(self.sharing.is_some(), |view| {
                                view.child(
                                    h_flex()
                                        .gap_3()
                                        .child(
                                            div().flex_1().child(human(&self.sharing_state.status)),
                                        )
                                        .child(
                                            Button::new("stop-share").label("停止共享").on_click(
                                                cx.listener(|this, _, _, cx| {
                                                    this.sharing.take();
                                                    cx.notify();
                                                }),
                                            ),
                                        ),
                                )
                            })
                            .child(
                                h_flex()
                                    .gap_3()
                                    .child(div().flex_1().text_sm().text_color(rgb(muted)).child(
                                        format!("设备码 {}…", &self.runtime.device_code()[..12]),
                                    ))
                                    .child(
                                        Button::new("copy-device").label("复制设备码").on_click(
                                            cx.listener(|this, _, _, cx| {
                                                cx.write_to_clipboard(ClipboardItem::new_string(
                                                    this.runtime.device_code(),
                                                ))
                                            }),
                                        ),
                                    ),
                            )
                            .child(
                                Button::new("copy-invitation")
                                    .label("复制连接邀请")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        let address = this.value(&this.bind, cx);
                                        match netgo_core::remote::device::invitation(
                                            &this.runtime.device.identity,
                                            &address,
                                            29991,
                                            "",
                                        ) {
                                            Ok(invitation) => {
                                                cx.write_to_clipboard(ClipboardItem::new_string(
                                                    invitation,
                                                ));
                                                this.message =
                                                    "邀请已复制，发送给需要连接的设备".into();
                                            }
                                            Err(error) => this.message = human(&error.to_string()),
                                        }
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
    }
}
