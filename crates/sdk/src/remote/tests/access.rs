//! Exercise approval and revocation over real pinned loopback TLS, with a
//! synthetic capture callback and no OS input or external network.
use super::*;
use crate::remote::device::{Device, DeviceStore, DirectApproval};
use netgo_domain::{CAP_INPUT, CAP_VIEW, Result};
use std::sync::Arc;

struct Volatile;
impl DeviceStore for Volatile {
    fn read(&self, _: &str) -> Result<Option<Vec<u8>>> {
        Ok(None)
    }
    fn write(&self, _: &str, _: &[u8]) -> Result<()> {
        Ok(())
    }
}

unsafe extern "C" fn pending(
    context_ptr: *mut c_void,
    _: *const c_char,
    _: u32,
    _: u32,
    _: *mut i64,
) -> u32 {
    let server = unsafe { context(context_ptr) };
    server.statuses.lock().unwrap().push("test_pending".into());
    let until = std::time::Instant::now() + Duration::from_secs(8);
    while server.ready.load(Ordering::SeqCst) && std::time::Instant::now() < until {
        std::thread::sleep(Duration::from_millis(5));
    }
    0
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn direct_password_does_not_imply_trust_and_concurrent_viewers_never_preempt() {
    let server = Context::new();
    let first = Context::new();
    let other = Context::new();
    let caps = CAP_VIEW | CAP_INPUT;
    let mut options = host_options(&server, caps);
    options.consent = Some(pending);
    let registry = Arc::new(Device::new(Arc::new(Volatile)).unwrap());
    let password = "local only typed passphrase";
    registry.set_access_password(password, CAP_VIEW).unwrap();
    let endpoint = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap();
    let host = Host::new(
        picture::adapter(
            unsafe { options.with_registry(Some(registry.clone())) }.unwrap(),
            true,
        ),
        HostMode::Direct {
            identity: registry.identity.clone(),
            endpoint,
        },
        directory().to_string_lossy().into_owned(),
    )
    .unwrap();
    let worker = host.clone();
    let host_task = runtime().spawn(async move { worker.run().await });
    wait(|| server.ready.load(Ordering::SeqCst)).await;
    let connect = |context: &Context, seed: u8, secret: &str| {
        let viewer = Viewer::with_access(
            unsafe { client_options(context, caps).adapter() }.unwrap(),
            ViewerMode::Direct {
                identity: Identity::new([seed; 32]),
                endpoint,
                key: registry.identity.key.verifying_key().to_bytes(),
            },
            secret.as_bytes(),
        )
        .unwrap();
        let worker = viewer.clone();
        (viewer, runtime().spawn(async move { worker.run().await }))
    };
    let last = |context: &Context| {
        context
            .statuses
            .lock()
            .unwrap()
            .last()
            .cloned()
            .unwrap_or_default()
    };
    let (_, manual) = connect(&first, 2, "");
    wait(|| last(&server) == "test_pending").await;
    let (_, blocked) = connect(&other, 3, password);
    assert!(blocked.await.unwrap().is_err());
    assert_eq!(last(&other), "remote_host_approving");
    server.ready.store(false, Ordering::SeqCst);
    assert!(manual.await.unwrap().is_err());
    wait(|| server.ready.load(Ordering::SeqCst)).await;
    assert_eq!(last(&first), "remote_consent_denied");

    let (viewer, admitted) = connect(&first, 2, password);
    wait(|| first.frames.load(Ordering::SeqCst) >= 2).await;
    let snapshot = registry.snapshot().unwrap();
    let access = snapshot.last_access.unwrap();
    assert_eq!(access.approval, DirectApproval::Password);
    assert_eq!(access.caps, CAP_VIEW);
    assert!(snapshot.devices.is_empty());
    let (_, blocked) = connect(&other, 3, "");
    assert!(blocked.await.unwrap().is_err());
    assert_eq!(last(&other), "remote_host_busy");
    assert!(!admitted.is_finished());
    assert_eq!(server.opened.load(Ordering::SeqCst), 1);

    registry.disable_access_password().unwrap();
    tokio::time::timeout(Duration::from_secs(5), admitted)
        .await
        .unwrap()
        .unwrap()
        .ok();
    assert!(viewer.stop.is_cancelled());
    wait(|| last(&server) == "remote_host_ready").await;
    let (_, denied) = connect(&other, 3, password);
    assert!(denied.await.unwrap().is_err());
    assert_eq!(last(&other), "remote_password_failed");
    assert_eq!(
        server
            .statuses
            .lock()
            .unwrap()
            .iter()
            .filter(|s| *s == "test_pending")
            .count(),
        1
    );
    assert_eq!(server.opened.load(Ordering::SeqCst), 1);

    registry.remember(&access.peer, caps, 1).unwrap();
    let frames = first.frames.load(Ordering::SeqCst);
    let (_, trusted) = connect(&first, 2, "not needed for trusted identity");
    wait(|| first.frames.load(Ordering::SeqCst) > frames).await;
    assert_eq!(
        registry.snapshot().unwrap().last_access.unwrap().approval,
        DirectApproval::Trusted
    );
    registry.revoke(&access.peer).unwrap();
    tokio::time::timeout(Duration::from_secs(5), trusted)
        .await
        .unwrap()
        .unwrap()
        .ok();
    host.stop.cancel();
    host_task.await.unwrap().unwrap();
}
