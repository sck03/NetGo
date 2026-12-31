//! Translate events only while this viewer owns the current, painted picture.
//! A release outside the viewport still belongs to the press that started here.
use super::*;

impl SessionWindow {
    fn button_up(&mut self, code: u8, position: Point<Pixels>) {
        if self.buttons & (1 << code) == 0 {
            return;
        }
        let target = self.coordinates(position);
        self.buttons &= !(1 << code);
        let up = RemoteInput::Button {
            button: code,
            down: false,
        };
        if let Some((x, y)) = target {
            if self.send_input(vec![RemoteInput::Move { x, y }, up]) {
                self.pointer = target;
            }
        } else {
            self.send_input(vec![up]);
        }
    }
    fn can_interact(&self, window: &Window) -> bool {
        window.is_window_active()
            && self.image.is_some()
            && !self.controls
            && !self.drawer
            && !self.confirming_end
            && self.session.upgrade().is_some_and(|job| {
                let state = job.state.borrow();
                !state.finished && state.capabilities & CAP_INPUT != 0 && !job.frames.switching()
            })
    }

    pub(super) fn can_type(&self, window: &Window) -> bool {
        self.focus.is_focused(window) && self.can_interact(window)
    }

    pub(super) fn screen(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        if self.local_ime && self.can_type(window) {
            let viewer = cx.weak_entity();
            self.ime
                .get_or_insert_with(|| cx.new(|_| ime::Composition::new(viewer)));
        } else {
            self.ime = None;
        }
        let ime = self.ime.clone().map(|input| (self.focus.clone(), input));
        let mut screen = div()
            .id("viewport")
            .relative()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .size_full()
            .bg(rgb(0x0d1117))
            .overflow_hidden()
            .track_focus(&self.focus)
            .when(self.can_type(window), |v| v.key_context("RemotePicture"))
            .when_some(self.image.clone(), |view, image| {
                view.child(self.viewport.video(image, ime))
            });
        for (button, code) in [
            (MouseButton::Left, 1),
            (MouseButton::Right, 2),
            (MouseButton::Middle, 3),
        ] {
            screen = screen
                .on_mouse_down(
                    button,
                    cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                        if this.can_interact(window)
                            && let Some((x, y)) = this.coordinates(event.position)
                        {
                            window.focus(&this.focus, cx);
                            let (modifiers, mut group) = this.modifier_events(&event.modifiers);
                            group.push(RemoteInput::Move { x, y });
                            group.push(RemoteInput::Button {
                                button: code,
                                down: true,
                            });
                            if this.send_input(group) {
                                this.modifiers = modifiers;
                                this.pointer = Some((x, y));
                                this.buttons |= 1 << code;
                            }
                            cx.notify();
                            cx.stop_propagation();
                        }
                    }),
                )
                .on_mouse_up(
                    button,
                    cx.listener(move |this, event: &MouseUpEvent, _, _| {
                        this.button_up(code, event.position)
                    }),
                )
                .on_mouse_up_out(
                    button,
                    cx.listener(move |this, event: &MouseUpEvent, _, _| {
                        this.button_up(code, event.position)
                    }),
                );
        }
        screen
            .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, window, _| {
                if !this.can_type(window) {
                    return;
                }
                let position = this.coordinates(event.position);
                if position == this.pointer {
                    return;
                }
                if let Some((x, y)) = position {
                    if this.send_input(vec![RemoteInput::Move { x, y }]) {
                        this.pointer = position;
                    }
                } else {
                    this.pointer = None;
                }
            }))
            .on_scroll(cx.listener(move |this, event: &ScrollEvent, window, cx| {
                if !this.can_type(window) {
                    return;
                }
                let Some((x, y)) = this.coordinates(event.position) else {
                    return;
                };
                // GPUI reports system lines, not wheel notches. Three lines are
                // one ordinary notch; touchpads already report logical pixels.
                let delta = event.delta.pixel_delta(px(40. / 3.));
                let (modifiers, mut group) = this.modifier_events(&event.modifiers);
                group.push(RemoteInput::Move { x, y });
                let before_axes = group.len();
                for (distance, horizontal) in [(delta.y, false), (delta.x, true)] {
                    let amount: f32 = distance.into();
                    let delta = this.scroll.take(amount, horizontal);
                    if delta != 0 {
                        group.push(RemoteInput::Wheel { delta, horizontal });
                    }
                }
                if group.len() > before_axes && this.send_input(group) {
                    this.modifiers = modifiers;
                    this.pointer = Some((x, y));
                }
                cx.stop_propagation();
            }))
            .on_modifiers_changed(cx.listener(
                move |this, event: &ModifiersChangedEvent, window, _| {
                    if this.can_type(window) && (!this.local_ime || this.modifiers != 0) {
                        this.modifiers(&event.modifiers);
                    }
                },
            ))
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                if !this.can_type(window) || local_key(&event.keystroke) {
                    return;
                }
                if let Some(ime) = &this.ime
                    && ime::handles(event, ime.read(cx).composing())
                {
                    return;
                }
                if this.key(&event.keystroke, true) {
                    cx.stop_propagation();
                }
            }))
            .on_key_up(cx.listener(move |this, event: &KeyUpEvent, _, cx| {
                // Modifiers may differ from key-down. Only ownership decides where the up goes.
                if this.key(&event.keystroke, false) {
                    cx.stop_propagation();
                }
            }))
    }
}

fn local_key(event: &Keystroke) -> bool {
    let m = event.modifiers;
    let plain = !m.control && !m.alt && !m.platform && !m.shift;
    let close = !m.control
        && !m.shift
        && match event.key.as_str() {
            "f4" => m.alt && !m.platform,
            "w" => m.platform && !m.alt,
            _ => false,
        };
    plain && event.key == "f11"
        || close
        || m.control && m.alt && m.shift && !m.platform && matches!(event.key.as_str(), "z" | "t")
}
