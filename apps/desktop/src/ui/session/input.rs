//! Text remains editable until this viewer receives the matching acknowledgement.
use super::*;

pub(super) struct PendingText {
    id: u64,
    submitted: String,
    queued: Instant,
}

#[derive(Default)]
pub(super) struct ScrollAccumulator([f32; 2]);

impl ScrollAccumulator {
    pub(super) fn take(&mut self, pixels: f32, horizontal: bool) -> i32 {
        let remainder = &mut self.0[usize::from(horizontal)];
        if !pixels.is_finite() {
            *remainder = 0.;
            return 0;
        }
        // The protocol is positive up/right. GPUI is positive up/left.
        let signed = if horizontal { -pixels } else { pixels };
        let distance = (*remainder + signed * 3.).clamp(-1200., 1200.);
        let amount = distance.trunc() as i32;
        *remainder = distance - amount as f32;
        amount
    }
}

impl SessionWindow {
    pub(super) fn release(&mut self) {
        self.ime = None;
        self.send_input(vec![RemoteInput::Release]);
        self.reset_input_state();
    }

    fn reset_input_state(&mut self) {
        self.modifiers = 0;
        self.pressed.clear();
        self.buttons = 0;
        self.pointer = None;
        self.scroll = ScrollAccumulator::default();
    }

    pub(super) fn send_input(&mut self, events: Vec<RemoteInput>) -> bool {
        let Some(job) = self.session.upgrade() else {
            return false;
        };
        if job.state.borrow().capabilities & CAP_INPUT == 0
            || (events != [RemoteInput::Release]
                && (job.frames.switching() || self.image.is_none()))
        {
            return false;
        }
        let kind = events.last().map_or("input", RemoteInput::kind);
        let has_up = events.iter().any(RemoteInput::is_up);
        if let Err(err) = job.input.submit(events) {
            // The queue replaces the rejected up with a release of all held input.
            if has_up {
                self.reset_input_state();
            }
            job.report_input_error(kind, err);
            return false;
        }
        true
    }
    pub(super) fn modifier_events(&self, keys: &Modifiers) -> (u32, Vec<RemoteInput>) {
        let current = keys::modifier_mask(
            [keys.control, keys.alt, keys.shift, keys.platform],
            keys::modifier_pressed,
        );
        let mut events = Vec::new();
        let changes = self.modifiers ^ current;
        if changes == 0 {
            return (current, events);
        }
        // Release the previous side before pressing its replacement. Keep
        // Ctrl before Alt on press and reverse that order on release.
        for down in [false, true] {
            for i in 0..keys::MODIFIERS.len() {
                let index = if down {
                    i
                } else {
                    keys::MODIFIERS.len() - 1 - i
                };
                let bit = 1 << index;
                if changes & bit == 0 || (current & bit != 0) != down {
                    continue;
                }
                let code = keys::MODIFIERS[index];
                events.push(RemoteInput::Key {
                    code: code as u8,
                    down,
                    extended: netgo_domain::input::EXTENDED_KEYS.contains(&code),
                });
            }
        }
        (current, events)
    }
    pub(super) fn modifiers(&mut self, keys: &Modifiers) {
        let (current, events) = self.modifier_events(keys);
        if !events.is_empty() && self.send_input(events) {
            self.modifiers = current;
        }
    }
    pub(super) fn key(&mut self, event: &Keystroke, down: bool) -> bool {
        let Some((code, extended)) = keys::keycode(&event.key) else {
            return false;
        };
        if !down && !self.pressed.remove(&(code, extended)) {
            return false;
        }
        if down && !self.remote_platform.supports(code) {
            return false;
        }
        let mut modifiers = event.modifiers;
        modifiers.shift |= down && keys::unshifted(&event.key).is_some();
        let (current, mut events) = self.modifier_events(&modifiers);
        let key = RemoteInput::Key {
            code: code as u8,
            down,
            extended,
        };
        if down {
            events.push(key);
        } else {
            events.insert(0, key);
        }
        if self.send_input(events) {
            self.modifiers = current;
            if down {
                self.pressed.insert((code, extended));
            }
        }
        true
    }
    pub(super) fn coordinates(&self, position: Point<Pixels>) -> Option<(u16, u16)> {
        self.viewport.map(position, self.buttons != 0)
    }

    fn send_text(&mut self, cx: &mut Context<Self>) {
        if self.pending_text.is_some() || self.switching() || self.image.is_none() {
            return;
        }
        let Some(job) = self.session.upgrade() else {
            return;
        };
        if job.state.borrow().capabilities & CAP_INPUT == 0 {
            return;
        }
        let submitted = self.text.read(cx).value().to_string();
        let id = self.text_sequence.wrapping_add(1).max(1);
        if !netgo_core::remote::input::valid_text(&submitted) {
            let limit = netgo_core::remote::input::TEXT_LIMIT;
            self.with_owner(cx, |owner, cx| {
                owner.message = format!("请发送 1 至 {limit} 字节的有效文字");
                cx.notify();
            });
            return;
        }
        let event = RemoteInput::Text {
            text: submitted.as_str().into(),
            id: Some(id),
        };
        if let Err(error) = job.input.submit(vec![event]) {
            job.report_input_error("text", error);
            return;
        }
        self.text_sequence = id;
        self.pending_text = Some(PendingText {
            id,
            submitted,
            queued: Instant::now(),
        });
        cx.notify();
    }

