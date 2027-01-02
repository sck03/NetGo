use super::{
    AppContext, CAP_VIEW, Runtime, WindowBounds, WindowOptions, Workspace, is_dark, px, set_theme,
    size,
};
use gpui_kit::{
    App, AsyncApp, Focusable, InputHandler, KeyDownEvent, KeyUpEvent, Keystroke, Modifiers,
    ModifiersChangedEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels,
    PlatformInput, Point, ScrollDelta, ScrollEvent, Window, point,
};
use netgo_domain::{CAP_INPUT, RemoteInput};
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

const REQUEST: u32 = CAP_VIEW | CAP_INPUT;

// Use client coordinates, independent of the viewer's computed image bounds.
// A wrong layout origin must break this test, even if the mapper is self-consistent.
fn center(window: &Window) -> Point<Pixels> {
    let size = window.viewport_size();
    point(size.width / 2., size.height / 2. + px(46.))
}

// Use the documented 34 px caption and 58 px window toolbar, not the
// viewer's own viewport mapper. Resizing changes which axis has black bars.
fn black_bar(window: &Window, picture: (u32, u32)) -> Point<Pixels> {
    let size = window.viewport_size();
    let stage_height = size.height - px(92.);
    if size.width / stage_height > picture.0 as f32 / picture.1 as f32 {
        point(px(1.), center(window).y)
    } else {
        point(size.width / 2., px(93.))
    }
}

fn interact_with_bar(window: &mut Window, picture: (u32, u32), cx: &mut App) {
    let position = black_bar(window, picture);
    window.dispatch_event(
        PlatformInput::MouseMove(MouseMoveEvent {
            position,
            ..Default::default()
        }),
        cx,
    );
    pointer(window, position, true, cx);
    pointer(window, position, false, cx);
    window.dispatch_event(
        PlatformInput::Scroll(ScrollEvent {
            position,
            delta: ScrollDelta::Lines(point(0., 3.)),
            ..Default::default()
        }),
        cx,
    );
}

fn pointer(window: &mut Window, position: Point<Pixels>, down: bool, cx: &mut App) {
    let event = if down {
        PlatformInput::MouseDown(MouseDownEvent {
            position,
            button: MouseButton::Left,
            click_count: 1,
            ..Default::default()
        })
    } else {
        PlatformInput::MouseUp(MouseUpEvent {
            position,
            button: MouseButton::Left,
            click_count: 1,
            ..Default::default()
        })
    };
    window.dispatch_event(event, cx);
}

fn stroke(window: &mut Window, key: &'static str, down: bool, cx: &mut App) {
    let keystroke = Keystroke::parse(key).unwrap();
    let event = if down {
        PlatformInput::KeyDown(KeyDownEvent {
            keystroke,
            is_held: false,
            prefer_character_input: false,
        })
    } else {
        PlatformInput::KeyUp(KeyUpEvent { keystroke })
    };
    window.dispatch_event(event, cx);
}

fn modifiers(window: &mut Window, modifiers: Modifiers, cx: &mut App) {
    window.dispatch_event(
        PlatformInput::ModifiersChanged(ModifiersChangedEvent {
            modifiers,
            ..Default::default()
        }),
        cx,
    );
}

fn interact(window: &mut Window, cx: &mut App) {
    assert!(window.is_window_active());
    let position = center(window);
    window.dispatch_event(
        PlatformInput::MouseMove(MouseMoveEvent {
            position,
            ..Default::default()
        }),
        cx,
    );
    pointer(window, position, true, cx);
    pointer(window, position, false, cx);
    for key in ["a", "tab"] {
        stroke(window, key, true, cx);
        stroke(window, key, false, cx);
    }
}

struct Expected {
    event: RemoteInput,
    position: Option<(u16, u16)>,
}

fn event(event: RemoteInput) -> Expected {
    Expected {
        event,
        position: None,
    }
}

fn at(event: RemoteInput, x: u16, y: u16) -> Expected {
    Expected {
        event,
        position: Some((x, y)),
    }
}

fn key(code: u8, down: bool) -> Expected {
    event(RemoteInput::Key {
        code,
        down,
        extended: false,
    })
}

fn button(down: bool, position: u16) -> Expected {
    at(RemoteInput::Button { button: 1, down }, position, position)
}

