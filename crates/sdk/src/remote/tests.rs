use super::{
    callbacks::{ClientOptions, HostOptions},
    device::Identity,
    engine::{Host, HostMode, Viewer, ViewerCommand, ViewerMode},
    input::InputQueue,
};
use netgo_core::{clock, runtime};
use netgo_domain::media::Codec;
use serde_json::{Value, json};
use std::{
    ffi::{CStr, c_char, c_void},
    sync::{
        Mutex,
        atomic::{AtomicBool, AtomicU32, Ordering},
    },
    time::Duration,
};
mod access;
mod picture;
const H264_IDR: &[u8] = &[0, 0, 0, 1, 0x67, 0, 0, 1, 0x68, 0, 0, 1, 0x65, 1, 2, 3];

struct Context {
    alive: AtomicBool,
    ready: AtomicBool,
    statuses: Mutex<Vec<String>>,
    frames: AtomicU32,
    opened: AtomicU32,
    closed: AtomicU32,
    codec: AtomicU32,
    formats: Mutex<Vec<u32>>,
    reject_av1: bool,
    format_delay_ms: u64,
    last_frame: std::sync::atomic::AtomicU64,
    input: InputQueue,
    applied: Mutex<Vec<Value>>,
    events: Mutex<Vec<Value>>,
}
impl Context {
    fn new() -> Box<Self> {
        Box::new(Self {
            alive: AtomicBool::new(true),
            ready: AtomicBool::new(false),
            statuses: Mutex::default(),
            frames: AtomicU32::new(0),
            opened: AtomicU32::new(0),
            closed: AtomicU32::new(0),
            codec: AtomicU32::new(0),
            formats: Mutex::default(),
            reject_av1: false,
            format_delay_ms: 0,
            last_frame: std::sync::atomic::AtomicU64::new(0),
            input: InputQueue::default(),
            applied: Mutex::new(vec![]),
            events: Mutex::new(vec![]),
        })
    }
}
unsafe fn context<'a>(pointer: *mut c_void) -> &'a Context {
    unsafe { &*pointer.cast::<Context>() }
}
unsafe extern "C" fn active(pointer: *mut c_void) -> i32 {
    i32::from(unsafe { context(pointer) }.alive.load(Ordering::SeqCst))
}
unsafe extern "C" fn consent(
    _: *mut c_void,
    _: *const c_char,
    offered: u32,
    _: u32,
    expires: *mut i64,
) -> u32 {
    if !expires.is_null() {
        unsafe { *expires = 0 };
    }
    offered
}
unsafe extern "C" fn open(
    pointer: *mut c_void,
    _: u32,
    codec: u32,
    width: *mut u32,
    height: *mut u32,
    fps: *mut u32,
) -> i32 {
    unsafe {
        *width = 640;
        *height = 360;
        *fps = 30;
    }
    let context = unsafe { context(pointer) };
    context.opened.fetch_add(1, Ordering::SeqCst);
    context.codec.store(codec, Ordering::SeqCst);
    i32::from(context.reject_av1 && codec == Codec::Av1 as u32)
}
unsafe extern "C" fn poll(
    pointer: *mut c_void,
    kind: *mut u32,
    out: *mut u8,
    _: usize,
    length: *mut usize,
) -> i32 {
    let context = unsafe { context(pointer) };
    let now = clock::millis();
    let before = context.last_frame.load(Ordering::SeqCst);
    unsafe {
        *length = 0;
    }
    if now.saturating_sub(before) < 34 {
        return 0;
    }
    context.last_frame.store(now, Ordering::SeqCst);
    let packet: &[u8] = if context.codec.load(Ordering::SeqCst) == Codec::Av1 as u32 {
        &[
            0x12, 0, 0x0a, 10, 0, 0, 0, 36, 196, 255, 103, 0, 0, 2, 0x32, 2, 0x10, 1,
        ]
    } else {
        H264_IDR
    };
    unsafe {
        *kind = 5;
        *length = packet.len();
        std::ptr::copy_nonoverlapping(packet.as_ptr(), out, packet.len());
    }
    0
}
unsafe extern "C" fn apply(
    pointer: *mut c_void,
    json: *const c_char,
    length: usize,
    _: Option<super::callbacks::Active>,
    _: *mut c_void,
) -> i32 {
    let bytes = unsafe { std::slice::from_raw_parts(json.cast::<u8>(), length) };
    let value: Value = serde_json::from_slice(bytes).unwrap();
    unsafe { context(pointer) }
        .applied
        .lock()
        .unwrap()
        .push(value);
    0
}
unsafe extern "C" fn close(pointer: *mut c_void) {
    unsafe { context(pointer) }
        .closed
        .fetch_add(1, Ordering::SeqCst);
}
unsafe extern "C" fn status(pointer: *mut c_void, code: *const c_char) {
    let code = unsafe { CStr::from_ptr(code) }.to_str().unwrap();
    unsafe { context(pointer) }
        .statuses
        .lock()
        .unwrap()
        .push(code.to_owned());
    if code == "remote_host_ready" || code == "remote_connected" {
        unsafe { context(pointer) }
            .ready
            .store(true, Ordering::SeqCst);
    }
}
unsafe extern "C" fn format(
    pointer: *mut c_void,
    _: u32,
    _: u32,
    _: u32,
    _: u32,
    codec: u32,
) -> i32 {
    let context = unsafe { context(pointer) };
    if context.format_delay_ms != 0 {
        std::thread::sleep(Duration::from_millis(context.format_delay_ms));
        context
            .input
            .push(json!({"type":"text","text":"startup","id":41}))
            .unwrap();
    }
    if let Ok(mut formats) = context.formats.lock() {
        formats.push(codec);
    }
    i32::from(context.reject_av1 && codec == Codec::Av1 as u32)
}
unsafe extern "C" fn video(pointer: *mut c_void, _: *const u8, _: usize, _: i64) -> i32 {
    unsafe { context(pointer) }
        .frames
        .fetch_add(1, Ordering::SeqCst);
    0
}
unsafe extern "C" fn event(pointer: *mut c_void, json: *const c_char) {
    let value = serde_json::from_str(unsafe { CStr::from_ptr(json) }.to_str().unwrap()).unwrap();
    unsafe { context(pointer) }
        .events
        .lock()
        .unwrap()
        .push(value);
}
fn host_options(context: &Context, caps: u32) -> HostOptions {
    HostOptions {
        struct_size: std::mem::size_of::<HostOptions>() as u32,
        abi_version: super::callbacks::HOST_ABI,
        site_id: std::ptr::null(),
        name: std::ptr::null(),
        platform: std::ptr::null(),
        exchange_directory: std::ptr::null(),
        capabilities: caps,
        unattended: 0,
        prefer_av1: 0,
        context: (context as *const Context).cast_mut().cast(),
        active: Some(active),
        control: None,
        consent: Some(consent),
        open: Some(open),
        poll: Some(poll),
        input: Some(apply),
        close: Some(close),
        clipboard: None,
        status: Some(status),
        request_keyframe: None,
    }
}
fn client_options(context: &Context, caps: u32) -> ClientOptions {
    ClientOptions {
        struct_size: std::mem::size_of::<ClientOptions>() as u32,
        abi_version: super::callbacks::CLIENT_ABI,
        site_id: std::ptr::null(),
        host_id: std::ptr::null(),
        capabilities: caps,
        supports_av1: 0,
        context: (context as *const Context).cast_mut().cast(),
        active: Some(active),
        control: None,
        sign: None,
        input_queue: std::ptr::from_ref(&context.input).cast_mut(),
        format: Some(format),
        video: Some(video),
        audio: None,
        status: Some(status),
        event: Some(event),
        tick: None,
    }
}
async fn wait(mut condition: impl FnMut() -> bool) {
    tokio::time::timeout(Duration::from_secs(8), async {
        while !condition() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
}
fn directory() -> std::path::PathBuf {
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../.cache/tests/rust-rewrite/remote")
        .join(netgo_domain::crypto::id());
    std::fs::create_dir_all(&root).unwrap();
    root
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn direct_tls_input_and_file_exchange() {
    direct_session(false, false, false, true).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn av1_negotiation_falls_back_once_before_streaming() {
    direct_session(true, false, false, false).await;
    direct_session(true, true, false, false).await;
    direct_session(true, false, true, false).await;
    direct_session(false, false, false, false).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn removing_input_keeps_the_picture_without_restoring_access() {
    use super::wire::*;
    let identity = Identity::new([1; 32]);
    let listener = Listener::bind("127.0.0.1:0".parse().unwrap(), &identity.key, true)
        .await
        .unwrap();
    let context = Context::new();
    let viewer = Viewer::new(
        unsafe { client_options(&context, 3).adapter() }.unwrap(),
        ViewerMode::Direct {
            identity: Identity::new([2; 32]),
            endpoint: listener.address().unwrap(),
            key: identity.key.verifying_key().to_bytes(),
        },
    )
    .unwrap();
    let peer = async {
        let mut stream = listener.accept().await.unwrap().stream;
        assert_eq!(receive(&mut stream).await.unwrap().kind, HELLO);
        let format = json!({"codec":"h264","width":640,"height":360,"fps":30,"capabilities":3,"input_clock_ms":clock::millis()});
        send(&mut stream, &Message::json(ACCEPTED, &format).unwrap())
            .await
            .unwrap();
        for caps in [1u32, 3] {
            send(
                &mut stream,
                &Message {
                    kind: PERMISSIONS,
                    body: caps.to_be_bytes().to_vec(),
                },
            )
            .await
            .unwrap();
        }
        let mut body = (H264_IDR.len() as u32).to_be_bytes().to_vec();
        body.extend_from_slice(&0u32.to_be_bytes());
        body.extend_from_slice(H264_IDR);
        send(
            &mut stream,
            &Message {
                kind: FRAGMENT,
                body,
            },
        )
        .await
        .unwrap();
        wait(|| context.frames.load(Ordering::SeqCst) > 0).await;
        send(
            &mut stream,
            &Message {
                kind: CLOSE,
                body: vec![],
            },
        )
        .await
        .unwrap();
        let _ = receive(&mut stream).await;
    };
    let (result, ()) = tokio::time::timeout(Duration::from_secs(10), async {
        tokio::join!(viewer.run(), peer)
    })
    .await
    .unwrap();
    result.unwrap();
    let events = context.events.lock().unwrap();
    let permissions: Vec<_> = events
        .iter()
        .filter(|v| v["action"] == "session.permissions")
        .collect();
    assert_eq!(
        permissions,
        [&json!({"action":"session.permissions","capabilities":1})]
    );
    assert_eq!(*context.formats.lock().unwrap(), [Codec::H264 as u32]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn host_terminal_reason_reaches_the_viewer_over_tls() {
    use super::wire::*;
    let identity = Identity::new([1; 32]);
    let listener = Listener::bind("127.0.0.1:0".parse().unwrap(), &identity.key, true)
        .await
        .unwrap();
    let context = Context::new();
    let viewer = Viewer::new(
        unsafe { client_options(&context, 1).adapter() }.unwrap(),
        ViewerMode::Direct {
            identity: Identity::new([2; 32]),
            endpoint: listener.address().unwrap(),
            key: identity.key.verifying_key().to_bytes(),
        },
    )
    .unwrap();
    let peer = async {
        let mut stream = listener.accept().await.unwrap().stream;
        assert_eq!(receive(&mut stream).await.unwrap().kind, HELLO);
        send(
            &mut stream,
            &Message::json(
                ACCEPTED,
                &json!({"codec":"h264","width":640,"height":360,"fps":30,"capabilities":1,"input_clock_ms":clock::millis()}),
            )
            .unwrap(),
        )
        .await
        .unwrap();
        wait(|| !context.formats.lock().unwrap().is_empty()).await;
        let mut channels = Channels::authorized(stream, std::sync::Arc::new(|_| true));
        channels.close(Some("remote_display_changed")).await;
        channels.stop().await;
    };
    let (result, ()) = tokio::time::timeout(Duration::from_secs(10), async {
        tokio::join!(viewer.run(), peer)
    })
    .await
    .unwrap();
    assert_eq!(result.unwrap_err().to_string(), "remote_display_changed");
}

// Synthetic access units exercise the wire and ABI. The media crate tests actual codecs.
async fn direct_session(supports: bool, encoder_fails: bool, decoder_fails: bool, exchange: bool) {
    let mut server_context = Context::new();
    let mut viewer_context = Context::new();
    server_context.reject_av1 = encoder_fails;
    viewer_context.reject_av1 = decoder_fails;
    if exchange {
        // The initial clock sample must precede native decoder initialization.
        viewer_context.format_delay_ms = 1_200;
    }
    let mut host_opts = host_options(&server_context, 51);
    host_opts.prefer_av1 = u32::from(!exchange);
    let mut client_opts = client_options(&viewer_context, 51);
    client_opts.supports_av1 = u32::from(supports);
    let root = directory();
    let host_directory = root.join("exchange");
    std::fs::create_dir_all(&host_directory).unwrap();
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let address = std::net::SocketAddr::from(([127, 0, 0, 1], port));
    let identity = Identity::new([1; 32]);
    let host = Host::new(
        picture::adapter(unsafe { host_opts.adapter() }.unwrap(), exchange),
        HostMode::Direct {
            identity: identity.clone(),
            endpoint: address,
        },
        host_directory.to_string_lossy().into_owned(),
    )
    .unwrap();
    let worker = host.clone();
    let host_task = runtime().spawn(async move { worker.run().await });
    wait(|| server_context.ready.load(Ordering::SeqCst)).await;
    let viewer = Viewer::new(
        unsafe { client_opts.adapter() }.unwrap(),
        ViewerMode::Direct {
            identity: Identity::new([2; 32]),
            endpoint: address,
            key: identity.key.verifying_key().to_bytes(),
        },
    )
    .unwrap();
    let worker = viewer.clone();
    let viewer_task = runtime().spawn(async move { worker.run().await });
    wait(|| viewer_context.frames.load(Ordering::SeqCst) >= 3).await;
    let mut expected = vec!["remote_connecting", "remote_authorizing"];
    if exchange {
        expected.push("remote_waiting_consent");
    }
    expected.push("remote_connected");
    assert_eq!(*viewer_context.statuses.lock().unwrap(), expected);
    if exchange {
        tokio::time::timeout(
            Duration::from_millis(750),
            wait(|| {
                server_context
                    .applied
                    .lock()
                    .unwrap()
                    .iter()
                    .any(|e| e["text"] == "startup")
            }),
        )
        .await
        .expect("the first input must arrive before heartbeat clock resynchronization");
    }
    let expected = match (supports, encoder_fails, decoder_fails) {
        (true, false, false) => vec![Codec::Av1 as u32],
        (true, false, true) => vec![Codec::Av1 as u32, Codec::H264 as u32],
        _ => vec![Codec::H264 as u32],
    };
    assert_eq!(*viewer_context.formats.lock().unwrap(), expected);
    let attempts = 1 + u32::from(supports && (encoder_fails || decoder_fails));
    assert_eq!(server_context.opened.load(Ordering::SeqCst), attempts);
    if exchange {
        picture::exercise(&viewer, &viewer_context).await;
        viewer_context
            .input
            .push(json!({"type":"text","text":"rust","id":42}))
            .unwrap();
        wait(|| {
            viewer_context
                .events
                .lock()
                .unwrap()
                .iter()
                .any(|e| e["action"] == "input" && e["id"] == 42 && e["done"] == true)
        })
        .await;
        let source = root.join("source.bin");
        let bytes: Vec<_> = (0..327697).map(|i| (i % 251) as u8).collect();
        std::fs::write(&source, &bytes).unwrap();
        viewer
            .command(ViewerCommand::Upload {
                name: "shared.bin".into(),
                path: source.clone(),
            })
            .unwrap();
        wait(|| {
            viewer_context
                .events
                .lock()
                .unwrap()
                .iter()
                .any(|e| e["action"] == "upload" && e["done"] == true)
        })
        .await;
        assert_eq!(
            std::fs::read(host_directory.join("shared.bin")).unwrap(),
            bytes
        );
        // A local name collision after opening the remote file must not leak any of
        // the four available host slots. Each attempt uses a different transfer ID.
        for attempt in 1..=5 {
            viewer
                .command(ViewerCommand::Download {
                    name: "shared.bin".into(),
                    path: source.clone(),
                })
                .unwrap();
            wait(|| {
                viewer_context
                    .events
                    .lock()
                    .unwrap()
                    .iter()
                    .filter(|e| e["action"] == "download" && e["done"] == true)
                    .count()
                    == attempt
            })
            .await;
            assert_eq!(
                viewer_context
                    .events
                    .lock()
                    .unwrap()
                    .iter()
                    .rev()
                    .find(|e| e["action"] == "download" && e["done"] == true)
                    .unwrap()["error"],
                "remote_file_exists"
            );
        }
        let target = root.join("received.bin");
        viewer
            .command(ViewerCommand::Download {
                name: "shared.bin".into(),
                path: target.clone(),
            })
            .unwrap();
        wait(|| {
            viewer_context
                .events
                .lock()
                .unwrap()
                .iter()
                .any(|e| e["action"] == "download" && e["done"] == true && e["error"].is_null())
        })
        .await;
        assert_eq!(std::fs::read(&target).unwrap(), bytes);
        std::fs::write(root.join("empty"), []).unwrap();
        viewer
            .command(ViewerCommand::Upload {
                name: "empty".into(),
                path: root.join("empty"),
            })
            .unwrap();
        wait(|| host_directory.join("empty").exists()).await;
        assert_eq!(
            std::fs::metadata(host_directory.join("empty"))
                .unwrap()
                .len(),
            0
        );
    }
    viewer.stop.cancel();
    viewer_task.await.unwrap().unwrap();
    wait(|| server_context.closed.load(Ordering::SeqCst) == attempts).await;
    assert!(
        server_context
            .applied
            .lock()
            .unwrap()
            .iter()
            .any(|e| e["type"] == "release")
    );
    host.stop.cancel();
    host_task.await.unwrap().unwrap();
    std::fs::remove_dir_all(root).unwrap();
}
#[test]
fn input_motion_confirms_once_and_after_recovery_per_viewer() {
    let input = super::ViewerInput::default();
    let motion = json!({"action":"input", "type":"move", "done":true});
    assert!(input.forward(&motion));
    assert!(!input.forward(&motion));
    assert!(input.forward(&json!({"action":"input","type":"key","done":true})));
    assert!(input.forward(&json!({"action":"input","type":"text","id":9,"done":true})));
    assert!(!input.forward(&motion));
    assert!(input.forward(
        &json!({"action":"input","type":"move","error":"remote_input_failed","done":true})
    ));
    assert!(input.forward(&motion));
    assert!(!input.forward(&motion));
    assert!(super::ViewerInput::default().forward(&motion));
}

#[test]
fn input_validation_and_focus_release() {
    let queue = InputQueue::default();
    assert!(
        queue
            .push(json!({"type":"key","code":0,"down":true}))
            .is_err()
    );
    queue
        .push(json!({"type":"text","text":"draft","id":1}))
        .unwrap();
    queue.push(json!({"type":"release"})).unwrap();
    use netgo_core::remote::input::Submission;
    let Some(Submission::Receipts(receipts)) = queue.take().unwrap() else {
        panic!("expected interruption")
    };
    assert_eq!(receipts[0]["error"], "remote_input_interrupted");
    assert_eq!(
        queue.take().unwrap(),
        Some(Submission::Events(vec![netgo_domain::RemoteInput::Release]))
    );
}

#[tokio::test]
async fn frame_limits_apply_per_message_and_precede_allocation() {
    use super::wire::*;
    let mut stream = Vec::new();
    for byte in 1..=5 {
        send(
            &mut stream,
            &Message {
                kind: FILE_DATA,
                body: vec![byte; super::files::CHUNK],
            },
        )
        .await
        .unwrap();
    }
    for length in [0, 3, 5] {
        assert!(
            send(
                &mut Vec::new(),
                &Message {
                    kind: PERMISSIONS,
                    body: vec![0; length]
                }
            )
            .await
            .is_err()
        );
    }
    stream.extend_from_slice(b"NGR9");
    stream.extend_from_slice(&FILE_DATA.to_be_bytes());
    stream.extend_from_slice(&u32::MAX.to_be_bytes());
    assert!(
        send(
            &mut Vec::new(),
            &Message {
                kind: CAPTURE_VIDEO,
                body: vec![1]
            }
        )
        .await
        .is_err()
    );
    let mut reader = stream.as_slice();
    for byte in 1..=5 {
        assert_eq!(
            receive(&mut reader).await.unwrap().body,
            vec![byte; super::files::CHUNK]
        );
    }
    assert!(matches!(
        receive(&mut reader).await,
        Err(netgo_domain::Error::Invalid("remote_invalid_message"))
    ));
}

#[test]
fn file_listing_resumes_after_last_name() {
    let root = directory();
    for i in 0..263 {
        std::fs::write(root.join(format!("{i:03}")), []).unwrap();
    }
    let mut files = super::files::Files::new(root).unwrap();
    let mut cursor = String::new();
    let mut names = vec![];
    loop {
        let page = files
            .execute(&json!({"action":"file.list","after":cursor}), || true)
            .unwrap();
        names.extend(
            page["files"]
                .as_array()
                .unwrap()
                .iter()
                .map(|file| file["name"].as_str().unwrap().to_owned()),
        );
        cursor = page["next_after"].as_str().unwrap().to_string();
        if cursor.is_empty() {
            break;
        }
    }
    assert_eq!(
        names,
        (0..263).map(|i| format!("{i:03}")).collect::<Vec<_>>()
    );
}
