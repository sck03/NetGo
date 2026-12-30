//! Explicit remote actions bypass local window shortcuts without keyboard hooks.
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
        match name {
            "macos" | "darwin" => Self::Mac,
            "linux" => Self::Linux,
            _ => Self::Windows,
        }
    }
    fn shortcuts(self) -> &'static [(&'static str, &'static [u32])] {
        match self {
            Self::Windows => &[
                ("显示桌面 · Win+D", &[91, 68]),
                ("窗口视图 · Win+Tab", &[91, 9]),
                ("切换窗口 · Alt+Tab", &[164, 9]),
                ("关闭窗口 · Alt+F4", &[164, 115]),
                ("任务管理器 · Ctrl+Shift+Esc", &[162, 160, 27]),
                ("恢复标签页 · Ctrl+Shift+T", &[162, 160, 84]),
                ("全屏 · F11", &[122]),
                ("切换大小写锁定 · Caps Lock", &[20]),
            ],
            Self::Mac => &[
                ("显示桌面 · ⌘F3", &[91, 114]),
                ("窗口总览 · Ctrl+↑", &[162, 38]),
                ("切换应用 · ⌘Tab", &[91, 9]),
                ("关闭窗口 · ⌘W", &[91, 87]),
                ("强制退出面板 · ⌥⌘Esc", &[164, 91, 27]),
                ("恢复标签页 · ⇧⌘T", &[160, 91, 84]),
                ("全屏 · Ctrl+⌘F", &[162, 91, 70]),
                ("切换大小写锁定 · Caps Lock", &[20]),
            ],
            Self::Linux => &[
                ("显示桌面 · Super+D", &[91, 68]),
                ("窗口视图 · Super", &[91]),
                ("切换窗口 · Alt+Tab", &[164, 9]),
                ("关闭窗口 · Alt+F4", &[164, 115]),
                ("恢复标签页 · Ctrl+Shift+T", &[162, 160, 84]),
                ("全屏 · F11", &[122]),
                ("切换大小写锁定 · Caps Lock", &[20]),
            ],
        }
    }

    pub(super) fn input_help(self, error: &str) -> Option<&'static str> {
        (self == Self::Windows
            && matches!(error, "remote_input_denied" | "remote_input_unavailable"))
        .then_some(
            "Windows 被控端：先在普通窗口测试。管理员窗口、UAC 和锁屏可能限制输入；请对方在本机完成系统提示、解锁并切回普通窗口，再点击画面重试。",
        )
    }
}

fn chord(codes: &[u32]) -> Value {
    let event = |code: u32, down| {
        json!({"type":"key", "code":code, "down":down,
        "extended":matches!(code, 33..=40 | 45 | 46 | 91..=93 | 111 | 144 | 163 | 165)})
    };
    codes
        .iter()
        .map(|&code| event(code, true))
        .chain(codes.iter().rev().map(|&code| event(code, false)))
        .collect::<Vec<_>>()
        .into()
}

impl SessionWindow {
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
                                        cx.notify();
                                    }))
                            }),
                        ),
                    )
                    .child(div().text_xs().child(
                        "请选择远端系统。快捷键仅发送到远程电脑，实际操作取决于远端系统设置。",
                    ))
                    .child(div().text_xs().child(
                        "本机 F11 切换观看全屏，Ctrl+Shift+Esc 释放远端按键。下列按钮发送远端快捷键。",
                    ))
                    .child(div().text_xs().child(
                        "本机 Caps Lock 状态与远端独立，请用下方「切换大小写锁定」操作远端。",
                    ))
                    .child(v_flex().gap_2().children(
                        self.remote_platform.shortcuts().iter().enumerate().map(
                            |(index, &(label, codes))| {
                                Button::new(("remote-shortcut", index))
                                    .label(label)
                                    .on_click(cx.listener(move |this, _, _, _| {
                                        this.release();
                                        this.send_input(chord(codes));
                                    }))
                            },
                        ),
                    ))
                    .child(div().text_xs().child(
                        "中文等文字可在下方文字框用本机输入法编辑，再点击「发送文字」。",
                    ))
                    .child(self.tools(CAP_INPUT, cx))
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
        reason: String,
        can_reconnect: bool,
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
                            .child("远程会话已结束"),
                    )
                    .child(reason)
                    .child(div().text_sm().text_color(rgb(muted)).child(
                        "重连会重新申请授权。共享屏幕已变更时，请对方先重新选择屏幕并开启共享。",
                    ))
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                Button::new("reconnect")
                                    .primary()
                                    .label("重新连接")
                                    .disabled(!can_reconnect)
                                    .on_click(cx.listener(|this, _, _, cx| this.reconnect(cx))),
                            )
                            .child(Button::new("back-devices").label("返回设备列表").on_click(
                                cx.listener(|this, _, window, cx| {
                                    this.with_owner(cx, |owner, cx| {
                                        owner.page = Page::Devices;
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
            assert!(platform.shortcuts().iter().any(|(_, codes)| *codes == [20]));
            for &(_, codes) in platform.shortcuts() {
                let value = chord(codes);
                assert!(netgo_core::remote::input::valid_batch(&value));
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
        assert_eq!(chord(&[91, 9])[0]["extended"], true);
        assert_eq!(chord(&[20])[0]["extended"], false);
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
