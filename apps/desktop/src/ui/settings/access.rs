//! Local owner controls. A draft is destroyed on navigation or submission.
use super::*;
use netgo_core::remote::device::{
    DirectAccess, DirectApproval, TRUST_DAYS, validate_access_password,
};
use zeroize::Zeroizing;

#[derive(Default)]
pub(in crate::ui) struct AccessDraft {
    password: Option<(Entity<InputState>, Entity<InputState>)>,
    peer: Option<String>,
    caps: u32,
    days: Option<u32>,
}

impl AccessDraft {
    pub(super) fn edit(&mut self, code: &str, caps: u32) {
        *self = Self {
            peer: Some(code.into()),
            caps,
            ..Self::default()
        };
    }

    pub(super) fn editing(&self, code: &str) -> bool {
        self.peer.as_deref() == Some(code)
    }
}

impl Workspace {
    pub(super) fn last_access(&self, last: &DirectAccess) -> Div {
        let via = match last.approval {
            DirectApproval::Manual => "现场批准",
            DirectApproval::Password => "访问密码",
            DirectApproval::Trusted => "可信设备",
        };
        let time = chrono::DateTime::from_timestamp(last.at, 0)
            .map(|t| {
                t.with_timezone(&chrono::Local)
                    .format("%m-%d %H:%M")
                    .to_string()
            })
            .unwrap_or_default();
        div()
            .text_xs()
            .text_color(rgb(self.colors().4))
            .child(format!(
                "最近放行  {time}  ·  {via}  ·  {}…  ·  {}",
                last.peer.chars().take(12).collect::<String>(),
                devices::access_label(last.caps)
            ))
    }

    fn permission_editor(&self, allowed: u32, cx: &mut Context<Self>) -> impl IntoElement {
        h_flex()
            .flex_wrap()
            .gap_3()
            .child(div().text_sm().child("观看"))
            .children(
                devices::EXTRA
                    .into_iter()
                    .filter(move |(bit, _)| allowed & bit != 0)
                    .map(|(bit, label)| {
                        Checkbox::new(format!("allow-{bit}"))
                            .checked(self.access.caps & bit != 0)
                            .label(label)
                            .on_click(cx.listener(move |this, checked, _, cx| {
                                if *checked {
                                    this.access.caps |= bit;
                                } else {
                                    this.access.caps &= !bit;
                                }
                                cx.notify();
                            }))
                    }),
            )
    }

    fn cancel_access(&self, cx: &mut Context<Self>) -> impl IntoElement {
        Button::new("cancel-access-edit")
            .ghost()
            .label("取消")
            .on_click(cx.listener(|this, _, _, cx| {
                this.access = AccessDraft::default();
                cx.notify();
            }))
    }

    pub(super) fn grant_editor(
        &self,
        code: &str,
        allowed: u32,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let code = code.to_owned();
        v_flex()
            .gap_2()
            .child(self.permission_editor(allowed, cx))
            .child(
                h_flex()
                    .gap_2()
                    .flex_wrap()
                    .children(
                        std::iter::once(None)
                            .chain(TRUST_DAYS.map(Some))
                            .map(|days| {
                                let label = days.map_or_else(
                                    || "保留到期时间".to_owned(),
                                    |days| format!("从现在起 {days} 天"),
                                );
                                Button::new(("renew-access", days.unwrap_or_default() as usize))
                                    .label(label)
                                    .when(self.access.days == days, |b| b.primary())
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.access.days = days;
                                        cx.notify();
                                    }))
                            }),
                    )
                    .child(
                        Button::new("save-access-edit")
                            .label("保存")
                            .disabled(self.device_pending)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let draft = std::mem::take(&mut this.access);
                                this.update_device_settings(
                                    DeviceSettingsAction::Edit(
                                        code.clone(),
                                        draft.caps,
                                        draft.days,
                                    ),
                                    cx,
                                );
                            })),
                    )
                    .child(self.cancel_access(cx)),
            )
    }

    pub(super) fn password_access(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let enabled = self.device_snapshot.password_caps;
        let description = enabled.map_or_else(|| "未开启".into(), devices::access_label);
        v_flex().gap_2()
            .child(h_flex().gap_2().flex_wrap()
                .child(div().flex_1().text_sm().child(format!("固定访问密码  ·  {description}")))
                .child(Button::new("edit-password").label(if enabled.is_some() { "更改密码与权限" } else { "设置密码" })
                    .disabled(self.device_pending)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.access = AccessDraft {
                            caps: this.device_snapshot.password_caps.unwrap_or(CAP_VIEW),
                            password: Some((
                                input_state(window, cx, "新访问密码，至少 12 个字符", true),
                                input_state(window, cx, "再次输入访问密码", true),
                            )),
                            ..AccessDraft::default()
                        };
                        cx.notify();
                    })))
                .when(enabled.is_some(), |row| row.child(Button::new("disable-password").danger()
                    .label("关闭密码访问").disabled(self.device_pending)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.access = AccessDraft::default();
                        this.update_device_settings(DeviceSettingsAction::DisablePassword, cx);
                    })))))
            .when_some(self.access.password.as_ref(), |panel, (password, repeat)| {
                panel.child(div().text_sm().text_color(rgb(self.colors().4))
                    .child("持有邀请和密码的人可按以下权限免确认接入。改密或关闭会断开密码连接。请使用独立长密码。"))
                    .child(h_flex().gap_2().child(Input::new(password).flex_1()).child(Input::new(repeat).flex_1()))
                    .child(self.permission_editor(CAP_ALL, cx))
                    .child(h_flex().gap_2().child(Button::new("set-access-password").primary()
                        .label("保存并启用").disabled(self.device_pending)
                        .on_click(cx.listener(|this, _, _, cx| this.save_password(cx))))
                        .child(self.cancel_access(cx)))
            })
    }

    fn save_password(&mut self, cx: &mut Context<Self>) {
        let Some((password, repeat)) = self.access.password.as_ref() else {
            return;
        };
        let password = Zeroizing::new(self.value(password, cx));
        if let Err(error) = validate_access_password(&password) {
            self.message = human(&error.to_string());
        } else if password.as_str() != repeat.read(cx).value().as_ref() {
            self.message = "两次输入的访问密码不一致，请重新核对。".into();
        } else {
            let draft = std::mem::take(&mut self.access);
            self.update_device_settings(DeviceSettingsAction::Password(password, draft.caps), cx);
        }
        cx.notify();
    }
}