    pub(super) fn expire_text(&mut self, cx: &mut Context<Self>) {
        if self
            .pending_text
            .as_ref()
            .is_some_and(|t| t.queued.elapsed() >= Duration::from_secs(30))
        {
            self.pending_text = None;
            self.with_owner(cx, |owner, cx| {
                owner.message = "未收到输入结果，文字已保留。请检查远端后再重试".into();
                cx.notify();
            });
            cx.notify();
        }
    }

    fn confirm_text(
        &mut self,
        id: u64,
        success: bool,
        processed: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(pending) = self.pending_text.take_if(|t| t.id == id) else {
            return false;
        };
        if self.text.read(cx).value().as_ref() == pending.submitted.as_str() {
            let remainder = if success {
                Some(String::new())
            } else {
                processed
                    .filter(|count| *count <= pending.submitted.chars().count())
                    .map(|count| pending.submitted.chars().skip(count).collect::<String>())
            };
            if let Some(remainder) = remainder {
                self.text
                    .update(cx, |field, cx| field.set_value(remainder, window, cx));
            }
        }
        cx.notify();
        true
    }

    pub(super) fn tools(&self, caps: u32, cx: &mut Context<Self>) -> impl IntoElement {
        let pending = self.pending_text.is_some();
        h_flex()
            .gap_2()
            .p_2()
            .flex_wrap()
            .when(caps & CAP_INPUT != 0, |row| {
                row.child(Input::new(&self.text).flex_1()).child(
                    Button::new("send-text")
                        .label(if pending {
                            "等待输入结果…"
                        } else {
                            "发送文字"
                        })
                        .disabled(pending || self.switching() || self.image.is_none())
                        .on_click(cx.listener(|this, _, _, cx| this.send_text(cx))),
                )
            })
            .when(caps & CAP_CLIPBOARD != 0, |row| {
                row.child(
                    Button::new("clipboard-send")
                        .label("发送剪贴板")
                        .on_click(cx.listener(|this, _, _, cx| {
                            let text = cx.read_from_clipboard().and_then(|item| item.text());
                            this.with_owner(cx, |owner, cx| {
                                use netgo_core::remote::input::{TEXT_LIMIT, valid_text};
                                match text {
                                    Some(text) if valid_text(&text) => {
                                        owner.command(ViewerCommand::SetClipboard { text }, cx)
                                    }
                                    Some(text) if text.len() > TEXT_LIMIT => {
                                        owner.message = human("remote_clipboard_too_large")
                                    }
                                    Some(text) if !text.is_empty() => {
                                        owner.message = human("remote_clipboard_invalid")
                                    }
                                    _ => owner.message = "本机剪贴板没有可发送的文字".into(),
                                }
                                cx.notify();
                            });
                        })),
                )
                .child(
                    Button::new("clipboard-receive")
                        .label("获取剪贴板")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.with_owner(cx, |owner, cx| {
                                owner.command(ViewerCommand::GetClipboard {}, cx)
                            });
                        })),
                )
            })
    }
}

impl Workspace {
    pub(in crate::ui) fn confirm_text(&self, event: &Value, cx: &mut Context<Self>) -> bool {
        let (Some(id), Some((handle, view))) = (event["id"].as_u64(), &self.viewer_window) else {
            return false;
        };
        let success = event["error"].is_null();
        let processed = event["processed"]
            .as_u64()
            .and_then(|n| usize::try_from(n).ok());
        handle
            .update(cx, |_, window, cx| {
                view.update(cx, |viewer, cx| {
                    viewer.confirm_text(id, success, processed, window, cx)
                })
                .unwrap_or(false)
            })
            .unwrap_or(false)
    }
}

#[cfg(test)]
mod scroll_tests {
    use super::ScrollAccumulator;

    #[test]
    fn wheel_direction_and_default_line_step_match_the_host() {
        let mut scroll = ScrollAccumulator::default();
        assert_eq!(scroll.take(40., false), 120);
        assert_eq!(scroll.take(-40., false), -120);
        assert_eq!(scroll.take(-40., true), 120);
        assert_eq!(scroll.take(40., true), -120);
    }

    #[test]
    fn small_scrolls_accumulate_independently_and_overshoot_is_discarded() {
        let mut scroll = ScrollAccumulator::default();
        assert_eq!(scroll.take(0.125, false), 0);
        assert_eq!(scroll.take(-0.125, true), 0);
        assert_eq!(scroll.take(0.125, false), 0);
        assert_eq!(scroll.take(0.125, false), 1);
        assert_eq!(scroll.take(-0.25, true), 1);
        assert_eq!(scroll.take(-10000., true), 1200);
        assert_eq!(scroll.take(0., true), 0);
        assert_eq!(scroll.take(f32::NAN, false), 0);
        assert_eq!(scroll.take(0., false), 0);
    }
}
