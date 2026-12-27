use super::*;

impl Workspace {
    pub(super) fn settings(&self, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .gap_4()
            .child(
                div()
                    .text_lg()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("外观与设备"),
            )
            .child(
                Button::new("theme")
                    .label(if self.dark {
                        "使用浅色主题"
                    } else {
                        "使用深色主题"
                    })
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.dark = !this.dark;
                        Theme::change(
                            if this.dark {
                                ThemeMode::Dark
                            } else {
                                ThemeMode::Light
                            },
                            Some(window),
                            cx,
                        );
                        Theme::global_mut(cx).primary = rgb(0x2563eb).into();
                        cx.notify();
                    })),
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
                    .label("登录系统后恢复本机共享")
                    .checked(self.unattended)
                    .on_click(cx.listener(|this, checked, _, cx| {
                        let address = this.value(&this.bind, cx);
                        match this
                            .runtime
                            .device
                            .resume(if *checked { &address } else { "" }, "")
                        {
                            Ok(_) => this.unattended = *checked,
                            Err(error) => this.message = human(&error.to_string()),
                        }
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
                self.runtime
                    .device
                    .snapshot()
                    .ok()
                    .and_then(|v| v["devices"].as_object().cloned())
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
                                    let _ = this.runtime.device.revoke(&id);
                                    this.sharing.take();
                                    cx.notify();
                                },
                            )))
                    }),
            )
    }
}