// Check observable host-adapter transitions, allowing only harmless move coalescing.
// Waiting between phases also keeps a priority release from cancelling earlier presses.
async fn check_input(
    phase: &str,
    received: &Receiver<RemoteInput>,
    expected: &[Expected],
    cx: &mut AsyncApp,
) {
    let start = Instant::now();
    let mut events = Vec::new();
    loop {
        events.extend(received.try_iter());
        if events
            .iter()
            .filter(|event| !matches!(event, RemoteInput::Move { .. }))
            .count()
            >= expected.len()
        {
            break;
        }
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "{phase}: timed out, received {events:?}"
        );
        cx.background_executor()
            .timer(Duration::from_millis(20))
            .await;
    }
    // Include delayed duplicates instead of passing as soon as the last event arrives.
    cx.background_executor()
        .timer(Duration::from_millis(250))
        .await;
    events.extend(received.try_iter());
    assert!(
        !expected.is_empty() || events.is_empty(),
        "{phase}: expected no remote input, received {events:?}"
    );
    let mut position = None;
    let mut index = 0;
    for event in events {
        match event {
            RemoteInput::Move { x, y } => position = Some((x, y)),
            other => {
                let wanted = expected
                    .get(index)
                    .unwrap_or_else(|| panic!("{phase}: extra event {other:?}"));
                assert_eq!(other, wanted.event, "{phase}: transition {index}");
                if let Some((expected_x, expected_y)) = wanted.position {
                    let (x, y) = position.expect("event without pointer position");
                    assert!(
                        x.abs_diff(expected_x) < 800 && y.abs_diff(expected_y) < 800,
                        "{phase}: wrong pointer {x}, {y}; expected {expected_x}, {expected_y}"
                    );
                }
                index += 1;
            }
        }
    }
    assert_eq!(index, expected.len(), "{phase}: missing transitions");
    eprintln!("Host adapter verified {phase}: {index} transitions");
}

