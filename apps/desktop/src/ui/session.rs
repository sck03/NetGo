//! A viewer owns its input focus and render resources. The workspace owns the job,
//! so closing this window never terminates a concurrent local share.
mod controls;
mod input;
mod keys;
mod settings;
mod shortcuts;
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
    pressed: std::collections::BTreeSet<(u32, bool)>,
    buttons: u8,
    pointer: Option<(u32, u32)>,
    scroll: input::ScrollAccumulator,
    drawer: bool,
    controls: bool,
    control_tab: controls::ControlTab,
    remote_platform: controls::RemotePlatform,
    confirming_end: bool,
    toolbar: bool,
    activity: Instant,
    viewport: Arc<Mutex<Bounds<Pixels>>>,
    image: Option<Arc<RenderImage>>,
    frame_size: (u32, u32),
    frame_task: Option<Task<()>>,
    #[cfg(all(test, windows))]
    pub(super) rendered_frames: u64,
}

impl Workspace {
    pub(super) fn raise_view(&self, cx: &mut Context<Self>) {
        if let Some((handle, _)) = &self.viewer_window {
            let _ = handle.update(cx, |_, window, _| window.activate_window());
        }
    }

    pub(super) fn open_session(&mut self, cx: &mut Context<Self>) {
        let Some(job) = &self.viewer else { return };
        let session = Arc::downgrade(&job.context);
        let platform = controls::RemotePlatform::from_name(self.viewer_platform());
        if let Some((handle, view)) = self.viewer_window.clone() {
            let next = session.clone();
            if handle
                .update(cx, |_, window, cx| {
                    let bound = view
                        .update(cx, |view, cx| view.bind(next, platform, window, cx))
                        .is_ok();
                    if bound {
                        window.activate_window();
                    }
                    bound
                })
                .unwrap_or(false)
            {
                return;
            }
            self.viewer_window = None;
        }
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
            move |window, cx| cx.new(|cx| SessionWindow::new(owner, bound, platform, window, cx)),
        );
        cx.spawn(async move |this, cx| {
            let opened = task.await;
            let _ = this.update(cx, |this, cx| {
                if !this.matches_session(&session) {
                    if let Ok((handle, _)) = opened {
                        let _ = handle.update(cx, |_, window, _| window.remove_window());
                    }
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
        Weak::ptr_eq(&self.view.context, session)
    }
}

impl SessionWindow {
    fn new(
        owner: WeakEntity<Workspace>,
        session: Weak<crate::runtime::Context>,
        platform: controls::RemotePlatform,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        window.set_window_title(caption::VIEWER_TITLE);
        let focus = cx.focus_handle();
        let text = cx.new(|cx| InputState::new(window, cx).placeholder("向远程电脑输入文字"));
        if let Some(workspace) = owner.upgrade() {
            cx.observe(&workspace, |_, _, cx| cx.notify()).detach();
        }
        cx.on_blur(&focus, window, |this, _, cx| {
            this.release();
            cx.notify();
        })
        .detach();
        cx.observe_window_activation(window, |this, window, cx| {
            if !window.is_window_active() {
                this.release();
            }
            cx.notify();
        })
        .detach();
        let weak = cx.weak_entity();
        window.on_window_should_close(cx, move |_, cx| {
            let _ = weak.update(cx, |this, cx| this.dismiss(cx));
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
        let mut this = Self {
            owner,
            session: Weak::new(),
            text,
            text_sequence: 0,
            pending_text: None,
            focus,
            modifiers: 0,
            pressed: Default::default(),
            drawer: false,
            controls: false,
            control_tab: controls::ControlTab::Picture,
            remote_platform: controls::RemotePlatform::Windows,
            confirming_end: false,
            buttons: 0,
            pointer: None,
            scroll: input::ScrollAccumulator::default(),
            toolbar: true,
            activity: Instant::now(),
            viewport: Arc::new(Mutex::default()),
            image: None,
            frame_size: (0, 0),
            frame_task: None,
            #[cfg(all(test, windows))]
            rendered_frames: 0,
        };
        this.bind(session, platform, window, cx);
        this
    }
    fn bind(
        &mut self,
        session: Weak<crate::runtime::Context>,
        platform: controls::RemotePlatform,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.release();
        self.frame_task = None;
        if let Some(image) = self.image.take() {
            let _ = window.drop_image(image);
        }
        self.frame_size = (0, 0);
        self.session = session.clone();
        self.pending_text = None;
        self.text
            .update(cx, |field, cx| field.set_value("", window, cx));
        self.controls = false;
        self.drawer = false;
        self.confirming_end = false;
        self.toolbar = true;
        self.activity = Instant::now();
        self.remote_platform = platform;
        if let Some(job) = session.upgrade() {
            let mut frames = job.frames.subscribe();
            self.frame_task = Some(cx.spawn(async move |this, cx| {
                while frames.changed().await.is_ok() {
                    let current = this
                        .update(cx, |this, cx| {
                            if !Weak::ptr_eq(&this.session, &session) {
                                return false;
                            }
                            cx.notify();
                            true
                        })
                        .unwrap_or(false);
                    if !current {
                        break;
                    }
                }
            }));
        }
        window.focus(&self.focus, cx);
        cx.notify();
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
        self.dismiss(cx);
        window.remove_window();
    }
    fn dismiss(&mut self, cx: &mut Context<Self>) {
        self.release();
        self.with_owner(cx, |owner, cx| {
            owner.dismiss_view();
            cx.notify();
        });
    }
    fn stop(&mut self, cx: &mut Context<Self>) {
        self.release();
        self.with_owner(cx, |owner, _| {
            if let Some(job) = &owner.viewer {
                job.stop();
            }
        });
    }
    fn reconnect(&self, cx: &mut Context<Self>) {
        let owner = self.owner.clone();
        let expected = self.session.clone();
        // Rebinding this window must happen after its input callback releases
        // the SessionWindow entity borrow.
        cx.spawn(async move |_, cx| {
            let _ = owner.update(cx, |owner, cx| {
                if owner.matches_session(&expected) {
                    owner.reconnect_view(cx);
                }
            });
        })
        .detach();
    }
    fn toggle_drawer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.release();
        let permitted = self.session.upgrade().is_some_and(|job| {
            let state = job.state.borrow();
            !state.finished && state.capabilities & (CAP_UPLOAD | CAP_DOWNLOAD) != 0
        });
        self.drawer = permitted && !self.drawer;
        self.controls = false;
        self.activity = Instant::now();
        self.toolbar = true;
        if !self.drawer {
            window.focus(&self.focus, cx);
        }
        cx.notify();
    }
    fn toggle_controls(
        &mut self,
        tab: controls::ControlTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.release();
        self.controls = !self.controls || self.control_tab != tab;
        self.control_tab = tab;
        self.drawer = false;
        self.toolbar = true;
        self.activity = Instant::now();
        if !self.controls {
            window.focus(&self.focus, cx);
        }
        cx.notify();
    }
    fn close_tools(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.release();
        self.controls = false;
        self.drawer = false;
        self.toolbar = true;
        self.activity = Instant::now();
        window.focus(&self.focus, cx);
        cx.notify();
    }
    fn switching(&self) -> bool {
        self.session
            .upgrade()
            .is_some_and(|job| job.frames.switching())
    }
    fn button_up(&mut self, code: u8, position: Point<Pixels>) {
        if self.buttons & (1 << code) == 0 {
            return;
        }
        let target = self.coordinates(position);
        self.buttons &= !(1 << code);
        let up = json!({"type":"button","button":code,"down":false});
        if let Some((x, y)) = target {
            self.pointer = target;
            self.send_input(json!([{"type":"move","x":x,"y":y},up]));
        } else {
            self.send_input(up);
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
        let interactive = self.image.is_some()
            && !self.switching()
            && !self.controls
            && !self.drawer
            && !self.confirming_end
            && self.session.upgrade().is_some_and(|job| {
                let state = job.state.borrow();
                !state.finished && state.capabilities & CAP_INPUT != 0
            });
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
                        if interactive && let Some((x, y)) = this.coordinates(event.position) {
                            window.focus(&this.focus, cx);
                            let (modifiers, mut group) = this.modifier_events(&event.modifiers);
                            group.push(json!({"type":"move","x":x,"y":y}));
                            group.push(json!({"type":"button","button":code,"down":true}));
                            if this.send_input(group.into()) {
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
            .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, _| {
                if !interactive {
                    return;
                }
                let position = this.coordinates(event.position);
                if position == this.pointer {
                    return;
                }
                this.pointer = position;
                if let Some((x, y)) = position {
                    this.send_input(json!({"type":"move","x":x,"y":y}));
                }
            }))
            .on_scroll(cx.listener(move |this, event: &ScrollEvent, _, cx| {
                if !interactive {
                    return;
                }
                let Some((x, y)) = this.coordinates(event.position) else {
                    return;
                };
                // GPUI reports system lines, not wheel notches. Three lines are
                // one ordinary notch; touchpads already report logical pixels.
                let delta = event.delta.pixel_delta(px(40. / 3.));
                let (modifiers, mut group) = this.modifier_events(&event.modifiers);
                group.push(json!({"type":"move","x":x,"y":y}));
                let before_axes = group.len();
                for (distance, horizontal) in [(delta.y, false), (delta.x, true)] {
                    let amount: f32 = distance.into();
                    let delta = this.scroll.take(amount, horizontal);
                    if delta != 0 {
                        group.push(json!({"type":"wheel","delta":delta,"horizontal":horizontal}));
                    }
                }
                if group.len() > before_axes && this.send_input(group.into()) {
                    this.modifiers = modifiers;
                    this.pointer = Some((x, y));
                }
                cx.stop_propagation();
            }))
            .on_modifiers_changed(
                cx.listener(move |this, event: &ModifiersChangedEvent, _, _| {
                    if interactive {
                        this.modifiers(&event.modifiers);
                    }
                }),
            )
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                if interactive && !local_key(&event.keystroke) && this.key(&event.keystroke, true) {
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

impl Render for SessionWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        use crate::runtime::SoundState;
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
        let ended = state.finished;
        if ended {
            self.controls = false;
            self.drawer = false;
            self.confirming_end = false;
            self.frame_task = None;
            self.pending_text = None;
            self.frame_size = (0, 0);
            if let Some(image) = self.image.take() {
                let _ = window.drop_image(image);
            }
        }
        if !ended
            && let Some(frame) = self.session.upgrade().and_then(|job| job.frames.take())
            && let Some(image) = image::RgbaImage::from_raw(frame.width, frame.height, frame.bytes)
        {
            let next = Arc::new(RenderImage::new([image::Frame::new(image)]));
            if let Some(old) = self.image.replace(next) {
                let _ = window.drop_image(old);
            }
            self.frame_size = (frame.width, frame.height);
            #[cfg(all(test, windows))]
            {
                self.rendered_frames += 1;
            }
        }
        let caps = state.capabilities;
        if caps & CAP_INPUT == 0
            && (self.modifiers != 0 || !self.pressed.is_empty() || self.buttons != 0)
        {
            self.release();
        }
        let (bg, surface, _, fg, muted) = owner.colors();
        let input_error = if caps & CAP_INPUT != 0 {
            state.input_error.clone()
        } else {
            String::new()
        };
        let input_status = if caps & CAP_INPUT == 0 {
            "仅观看"
        } else if self.switching() {
            "正在切换屏幕 · 收到新画面后恢复操控"
        } else if self.confirming_end {
            "操控已暂停 · 等待结束确认"
        } else if self.controls || self.drawer {
            "操控已暂停 · 收起工具后继续"
        } else if !window.is_window_active() {
            "操控已暂停 · 窗口未激活"
        } else if !input_error.is_empty() {
            "输入未生效 · 请查看下方提示"
        } else if !self.focus.is_focused(window) {
            "键鼠已授权 · 点击画面开始操控"
        } else if self.image.is_none() {
            "键鼠已授权 · 等待远程画面"
        } else {
            "键鼠已授权"
        };
        let status = if caps & CAP_VIEW != 0 {
            format!("{} · {}", human(&state.status), input_status)
        } else if state.status.is_empty() {
            "发起连接…".into()
        } else {
            human(&state.status)
        };
        let sound = state.sound;
        let sound_failed = caps & CAP_AUDIO != 0 && sound == SoundState::Unavailable;
        let stats = if sound_failed {
            "本机音频设备不可用，请检查输出设备".to_owned()
        } else {
            owner.view.stats.clone()
        };
        let message = owner.message.clone();
        let wide = window.viewport_size().width >= px(1060.);
        let compact = window.viewport_size().width < px(870.);
        let input_ready = self.image.is_some() && !self.switching() && !self.confirming_end;
        let reason = owner.view.reason.clone();
        let can_reconnect = owner.can_reconnect_view();
        if self.drawer && caps & (CAP_UPLOAD | CAP_DOWNLOAD) == 0
            || self.controls && caps & CAP_VIEW == 0
        {
            self.release();
            self.drawer &= caps & (CAP_UPLOAD | CAP_DOWNLOAD) != 0;
            self.controls &= caps & CAP_VIEW != 0;
            window.focus(&self.focus, cx);
        }
        let fullscreen = window.is_fullscreen();
        let visible = self.toolbar
            || !fullscreen
            || sound_failed
            || self.drawer
            || self.controls
            || !input_error.is_empty()
            || !self.focus.is_focused(window)
            || self.image.is_none();
        let drawer = (self.drawer && caps & (CAP_UPLOAD | CAP_DOWNLOAD) != 0)
            .then(|| entity.update(cx, |owner, cx| owner.transfers(cx).into_any_element()));
        // Reserve the fixed toolbar height in a window. Transient notices and
        // fullscreen tools must never move the picture under the pointer.
        let toolbar_height = px(58.);
        let top =
            (!ended && (visible || !message.is_empty() || !input_error.is_empty())).then(|| {
                v_flex()
                    .w_full()
                    .occlude()
                    .bg(rgb(surface))
                    .absolute()
                    .top_0()
                    .left_0()
                    .when(visible, |v| {
                        v.child(
                            h_flex()
                                .h(toolbar_height)
                                .p_2()
                                .gap_2()
                                .bg(rgb(surface))
                                .child(
                                    v_flex()
                                        .flex_1()
                                        .min_w_0()
                                        .child(div().truncate().child(status))
                                        .child(
                                            div()
                                                .truncate()
                                                .text_xs()
                                                .text_color(rgb(muted))
                                                .child(stats),
                                        ),
                                )
                                .when(
                                    wide && caps & CAP_INPUT != 0 && !self.controls && !self.drawer,
                                    |bar| {
                                        bar.children(
                                            self.remote_platform
                                                .quick_actions()
                                                .iter()
                                                .enumerate()
                                                .map(|(index, &(label, codes))| {
                                                    Button::new(("quick", index))
                                                        .label(
                                                            label
                                                                .split_once(" · ")
                                                                .map_or(label, |(short, _)| short),
                                                        )
                                                        .disabled(!input_ready)
                                                        .on_click(cx.listener(
                                                            move |this, _, window, cx| {
                                                                this.shortcut(codes);
                                                                window.focus(&this.focus, cx);
                                                            },
                                                        ))
                                                }),
                                        )
                                    },
                                )
                                .when(caps & CAP_VIEW != 0, |bar| {
                                    bar.child(
                                        Button::new("control-center")
                                            .label(if compact { "控制" } else { "控制中心" })
                                            .when(self.controls, |button| button.primary())
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.toggle_controls(this.control_tab, window, cx)
                                            })),
                                    )
                                })
                                .when(caps & CAP_AUDIO != 0, |bar| {
                                    bar.child(
                                        Button::new("sound")
                                            .label(match sound {
                                                SoundState::On => "静音",
                                                SoundState::Muted => "开启声音",
                                                SoundState::Unavailable => "重试声音",
                                            })
                                            .on_click(cx.listener(|this, _, _, _| {
                                                if let Some(session) = this.session.upgrade() {
                                                    session.toggle_audio();
                                                }
                                            })),
                                    )
                                })
                                .when(
                                    caps & CAP_INPUT != 0
                                        && (self.controls
                                            || self.drawer
                                            || !self.focus.is_focused(window)),
                                    |bar| {
                                        bar.child(
                                            Button::new("resume-input")
                                                .primary()
                                                .label(if compact {
                                                    "继续"
                                                } else {
                                                    "恢复操控"
                                                })
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.close_tools(window, cx)
                                                })),
                                        )
                                    },
                                )
                                .when(caps & (CAP_UPLOAD | CAP_DOWNLOAD) != 0, |bar| {
                                    bar.child(
                                        Button::new("drawer")
                                            .when(self.drawer, |button| button.primary())
                                            .label(if compact {
                                                if self.drawer { "收起" } else { "文件" }
                                            } else if self.drawer {
                                                "收起传输"
                                            } else {
                                                "文件传输"
                                            })
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.toggle_drawer(window, cx)
                                            })),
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
                                    bar.child(
                                        Button::new("release")
                                            .label(if compact { "松键" } else { "释放按键" })
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.release();
                                                window.focus(&this.focus, cx);
                                            })),
                                    )
                                })
                                .child(
                                    Button::new("end")
                                        .danger()
                                        .label(if compact { "结束" } else { "结束会话" })
                                        .on_click(
                                            cx.listener(|this, _, _, cx| this.confirm_end(cx)),
                                        ),
                                ),
                        )
                    })
                    .when(!input_error.is_empty(), |v| {
                        v.child(
                            div()
                                .px_3()
                                .py_2()
                                .text_sm()
                                .child(format!("输入未生效：{}", human(&input_error)))
                                .when_some(
                                    self.remote_platform.input_help(&input_error),
                                    |v, help| v.child(div().text_xs().child(help)),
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
            .on_action(
                cx.listener(|this, _: &ShowTransfers, window, cx| this.toggle_drawer(window, cx)),
            )
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, window, cx| {
                if !window.is_fullscreen() || this.buttons != 0 {
                    return;
                }
                let center = window.viewport_size().width / 2.;
                let reveal =
                    event.position.y <= px(6.) && (event.position.x - center).abs() <= px(64.);
                if reveal || this.toolbar && event.position.y <= px(64.) {
                    this.activity = Instant::now();
                    if !this.toolbar {
                        this.toolbar = true;
                        cx.notify();
                    }
                }
            }))
            .child(
                v_flex()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .when(!fullscreen && !ended, |stage| stage.pt(toolbar_height))
                    .child(self.screen(cx))
                    .children(top)
                    .when_some(drawer, |row, body| {
                        row.child(self.tool_panel(
                            "transfer-drawer",
                            "文件传输",
                            surface,
                            window.viewport_size(),
                            body,
                            cx,
                        ))
                    })
                    .when(self.controls && caps & CAP_VIEW != 0, |v| {
                        let body = v_flex()
                            .gap_3()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(muted))
                                    .child("工具展开时已暂停画面操控，收起后继续。"),
                            )
                            .child(self.control_center(caps, cx))
                            .into_any_element();
                        v.child(self.tool_panel(
                            "control-center",
                            "控制中心",
                            surface,
                            window.viewport_size(),
                            body,
                            cx,
                        ))
                    })
                    .when(ended, |stage| {
                        stage.child(self.finished_overlay(
                            reason,
                            can_reconnect,
                            surface,
                            muted,
                            cx,
                        ))
                    })
                    .when(self.confirming_end, |stage| {
                        stage.child(self.end_confirmation(surface, cx))
                    }),
            )
            .into_any_element()
    }
}
