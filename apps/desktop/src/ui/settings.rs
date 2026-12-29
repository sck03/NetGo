use super::*;

impl Workspace {
    pub(super) fn settings(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let snapshot = self.runtime.device.snapshot().unwrap_or_default();
        let resume = snapshot["resume"].as_str().unwrap_or_default();
        self.panel()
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
                    .checked(self.runtime.login_startup_enabled().unwrap_or(false))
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
            .child(
                Checkbox::new("resume-sharing")
                    .label(if resume.is_empty() {
                        "登录系统后恢复直连共享（需先授权可信设备）".to_owned()
                    } else {
                        format!("登录系统后恢复直连共享  {resume}")
                    })
                    .checked(!resume.is_empty())
                    .on_click(cx.listener(|this, checked, _, cx| {
                        let address = if *checked {
                            this.direct_address(cx)
                        } else {
                            Ok(String::new())
                        };
                        this.message = match address.and_then(|address| {
                            this.runtime
                                .device
                                .resume(&address, "")
                                .map_err(|err| human(&err.to_string()))
                        }) {
                            Ok(()) => String::new(),
                            Err(error) => error,
                        };
                        this.login_startup = this.runtime.login_startup_enabled().unwrap_or(false);
                        this.sync_tray();
                        cx.notify();
                    })),
            )
            .child(div().child(format!("本机设备码：{}", self.runtime.device_code())))
            .child(
                div()
                    .text_sm()
                    .child("可信设备授权可随时撤销。共享与观看可以分别停止。"),
            )
            .children(
                snapshot["devices"]
                    .as_object()
                    .cloned()
                    .unwrap_or_default()
                    .into_iter()
                    .map(|(code, grant)| {
                        let id = code.clone();
                        h_flex()
                            .gap_3()
                            .child(
                                div()
                                    .flex_1()
                                    .child(format!("{} · 到期 {}", code, grant["expires"])),
                            )
                            .child(Button::new(id.clone()).label("撤销").on_click(cx.listener(
                                move |this, _, _, cx| {
                                    match this.runtime.device.revoke(&id) {
                                        Ok(()) => {
                                            if !this.site_share {
                                                this.sharing.take();
                                                this.sharing_state = SessionState::default();
                                            }
                                        }
                                        Err(err) => this.message = human(&err.to_string()),
                                    }
                                    this.login_startup = this.runtime.login_startup_enabled().unwrap_or(false);
                                    this.sync_tray();
                                    cx.notify();
                                },
                            )))
                    }),
            )
    }
}
