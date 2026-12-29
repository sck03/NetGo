use super::{
    AppContext, CAP_VIEW, Fullscreen, KeyBinding, Runtime, WindowBounds, WindowOptions, Workspace,
    is_dark, px, set_theme, size,
};
use std::time::{Duration, Instant};

#[test]
#[ignore]
fn gpui_loopback() {
    let root =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.cache/tests/gui-05/loopback");
    let runtime = Runtime::new(root.join("viewer"), true).unwrap();
    let server = Runtime::new(root.join("host"), true).unwrap();
    let invitation =
        netgo_core::remote::device::invitation(&server.device.identity, "127.0.0.1", 29991, "")
            .unwrap();
    let host = server
        .share(
            "127.0.0.1",
            None,
            CAP_VIEW,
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
    let viewer = runtime.view(&invitation, None, CAP_VIEW).unwrap();
    loop {
        let state = host.context.state.borrow().clone();
        if let Some((id, code, caps, _)) = state.consent {
            assert_eq!(code, runtime.device_code());
            assert_eq!(caps, CAP_VIEW);
            host.context.decide(id, CAP_VIEW, 0);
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
    let mut frames = viewer.context.frames.subscribe();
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
    assert!(
        frame
            .bytes
            .as_chunks::<4>()
            .0
            .iter()
            .any(|p| p[0] > 100 && p[3] == 255)
    );
    let stop = viewer.context.clone();
    let stats = std::thread::spawn(move || {
        let mut count = 0;
        let mut stats = Instant::now();
        while !stop.stop.load(std::sync::atomic::Ordering::Acquire)
            && start.elapsed() < Duration::from_secs(360)
        {
            if frames.has_changed().unwrap_or(false) {
                frames.borrow_and_update();
                count += 1;
            }
            if stats.elapsed() > Duration::from_secs(5) {
                eprintln!("Received {count} frames");
                stats = Instant::now();
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        host.shutdown();
        count
    });
    gpui_kit::application()
        .with_assets(crate::DesktopAssets)
        .run(move |cx| {
            gpui_kit::init(cx);
            set_theme(is_dark(cx.window_appearance()), None, cx);
            cx.bind_keys([KeyBinding::new("f11", Fullscreen, None)]);
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::centered(None, size(px(900.), px(550.)), cx)),
                    ..super::window_options()
                },
                cx,
                move |window, cx| {
                    cx.new(|cx| {
                        let mut owner = Workspace::new(runtime, true, false, false, window, cx);
                        owner.watch(viewer, true, cx);
                        owner.open_session(cx);
                        cx.spawn(async move |this, cx| {
                            cx.background_executor().timer(Duration::from_secs(5)).await;
                            let _ = this.update(cx, |owner, cx| owner.quit(cx));
                        })
                        .detach();
                        owner
                    })
                },
            )
            .detach();
            cx.activate(true);
        });
    assert!(stats.join().unwrap() > 2);
}
