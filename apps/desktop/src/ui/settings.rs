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
                                cx.notify();
                            }))
                    }),
                ),
            )
            .child(div().child("共享画质（下次连接生效）"))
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
                            .when(self.quality == quality, |button| button.primary())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.quality = quality;
                                cx.notify();
                            }))
                    }),
                ),
            )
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
                                    cx.notify();
                                },
                            )))
                    }),
            )
    }
}
