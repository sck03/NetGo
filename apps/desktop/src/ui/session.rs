//! A viewer owns its input focus and render resources. The workspace owns the job,
//! so closing this window never terminates a concurrent local share.
mod input;
mod keys;
mod settings;
use super::*;
use std::sync::Weak;
use std::time::{Duration, Instant};

pub(super) struct SessionWindow {
    owner: WeakEntity<Workspace>,
    session: Weak<crate::runtime::Context>,
    text: Entity<InputState>,
    text_sequence: u64,
    pending_text: Option<input::PendingText>,
    focus: FocusHandle,
    modifiers: u32,
    buttons: u8,
    pointer: Option<(u32, u32)>,
    drawer: bool,
    controls: bool,
    toolbar: bool,
    activity: Instant,
    viewport: Arc<Mutex<Bounds<Pixels>>>,
    image: Option<Arc<RenderImage>>,
    frame_size: (u32, u32),
}

impl Workspace {
    pub(super) fn raise_view(&self, cx: &mut Context<Self>) {
        if let Some((handle, _)) = &self.viewer_window {
            let _ = handle.update(cx, |_, window, _| window.activate_window());
        }
    }

    pub(super) fn open_session(&self, cx: &mut Context<Self>) {
        let Some(job) = &self.viewer else { return };
        let session = Arc::downgrade(&job.context);
        let bound = session.clone();
        let owner = cx.weak_entity();
        let preferred = size(px(1180.), px(760.));
        let initial = cx
            .primary_display()
            .map(|d| d.visible_bounds().size)
            .map_or(preferred, |s| {
                size(
                    preferred.width.min(s.width - px(48.)),
                    preferred.height.min(s.height - px(64.)),
                )
            });
        let task = gpui_kit::open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::centered(None, initial, cx)),
                window_min_size: Some(size(px(720.), px(460.))),
                ..window_options()
            },
            cx,
            move |window, cx| cx.new(|cx| SessionWindow::new(owner, bound, window, cx)),
        );
        cx.spawn(async move |this, cx| {
            let opened = task.await;
            let _ = this.update(cx, |this, cx| {
                if !this.matches_session(&session) {
                    return;
                }
                match opened {
                    Ok((handle, view)) => this.viewer_window = Some((handle, view.downgrade())),
                    Err(_) => {
                        if let Some(job) = &this.viewer {
                            job.stop();
                        }
                        this.message = "无法打开远程桌面窗口".into();
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn matches_session(&self, session: &Weak<crate::runtime::Context>) -> bool {
        self.viewer
            .as_ref()
            .is_some_and(|job| std::ptr::eq(Arc::as_ptr(&job.context), session.as_ptr()))
    }
}

impl SessionWindow {
    fn new(
        owner: WeakEntity<Workspace>,
        session: Weak<crate::runtime::Context>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        window.set_window_title(caption::VIEWER_TITLE);
        let focus = cx.focus_handle();
        let text = cx.new(|cx| InputState::new(window, cx).placeholder("向远程电脑输入文字"));
        if let Some(workspace) = owner.upgrade() {
            cx.observe(&workspace, |_, _, cx| cx.notify()).detach();
        }
        if let Some(job) = session.upgrade() {
            let mut frames = job.frames.subscribe();
            cx.spawn(async move |this, cx| {
                while frames.changed().await.is_ok() {
                    if this.update(cx, |_, cx| cx.notify()).is_err() {
                        break;
                    }
                }
            })
            .detach();
        }
        cx.on_blur(&focus, window, |this, _, _| this.release())
            .detach();
        cx.observe_window_activation(window, |this, window, _| {
            if !window.is_window_active() {
                this.release();
            }
        })
        .detach();
        let weak = cx.weak_entity();
        window.on_window_should_close(cx, move |_, cx| {
            let _ = weak.update(cx, |this, cx| this.stop(cx));
            true
        });
        window.focus(&focus, cx);
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                if this
                    .update(cx, |this, cx| {
                        this.expire_text(cx);
                        if this.toolbar
                            && !this.drawer
                            && !this.controls
                            && this.activity.elapsed() >= Duration::from_secs(3)
                        {
                            this.toolbar = false;
                            cx.notify();
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        Self {
            owner,
            session,
            text,
            text_sequence: 0,
            pending_text: None,
            focus,
            modifiers: 0,
            drawer: false,
            controls: false,
            buttons: 0,
            pointer: None,
            toolbar: true,
            activity: Instant::now(),
            viewport: Arc::new(Mutex::default()),
            image: None,
            frame_size: (0, 0),
        }
    }
    fn with_owner(
        &self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut Workspace, &mut Context<Workspace>),
    ) {
        let _ = self.owner.update(cx, |owner, cx| {
            if owner.matches_session(&self.session) {
                f(owner, cx);
            }
        });
    }
    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.stop(cx);
        window.remove_window();
    }
    fn stop(&mut self, cx: &mut Context<Self>) {
        self.release();
        self.with_owner(cx, |owner, _| {
            if let Some(job) = &owner.viewer {
                job.stop();
            }
        });
    }
    fn toggle_drawer(&mut self, cx: &mut Context<Self>) {
        self.release();
        self.drawer = !self.drawer;
        self.activity = Instant::now();
        self.toolbar = true;
        cx.notify();
    }
    fn button_up(&mut self, code: u8) {
        if self.buttons & (1 << code) != 0 {
            self.buttons &= !(1 << code);
            self.send_input(json!({"type":"button","button":code,"down":false}));
        }
    }
    fn fullscreen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.release();
        self.toolbar = true;
        self.activity = Instant::now();
        window.focus(&self.focus, cx);
        window.toggle_fullscreen();
        cx.notify();
    }
    fn screen(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let capture_bounds = self.viewport.clone();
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
            .when_some(self.image.clone(), |view, image| {
                view.child(img(image).size_full().object_fit(ObjectFit::Contain))
            })
            .child(
                canvas(
                    move |bounds, _, _| {
                        if let Ok(mut saved) = capture_bounds.lock() {
                            *saved = bounds;
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            );
        for (button, code) in [
            (MouseButton::Left, 1),
            (MouseButton::Right, 2),
            (MouseButton::Middle, 3),
        ] {
            screen = screen
                .on_mouse_down(
                    button,
                    cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                        if let Some((x, y)) = this.coordinates(event.position) {
                            window.focus(&this.focus, cx);
                            this.pointer = Some((x, y));
                            this.buttons |= 1 << code;
                            this.send_input(json!([{"type":"move","x":x,"y":y},
                                {"type":"button","button":code,"down":true}]));
                            cx.stop_propagation();
                        }
                    }),
                )
                .on_mouse_up(
                    button,
                    cx.listener(move |this, _, _, _| this.button_up(code)),
                )
                .on_mouse_up_out(
                    button,
                    cx.listener(move |this, _, _, _| this.button_up(code)),
                );
        }
        screen
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, _| {
                let position = this.coordinates(event.position);
                if position == this.pointer {
                    return;
                }
                this.pointer = position;
                if let Some((x, y)) = position {
                    this.send_input(json!({"type":"move","x":x,"y":y}));
                }
            }))
            .on_scroll(cx.listener(|this, event: &ScrollEvent, _, cx| {
                if this.coordinates(event.position).is_none() {
                    return;
                }
                let delta = event.delta.pixel_delta(px(40.));
                for (distance, horizontal) in [(delta.y, false), (delta.x, true)] {
                    let amount: f32 = distance.into();
                    let delta = (-amount * 3.).round().clamp(-1200., 1200.) as i32;
                    if delta != 0 {
                        this.send_input(
                            json!({"type":"wheel","delta":delta,"horizontal":horizontal}),
                        );
                    }
                }
                cx.stop_propagation();
            }))
            .on_modifiers_changed(cx.listener(|this, event: &ModifiersChangedEvent, _, _| {
                this.modifiers(&event.modifiers)
            }))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                if !local_key(&event.keystroke) {
                    this.key(&event.keystroke, true);
                    cx.stop_propagation();
                }
            }))
            .on_key_up(cx.listener(|this, event: &KeyUpEvent, _, cx| {
                if !local_key(&event.keystroke) {
                    this.key(&event.keystroke, false);
                    cx.stop_propagation();
                }
            }))
    }
}

fn local_key(event: &Keystroke) -> bool {
    event.key == "f11"
        || event.key == "f4" && event.modifiers.alt
        || event.key == "w" && event.modifiers.platform
        || event.modifiers.control
            && event.modifiers.shift
            && matches!(event.key.as_str(), "escape" | "t")
}

impl Render for SessionWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(entity) = self
            .owner
            .upgrade()
            .filter(|owner| owner.read(cx).matches_session(&self.session))
        else {
            window.remove_window();
            return div().into_any_element();
        };
        let owner = entity.read(cx);
        let state = &owner.viewer_state;
        if let Some(frame) = self.session.upgrade().and_then(|job| job.frames.take())
            && let Some(image) = image::RgbaImage::from_raw(frame.width, frame.height, frame.bytes)
        {
            let next = Arc::new(RenderImage::new([image::Frame::new(image)]));
            if let Some(old) = self.image.replace(next) {
                let _ = window.drop_image(old);
            }
            self.frame_size = (frame.width, frame.height);
        }
        let caps = state.capabilities;
        let (bg, surface, _, fg, muted) = owner.colors();
        let status = if caps & CAP_VIEW != 0 {
            format!("{} · {}", human(&state.status), devices::access_label(caps))
        } else if state.status.is_empty() {
            "发起连接…".into()
        } else {
            human(&state.status)
        };
        let stats = owner.stats.clone();
        let message = owner.message.clone();
        let visible = self.toolbar
            || !window.is_fullscreen()
            || self.drawer
            || self.controls
            || !self.focus.is_focused(window)
            || self.image.is_none();
        let drawer = (self.drawer && caps & (CAP_UPLOAD | CAP_DOWNLOAD) != 0)
            .then(|| entity.update(cx, |owner, cx| owner.transfers(cx).into_any_element()));
        // Fullscreen controls are painted over the picture, never inserted
        // into its layout. Revealing them must not rescale the live frame or
        // move the remote pointer underneath a stationary local mouse.
        let fullscreen = window.is_fullscreen();
        let mut top = (visible || !message.is_empty()).then(|| {
            v_flex()
                .w_full()
                .occlude()
                .bg(rgb(surface))
                .when(fullscreen, |bar| bar.absolute().top_0().left_0())
                .when(visible, |v| {
                    v.child(
                        h_flex()
                            .p_2()
                            .gap_2()
                            .bg(rgb(surface))
                            .flex_wrap()
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .child(div().truncate().child(status))
                                    .child(div().text_xs().text_color(rgb(muted)).child(stats)),
                            )
                            .when(caps & CAP_VIEW != 0, |bar| {
                                bar.child(
                                    Button::new("controls")
                                        .label(if self.controls {
                                            "收起控制"
                                        } else {
                                            "控制工具"
                                        })
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.release();
                                            this.controls = !this.controls;
                                            this.activity = Instant::now();
                                            cx.notify();
                                        })),
                                )
                            })
                            .when(caps & (CAP_UPLOAD | CAP_DOWNLOAD) != 0, |bar| {
                                bar.child(
                                    Button::new("drawer")
                                        .label(if self.drawer {
                                            "收起传输"
                                        } else {
                                            "文件传输"
                                        })
                                        .on_click(
                                            cx.listener(|this, _, _, cx| this.toggle_drawer(cx)),
                                        ),
                                )
                            })
                            .child(
                                Button::new("fullscreen")
                                    .label(if window.is_fullscreen() {
                                        "退出全屏"
                                    } else {
                                        "全屏 F11"
                                    })
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.fullscreen(window, cx)
                                    })),
                            )
                            .when(caps & CAP_INPUT != 0, |bar| {
                                bar.child(Button::new("release").label("释放按键").on_click(
                                    cx.listener(|this, _, window, cx| {
                                        this.release();
                                        window.focus(&this.focus, cx);
                                    }),
                                ))
                            })
                            .child(
                                Button::new("end")
                                    .danger()
                                    .label("结束会话")
                                    .on_click(cx.listener(|this, _, _, cx| this.stop(cx))),
                            ),
                    )
                })
                .when(!message.is_empty(), |v| {
                    v.child(
                        h_flex()
                            .px_3()
                            .child(div().flex_1().text_sm().child(message))
                            .child(Button::new("hide-tip").ghost().label("关闭提示").on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.with_owner(cx, |owner, cx| {
                                        owner.message.clear();
                                        cx.notify();
                                    })
                                }),
                            )),
                    )
                })
        });
        v_flex()
            .relative()
            .size_full()
            .key_context("Viewer")
            .bg(rgb(bg))
            .text_color(rgb(fg))
            .children(caption::bar(
                window,
                caption::VIEWER_TITLE,
                surface,
                cx.listener(|this, _, window, cx| this.close(window, cx)),
            ))
            .on_action(cx.listener(|this, _: &Fullscreen, window, cx| this.fullscreen(window, cx)))
            .on_action(cx.listener(|this, _: &CloseViewer, window, cx| this.close(window, cx)))
            .on_action(cx.listener(|this, _: &ReleaseKeys, _, _| this.release()))
            .on_action(cx.listener(|this, _: &ShowTransfers, _, cx| this.toggle_drawer(cx)))
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                if this.toolbar || event.position.y < px(24.) {
                    this.activity = Instant::now();
                    if !this.toolbar {
                        this.toolbar = true;
                        cx.notify();
                    }
                }
            }))
            .when(!fullscreen, |v| v.children(top.take()))
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .child(self.screen(cx))
                    .when_some(drawer, |row, body| {
                        row.child(
                            div()
                                .id("transfer-drawer")
                                .w(px(358.))
                                .h_full()
                                .p_3()
                                .overflow_y_scroll()
                                .child(body),
                        )
                    }),
            )
            .children(top)
            .when(self.controls && visible && caps & CAP_VIEW != 0, |v| {
                v.child(
                    div()
                        .w_full()
                        .bg(rgb(surface))
                        .occlude()
                        .when(fullscreen, |bar| bar.absolute().bottom_0().left_0())
                        .child(
                            v_flex()
                                .gap_2()
                                .child(self.picture_settings(cx))
                                .when(caps & (CAP_INPUT | CAP_CLIPBOARD) != 0, |v| {
                                    v.child(self.tools(caps, cx))
                                }),
                        ),
                )
            })
            .into_any_element()
    }
}
