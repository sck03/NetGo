use super::*;

impl SessionWindow {
    pub(super) fn picture_settings(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let picture = self
            .owner
            .upgrade()
            .map(|owner| owner.read(cx).view.picture.clone())
            .unwrap_or_default();
        let settings = picture.settings.as_ref();
        let can_input = self
            .owner
            .upgrade()
            .is_some_and(|owner| owner.read(cx).viewer_state.capabilities & CAP_INPUT != 0);
        let disabled = settings.is_none() || picture.pending || self.switching();
        v_flex()
            .p_2()
            .gap_2()
            .child(
                h_flex()
                    .gap_2()
                    .flex_wrap()
                    .child(div().child(if picture.pending {
                        "正在调整画面…"
                    } else {
                        "画面质量"
                    }))
                    .children(
                        ["自动", "流畅", "均衡", "高清", "高帧率"]
                            .into_iter()
                            .enumerate()
                            .map(|(quality, label)| {
                                Button::new(("session-quality", quality))
                                    .label(label)
                                    .disabled(disabled)
                                    .when(
                                        settings.is_some_and(|s| s.quality == quality as u32),
                                        |b| b.primary(),
                                    )
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.release();
                                        this.with_owner(cx, |owner, cx| {
                                            owner.configure_picture(Some(quality as u32), None, cx)
                                        });
                                    }))
                            }),
                    ),
            )
            .when_some(settings.filter(|s| s.quality == 0), |v, settings| {
                v.child(
                    div()
                        .text_xs()
                        .child(format!("自动调节 · 当前档位 {}", settings.active_quality)),
                )
            })
            .when_some(
                settings.filter(|s| can_input && s.can_switch_display && s.displays.len() > 1),
                |v, settings| {
                    v.child(
                        h_flex().gap_2().flex_wrap().child("远程屏幕").children(
                            settings
                                .displays
                                .iter()
                                .enumerate()
                                .map(|(index, display)| {
                                    let id = display.id;
                                    Button::new(("session-display", index))
                                        .label(format!(
                                            "屏幕 {} · {}×{}",
                                            index + 1,
                                            display.width,
                                            display.height
                                        ))
                                        .disabled(disabled || settings.display == id)
                                        .when(settings.display == id, |b| b.primary())
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.release();
                                            this.with_owner(cx, |owner, cx| {
                                                owner.configure_picture(None, Some(id), cx)
                                            });
                                        }))
                                }),
                        ),
                    )
                },
            )
    }
}
