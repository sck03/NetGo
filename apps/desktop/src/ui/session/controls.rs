//! Explicit remote actions bypass local window shortcuts without keyboard hooks.
use super::shortcuts::*;
use super::*;
use gpui_kit::assets::IconName as Symbol;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum ControlTab {
    Picture,
    Keyboard,
    Clipboard,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum RemotePlatform {
    Windows,
    Mac,
    Linux,
}

impl RemotePlatform {
    pub(super) fn from_name(name: &str) -> Self {
        match name.to_ascii_lowercase().as_str() {
            "mac" | "macos" | "darwin" => Self::Mac,
            "linux" => Self::Linux,
            _ => Self::Windows,
        }
    }
    pub(super) fn supports(self, code: u32) -> bool {
        self != Self::Mac || !netgo_domain::input::MAC_UNSUPPORTED_KEYS.contains(&code)
    }
    pub(super) fn quick_actions(self) -> &'static [Shortcut] {
        match self {
            Self::Windows => WINDOWS_QUICK,
            Self::Mac => MAC_QUICK,
            Self::Linux => LINUX_QUICK,
        }
    }

    fn shortcuts(self) -> impl Iterator<Item = &'static Shortcut> {
        let (editing, system) = match self {
            Self::Windows => (SHARED_EDITING, WINDOWS_SYSTEM),
            Self::Mac => (SHARED_MAC_EDITING, MAC_SYSTEM),
            Self::Linux => (SHARED_EDITING, LINUX_SYSTEM),
        };
        self.quick_actions()
            .iter()
            .chain(system)
            .chain(editing)
            .chain(SHARED_SYSTEM)
    }

    pub(super) fn input_help(self, error: &str) -> Option<&'static str> {
        (self == Self::Windows
            && matches!(error, "remote_input_denied" | "remote_input_unavailable"))
        .then_some(
            "Windows 被控端：先在普通窗口测试。管理员窗口、UAC 和锁屏可能限制输入；请对方在本机完成系统提示、解锁并切回普通窗口，再点击画面重试。",
        )
    }
}

fn chord(codes: &[u32]) -> Vec<RemoteInput> {
    let event = |code: u32, down| RemoteInput::Key {
        code: code as u8,
        down,
        extended: netgo_domain::input::EXTENDED_KEYS.contains(&code),
    };
    codes
        .iter()
        .map(|&code| event(code, true))
        .chain(codes.iter().rev().map(|&code| event(code, false)))
        .collect()
}

impl SessionWindow {
    pub(in crate::ui) fn set_local_ime(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if enabled != self.local_ime {
            self.release();
            self.local_ime = enabled;
            cx.notify();
        }
    }

    pub(super) fn shortcut(&mut self, codes: &[u32]) {
        if self.image.is_none() || self.switching() || self.confirming_end {
            return;
        }
        self.release();
        self.send_input(chord(codes));
    }