#[test]
#[ignore]
fn gpui_loopback() {
    let root =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.cache/tests/gui-05/loopback");
    let runtime = Runtime::new(root.join("viewer"), crate::Edition::Remote, true).unwrap();
    let server = Runtime::new(root.join("host"), crate::Edition::Remote, true).unwrap();
    let invitation =
        netgo_core::remote::device::invitation(&server.device.identity, "127.0.0.1", 29991, "")
            .unwrap();
    let host = server
        .share(
            "127.0.0.1",
            None,
            REQUEST,
            false,
            super::ShareSettings {
                quality: 1,
                display: 0,
                prefer_av1: true,
                allow_display_switch: false,
            },
        )
        .unwrap();
    let start = Instant::now();
    while host.context.state.borrow().status != "remote_host_ready" {
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "{}",
            host.context.state.borrow().status
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    let (sink, received) = std::sync::mpsc::sync_channel(64);
    host.context.input_sink.set(sink).unwrap();
    let viewer = runtime.view(&invitation, None, REQUEST, &[]).unwrap();
    loop {
        let state = host.context.state.borrow().clone();
        if let Some((id, code, caps, _)) = state.consent
            && viewer.context.state.borrow().status == "remote_waiting_consent"
        {
            assert_eq!(code, runtime.device.identity.code.to_str().unwrap());
            assert_eq!(caps, REQUEST);
            host.context.decide(id, REQUEST, 0);
            break;
        }
        assert!(
            start.elapsed() < Duration::from_secs(15),
            "{} {}",
            state.status,
            viewer.context.state.borrow().status
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    let frames = viewer.context.frames.subscribe();
    while !frames.has_changed().unwrap() {
        let state = viewer.context.state.borrow().clone();
        assert!(
            !state.finished && start.elapsed() < Duration::from_secs(25),
            "{} {}",
            host.context.state.borrow().status,
            state.status
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    eprintln!("First frame after {:?}", start.elapsed());
    let frame = viewer.context.frames.take().unwrap();
    let picture = (frame.width, frame.height);
    assert!(
        frame
            .bytes
            .as_chunks::<4>()
            .0
            .iter()
            .any(|p| p[0] > 100 && p[3] == 255)
    );
    gpui_kit::application()
        .with_assets(crate::DesktopAssets)
        .run(move |cx| {
            gpui_kit::init(cx);
            set_theme(is_dark(cx.window_appearance()), None, cx);
            crate::bind_keys(cx);
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::centered(None, size(px(900.), px(550.)), cx)),
                    ..super::window_options()
                },
                cx,
                move |window, cx| {
                    cx.new(|cx| {
                        let mut owner = Workspace::new(runtime, false, false, window, cx);
                        owner.watch(viewer, true, cx);
                        owner.open_session(cx);
                        cx.spawn(async move |this, cx| {
                            cx.background_executor().timer(Duration::from_secs(2)).await;
                            let (handle, view) = this
                                .update(cx, |owner, cx| {
                                    owner.raise_view(cx);
                                    owner.viewer_window.clone().expect("missing viewer")
                                })
                                .unwrap();
                            cx.background_executor()
                                .timer(Duration::from_millis(500))
                                .await;
                            // Activation can report the native pointer and a safety release.
                            // Neither is a user action; presses or text here would be a leak.
                            for event in received.try_iter() {
                                assert!(matches!(
                                    event,
                                    RemoteInput::Release | RemoteInput::Move { .. }
                                ));
                            }
                            if std::env::var_os("NETGO_TEST_NATIVE_INPUT").is_some() {
                                // Native messages cover this first phase; all remaining
                                // cases still run through the real GPUI viewing window.
                                eprintln!("Click the picture center, then press A and Tab");
                                cx.background_executor()
                                    .timer(Duration::from_secs(12))
                                    .await;
                            } else {
                                handle
                                    .update(cx, |_, window, cx| interact(window, cx))
                                    .unwrap();
                            }
                            check_input(
                                "center click, A and Tab",
                                &received,
                                &[
                                    button(true, 32768),
                                    button(false, 32768),
                                    key(65, true),
                                    key(65, false),
                                    key(9, true),
                                    key(9, false),
                                ],
                                cx,
                            )
                            .await;
                            handle
                                .update(cx, |_, window, cx| interact_with_bar(window, picture, cx))
                                .unwrap();
                            check_input(
                                "black bars reject movement, click and scroll",
                                &received,
                                &[],
                                cx,
                            )
                            .await;
                            handle
                                .update(cx, |_, window, _| window.resize(size(px(760.), px(620.))))
                                .unwrap();
                            cx.background_executor()
                                .timer(Duration::from_millis(500))
                                .await;
                            handle
                                .update(cx, |_, window, cx| {
                                    let position = center(window);
                                    pointer(window, position, true, cx);
                                    pointer(window, position, false, cx);
                                })
                                .unwrap();
                            check_input(
                                "resized picture keeps center hit testing aligned",
                                &received,
                                &[button(true, 32768), button(false, 32768)],
                                cx,
                            )
                            .await;
                            handle
                                .update(cx, |_, window, cx| interact_with_bar(window, picture, cx))
                                .unwrap();
                            check_input("resized black bars reject input", &received, &[], cx)
                                .await;
                            handle
                                .update(cx, |_, window, cx| {
                                    modifiers(
                                        window,
                                        Modifiers {
                                            shift: true,
                                            ..Default::default()
                                        },
                                        cx,
                                    );
                                    stroke(window, "shift-tab", true, cx);
                                    stroke(window, "shift-tab", false, cx);
                                    modifiers(window, Modifiers::default(), cx);
                                    modifiers(
                                        window,
                                        Modifiers {
                                            control: true,
                                            ..Default::default()
                                        },
                                        cx,
                                    );
                                    stroke(window, "ctrl-c", true, cx);
                                    stroke(window, "ctrl-c", false, cx);
                                    modifiers(window, Modifiers::default(), cx);
                                })
                                .unwrap();
                            check_input(
                                "Shift+Tab and Ctrl+C",
                                &received,
                                &[
                                    key(160, true),
                                    key(9, true),
                                    key(9, false),
                                    key(160, false),
                                    key(162, true),
                                    key(67, true),
                                    key(67, false),
                                    key(162, false),
                                ],
                                cx,
                            )
                            .await;
                            handle
                                .update(cx, |_, window, cx| {
                                    for delta in [
                                        ScrollDelta::Lines(point(3., 3.)),
                                        ScrollDelta::Pixels(point(px(-40.), px(-40.))),
                                    ] {
                                        window.dispatch_event(
                                            PlatformInput::Scroll(ScrollEvent {
                                                position: center(window),
                                                delta,
                                                ..Default::default()
                                            }),
                                            cx,
                                        );
                                    }
                                })
                                .unwrap();
                            check_input(
                                "line and pixel scrolling on both axes",
                                &received,
                                &[
                                    at(
                                        RemoteInput::Wheel {
                                            delta: 120,
                                            horizontal: false,
                                        },
                                        32768,
                                        32768,
                                    ),
                                    at(
                                        RemoteInput::Wheel {
                                            delta: -120,
                                            horizontal: true,
                                        },
                                        32768,
                                        32768,
                                    ),
                                    at(
                                        RemoteInput::Wheel {
                                            delta: -120,
                                            horizontal: false,
                                        },
                                        32768,
                                        32768,
                                    ),
                                    at(
                                        RemoteInput::Wheel {
                                            delta: 120,
                                            horizontal: true,
                                        },
                                        32768,
                                        32768,
                                    ),
                                ],
                                cx,
                            )
                            .await;
                            handle
                                .update(cx, |_, window, cx| {
                                    let position = center(window);
                                    pointer(window, position, true, cx);
                                    let size = window.viewport_size();
                                    let outside =
                                        point(size.width + px(20.), size.height + px(20.));
                                    window.dispatch_event(
                                        PlatformInput::MouseMove(MouseMoveEvent {
                                            position: outside,
                                            pressed_button: Some(MouseButton::Left),
                                            ..Default::default()
                                        }),
                                        cx,
                                    );
                                    pointer(window, outside, false, cx);
                                    // The outside handler and ordinary handler must not
                                    // emit two ups for the same owned press.
                                    pointer(window, outside, false, cx);
                                })
                                .unwrap();
                            check_input(
                                "drag and release outside the window",
                                &received,
                                &[button(true, 32768), button(false, u16::MAX)],
                                cx,
                            )
                            .await;
                            handle
                                .update(cx, |_, window, cx| {
                                    let position = center(window);
                                    pointer(window, position, true, cx);
                                    stroke(window, "ctrl-a", true, cx);
                                })
                                .unwrap();
                            check_input(
                                "hold mouse and Ctrl+A before focus loss",
                                &received,
                                &[button(true, 32768), key(162, true), key(65, true)],
                                cx,
                            )
                            .await;
                            handle.update(cx, |_, window, cx| window.blur(cx)).unwrap();
                            check_input(
                                "focus loss releases held input",
                                &received,
                                &[event(RemoteInput::Release)],
                                cx,
                            )
                            .await;
                            handle
                                .update(cx, |_, window, cx| {
                                    stroke(window, "a", false, cx);
                                    modifiers(window, Modifiers::default(), cx);
                                    let position = center(window);
                                    pointer(window, position, false, cx);
                                })
                                .unwrap();
                            check_input("late ups after focus loss", &received, &[], cx).await;
                            handle
                                .update(cx, |_, window, cx| {
                                    let position = center(window);
                                    pointer(window, position, true, cx);
                                    pointer(window, position, false, cx);
                                    stroke(window, "a", true, cx);
                                    stroke(window, "a", false, cx);
                                })
                                .unwrap();
                            check_input(
                                "input resumes after refocusing the picture",
                                &received,
                                &[
                                    button(true, 32768),
                                    button(false, 32768),
                                    key(65, true),
                                    key(65, false),
                                ],
                                cx,
                            )
                            .await;
                            view.update(cx, |view, cx| view.set_local_ime(true, cx))
                                .unwrap();
                            check_input(
                                "switching to local IME releases physical input",
                                &received,
                                &[event(RemoteInput::Release)],
                                cx,
                            )
                            .await;
                            cx.background_executor()
                                .timer(Duration::from_millis(100))
                                .await;
                            let mut ime =
                                view.update(cx, |view, _| view.test_ime_handler()).unwrap();
                            handle
                                .update(cx, |_, window, cx| {
                                    ime.replace_and_mark_text_in_range(
                                        None,
                                        "zhong",
                                        Some(5..5),
                                        window,
                                        cx,
                                    );
                                    assert_eq!(ime.marked_text_range(window, cx), Some(0..5));
                                    // Composition owns Enter, so no physical Enter or
                                    // preedit characters may reach the remote host.
                                    stroke(window, "enter", true, cx);
                                    stroke(window, "enter", false, cx);
                                    ime.replace_and_mark_text_in_range(
                                        None,
                                        "中文",
                                        Some(2..2),
                                        window,
                                        cx,
                                    );
                                    assert_eq!(ime.marked_text_range(window, cx), Some(0..2));
                                })
                                .unwrap();
                            check_input("IME preedit stays local", &received, &[], cx).await;
                            handle
                                .update(cx, |_, window, cx| {
                                    let mut key = Keystroke::parse("a").unwrap();
                                    key.key_char = Some("中文".into());
                                    assert!(window.dispatch_keystroke(key, cx), "no text handler");
                                    assert_eq!(ime.marked_text_range(window, cx), None);
                                })
                                .unwrap();
                            check_input(
                                "IME commits Chinese once without physical key duplication",
                                &received,
                                &[event(RemoteInput::Text {
                                    text: "中文".into(),
                                    id: None,
                                })],
                                cx,
                            )
                            .await;
                            handle
                                .update(cx, |_, window, cx| {
                                    ime.replace_and_mark_text_in_range(
                                        None, "late", None, window, cx,
                                    );
                                    window.blur(cx);
                                })
                                .unwrap();
                            check_input(
                                "IME focus interval ends with release",
                                &received,
                                &[event(RemoteInput::Release)],
                                cx,
                            )
                            .await;
                            handle
                                .update(cx, |_, window, cx| {
                                    let position = center(window);
                                    pointer(window, position, true, cx);
                                    pointer(window, position, false, cx);
                                })
                                .unwrap();
                            check_input(
                                "refocus creates a new IME interval",
                                &received,
                                &[button(true, 32768), button(false, 32768)],
                                cx,
                            )
                            .await;
                            handle
                                .update(cx, |_, window, cx| {
                                    ime.replace_text_in_range(None, "迟到文字", window, cx);
                                    let mut key = Keystroke::parse("a").unwrap();
                                    key.key_char = Some("继续".into());
                                    assert!(
                                        window.dispatch_keystroke(key, cx),
                                        "new IME handler missing"
                                    );
                                })
                                .unwrap();
                            check_input(
                                "stale IME callback is ignored while the current handler works",
                                &received,
                                &[event(RemoteInput::Text {
                                    text: "继续".into(),
                                    id: None,
                                })],
                                cx,
                            )
                            .await;
                            cx.background_executor()
                                .timer(Duration::from_millis(500))
                                .await;
                            // On Windows the GUI loop can terminate the process when
                            // the last window quits. Check the viewer before shutdown.
                            this.update(cx, |owner, cx| {
                                let view = owner
                                    .viewer_window
                                    .as_ref()
                                    .and_then(|(_, weak)| weak.upgrade())
                                    .expect("viewer window was not opened");
                                let count = view.read(cx).rendered_frames;
                                assert!(count > 2, "viewer only rendered {count} frames");
                                eprintln!("Viewer consumed {count} frames");
                                assert!(
                                    received.try_iter().next().is_none(),
                                    "late duplicate input"
                                );
                                assert!(
                                    owner.viewer_state.input.confirmed,
                                    "missing host acknowledgement"
                                );
                                assert!(owner.viewer_state.input.failures.is_empty());
                                eprintln!("Viewer input and receipts verified");
                                owner.finish_view(super::SessionState {
                                    status: "remote_disconnected".into(),
                                    finished: true,
                                    ..Default::default()
                                });
                                owner.requested = REQUEST;
                                owner.retry_with_password(invitation.clone(), CAP_VIEW, cx);
                                assert_eq!(owner.requested, CAP_VIEW);
                                assert_eq!(owner.value(&owner.invitation, cx), invitation);
                                let secret = owner.direct_secret.clone().unwrap();
                                assert!(owner.value(&secret, cx).is_empty());
                                owner
                                    .main_window
                                    .update(cx, |_, window, cx| {
                                        assert!(secret.focus_handle(cx).is_focused(window));
                                        secret.update(cx, |field, cx| {
                                            field.set_value("test draft", window, cx)
                                        });
                                    })
                                    .unwrap();
                                owner.set_page(super::Page::Sharing);
                                assert!(owner.direct_secret.is_none());
                                eprintln!("Password retry, focus and page change verified");
                                owner.quit(cx);
                            })
                            .expect("workspace closed before measurement");
                            host.shutdown();
                        })
                        .detach();
                        owner
                    })
                },
            )
            .detach();
            cx.activate(true);
        });
}