    pub(super) fn tool_panel(
        &self,
        id: &'static str,
        title: &'static str,
        surface: u32,
        available: gpui_kit::Size<Pixels>,
        body: AnyElement,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div()
            .id(id)
            .absolute()
            .top(px(64.))
            .right(px(12.))
            .max_h((available.height - px(108.)).max(px(120.)))
            .w(px(400.).min((available.width - px(24.)).max(px(240.))))
            .p_3()
            .rounded_lg()
            .bg(rgb(surface))
            .occlude()
            .overflow_y_scroll()
            .child(
                v_flex()
                    .gap_3()
                    .child(
                        h_flex()
                            .justify_between()
                            .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
                            .child(
                                Button::new((id, 0usize))
                                    .ghost()
                                    .icon(Symbol::X)
                                    .label("收起")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.close_tools(window, cx)
                                    })),
                            ),
                    )
                    .child(body),
            )
    }

    pub(super) fn control_center(&self, caps: u32, cx: &mut Context<Self>) -> impl IntoElement {
        let tabs = [
            (ControlTab::Picture, "画面", CAP_VIEW),
            (ControlTab::Keyboard, "键盘", CAP_INPUT),
            (ControlTab::Clipboard, "剪贴板", CAP_CLIPBOARD),
        ];
        let selected = tabs
            .iter()
            .find(|(tab, _, cap)| *tab == self.control_tab && caps & cap != 0)
            .map_or(ControlTab::Picture, |(tab, _, _)| *tab);
        v_flex()
            .gap_3()
            .child(
                h_flex().gap_2().flex_wrap().children(
                    tabs.into_iter().filter(|(_, _, cap)| caps & cap != 0).map(
                        |(tab, label, _)| {
                            Button::new(label)
                                .label(label)
                                .when(selected == tab, |button| button.primary())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.release();
                                    this.control_tab = tab;
                                    cx.notify();
                                }))
                        },
                    ),
                ),
            )
            .child(match selected {
                ControlTab::Picture => self.picture_settings(cx).into_any_element(),
                ControlTab::Clipboard => self.tools(CAP_CLIPBOARD, cx).into_any_element(),
                ControlTab::Keyboard => v_flex()
                    .gap_3()
                    .child(Checkbox::new("local-ime")
                        .label("使用本机输入法")
                        .checked(self.local_ime)
                        .on_click(cx.listener(|this, enabled, _, cx| {
                            this.set_local_ime(*enabled, cx);
                        })))
                    .child(div().text_xs().child(if self.local_ime {
                        "收起工具后，组词在本机进行，只发送确认的文字。快捷键仍交给远端。"
                    } else {
                        "按键交给远端输入法。也可用下方文字框发送中文。"
                    }))
                    .child(self.tools(CAP_INPUT, cx))
                    .child(div().text_sm().child("远端系统快捷键"))
                    .child(
                        h_flex().gap_2().flex_wrap().children(
                            [
                                (RemotePlatform::Windows, "Windows"),
                                (RemotePlatform::Mac, "macOS"),
                                (RemotePlatform::Linux, "Linux"),
                            ]
                            .into_iter()
                            .map(|(platform, label)| {
                                Button::new(label)
                                    .label(label)
                                    .when(self.remote_platform == platform, |button| {
                                        button.primary()
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.release();
                                        this.remote_platform = platform;
                                        this.with_owner(cx, |owner, _| owner.remember_platform(match platform {
                                            RemotePlatform::Windows => "windows",
                                            RemotePlatform::Mac => "macos",
                                            RemotePlatform::Linux => "linux",
                                        }));
                                        cx.notify();
                                    }))
                            }),
                        ),
                    )
                    .child(div().text_xs().child(
                        "请选择远端系统。快捷键仅发送到远程电脑，实际操作取决于远端系统设置。",
                    ))
                    .child(div().text_xs().child(
                        "本机 F11 切换观看全屏，Ctrl+Alt+Shift+Z 释放远端按键。下列按钮发送远端快捷键。",
                    ))
                    .child(div().text_xs().child(
                        "本机 Caps Lock 状态与远端独立，请用下方「切换大小写锁定」操作远端。",
                    ))
                    .child(v_flex().gap_2().children(
                        self.remote_platform.shortcuts().enumerate().map(
                            |(index, &(label, codes))| {
                                Button::new(("remote-shortcut", index))
                                    .label(label)
                                    .disabled(self.switching() || self.image.is_none())
                                    .on_click(cx.listener(move |this, _, _, _| this.shortcut(codes)))
                            },
                        ),
                    ))
                    .into_any_element(),
            })
    }

    pub(super) fn confirm_end(&mut self, cx: &mut Context<Self>) {
        self.release();
        self.controls = false;
        self.drawer = false;
        self.confirming_end = true;
        cx.notify();
    }

    pub(super) fn finished_overlay(
        &self,
        end: viewer::EndedView,
        surface: u32,
        muted: u32,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div()
            .absolute()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgba(0x0d1117eb))
            .occlude()
            .child(
                v_flex()
                    .w(px(440.))
                    .p_6()
                    .gap_4()
                    .rounded_lg()
                    .bg(rgb(surface))
                    .child(
                        div()
                            .text_lg()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(end.title),
                    )
                    .child(end.reason)
                    .child(div().text_sm().text_color(rgb(muted)).child(
                        if end.reconnect.is_some() {
                            "重新连接时会再次核对设备和授权。"
                        } else {
                            "请先返回设备列表，用原账号连接原站点。"
                        },
                    ))
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                Button::new("reconnect")
                                    .primary()
                                    .label(end.reconnect.unwrap_or("重新连接"))
                                    .disabled(end.reconnect.is_none())
                                    .on_click(cx.listener(|this, _, _, cx| this.reconnect(cx))),
                            )
                            .child(Button::new("back-devices").label("返回设备列表").on_click(
                                cx.listener(|this, _, window, cx| {
                                    this.with_owner(cx, |owner, cx| {
                                        owner.set_page(Page::Devices);
                                        owner.show_main(cx);
                                    });
                                    this.close(window, cx);
                                }),
                            )),
                    ),
            )
    }

    pub(super) fn end_confirmation(
        &self,
        surface: u32,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div()
            .absolute()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgba(0x00000099))
            .occlude()
            .child(
                v_flex()
                    .w(px(400.))
                    .p_6()
                    .gap_4()
                    .rounded_lg()
                    .bg(rgb(surface))
                    .child(div().text_lg().child("结束远程会话？"))
                    .child("连接和进行中的文件传输将停止，已下载文件会保留。")
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                Button::new("continue-view")
                                    .primary()
                                    .label("继续观看")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.confirming_end = false;
                                        window.focus(&this.focus, cx);
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("confirm-end")
                                    .danger()
                                    .label("结束会话")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.confirming_end = false;
                                        this.stop(cx);
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{RemotePlatform, chord};

    #[test]
    fn remote_shortcuts_are_valid_and_release_in_reverse_order() {
        for platform in [
            RemotePlatform::Windows,
            RemotePlatform::Mac,
            RemotePlatform::Linux,
        ] {
            assert!(platform.shortcuts().any(|(_, codes)| *codes == [20]));
            for &(_, codes) in platform.shortcuts() {
                let actions = chord(codes);
                let value = serde_json::to_value(&actions).unwrap();
                assert!(
                    netgo_core::remote::input::InputQueue::default()
                        .submit(actions)
                        .is_ok()
                );
                let events = value.as_array().unwrap();
                assert_eq!(events.len(), codes.len() * 2);
                for (index, code) in codes.iter().enumerate() {
                    assert_eq!(events[index]["code"], *code);
                    assert_eq!(events[index]["down"], true);
                    assert_eq!(events[events.len() - 1 - index]["code"], *code);
                    assert_eq!(events[events.len() - 1 - index]["down"], false);
                }
            }
        }
        assert_eq!(
            serde_json::to_value(chord(&[91, 9])).unwrap()[0]["extended"],
            true
        );
        assert_eq!(
            serde_json::to_value(chord(&[20])).unwrap()[0]["extended"],
            false
        );
        assert_eq!(RemotePlatform::from_name("macos"), RemotePlatform::Mac);
    }

    #[test]
    fn windows_injection_failures_have_targeted_recovery_help() {
        for error in ["remote_input_denied", "remote_input_unavailable"] {
            assert!(RemotePlatform::Windows.input_help(error).is_some());
            assert!(RemotePlatform::Mac.input_help(error).is_none());
            assert!(RemotePlatform::Linux.input_help(error).is_none());
        }
        for error in ["", "remote_input_full", "remote_input_unsupported"] {
            assert!(RemotePlatform::Windows.input_help(error).is_none());
        }
    }
}
