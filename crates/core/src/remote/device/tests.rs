use super::*;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Default)]
struct Storage {
    bytes: Mutex<Vec<u8>>,
    fail_write: AtomicBool,
    startup: AtomicBool,
    fail_startup: AtomicBool,
}

impl DeviceStore for Storage {
    fn read(&self, _: &str) -> Result<Option<Vec<u8>>> {
        Ok(None)
    }
    fn write(&self, _: &str, bytes: &[u8]) -> Result<()> {
        if self.fail_write.load(Ordering::SeqCst) {
            return Err(Error::Invalid("direct_storage_failed"));
        }
        *self.bytes.lock().unwrap() = bytes.to_vec();
        Ok(())
    }
    fn startup(&self, enabled: bool) -> Result<()> {
        if self.fail_startup.load(Ordering::SeqCst) {
            return Err(Error::Invalid("direct_startup_failed"));
        }
        self.startup.store(enabled, Ordering::SeqCst);
        Ok(())
    }
}

#[test]
fn existing_mapping_changes_only_the_invitation_address() {
    let host = Identity::new([11; 32]);
    let viewer = Identity::new([12; 32]);
    let fixed = local_address("192.0.2.4").unwrap();
    assert!(local_address("0.0.0.0").is_err());
    assert!(local_address("invalid").is_err());
    for value in ["192.0.2.10:45202", "[2001:db8::9]:45202"] {
        let mapping = mapping_from_socket(value).unwrap();
        assert_eq!(mapping_socket(&mapping).unwrap().to_string(), value);
        let invite = invitation(&host, &fixed, 29991, &mapping).unwrap();
        let (address, key) = viewer.destination(&invite).unwrap();
        assert_eq!(address.to_string(), value);
        assert_eq!(key, host.key.verifying_key().to_bytes());
    }
    for invalid in ["0.0.0.0:20", "[::]:80", "192.0.2.1:0", "host:80"] {
        assert!(mapping_from_socket(invalid).is_err());
    }
}

#[test]
fn invitations_reject_self_malformed_and_oversize_before_connecting() {
    let local = Identity::new([1; 32]);
    let peer = Identity::new([2; 32]);
    for invalid in [
        "0.0.0.0",
        "::",
        "::ffff:0.0.0.0",
        "255.255.255.255",
        "224.0.0.1",
        "ff02::1",
    ] {
        assert!(invitation(&peer, invalid, 29991, "").is_err());
        assert!(invitation(&peer, "192.0.2.1", 29991, &format!("{invalid}@29991")).is_err());
        let value = invitation(&peer, "192.0.2.1", 29991, "").unwrap();
        assert!(
            local
                .destination(&value.replace("192.0.2.1", invalid))
                .is_err()
        );
    }
    for ip in ["192.0.2.1", "2001:db8::1"] {
        let value = invitation(&peer, ip, 29991, "").unwrap();
        let (endpoint, key) = local.destination(&value).unwrap();
        assert_eq!(endpoint.ip().to_string(), ip);
        assert_eq!(endpoint.port(), 29991);
        assert_eq!(key, peer.key.verifying_key().to_bytes());
        assert!(matches!(
            peer.destination(&value),
            Err(Error::Invalid("cannot_connect_this_device"))
        ));
        for invalid in [
            value.replace("@29991@", "@0@"),
            value.replace(ip, "hostname"),
            format!("{value}@"),
            value.replace("@29991@", &format!("@{}1@", "0".repeat(128))),
        ] {
            assert!(local.destination(&invalid).is_err());
        }
    }
}

#[test]
fn failed_grant_or_resume_updates_restore_memory_storage_and_startup() {
    let storage = Arc::new(Storage::default());
    let device = Device {
        identity: Identity::new([1; 32]),
        store: storage.clone(),
        state: Mutex::new(State::default()),
    };
    let code = crypto::encode(&[2; 32]);
    device.remember(&code, 1, 1).unwrap();
    let before = storage.bytes.lock().unwrap().clone();
    storage.fail_write.store(true, Ordering::SeqCst);
    assert!(device.resume("127.0.0.1", "").is_err());
    assert!(!storage.startup.load(Ordering::SeqCst));
    assert_eq!(device.snapshot().unwrap().resume, "");
    assert_eq!(*storage.bytes.lock().unwrap(), before);

    storage.fail_write.store(false, Ordering::SeqCst);
    device.resume("127.0.0.1", "").unwrap();
    let before = storage.bytes.lock().unwrap().clone();
    storage.fail_write.store(true, Ordering::SeqCst);
    assert!(device.revoke(&code).is_err());
    assert!(device.expire(i64::MAX).is_err());
    assert!(device.remember(&crypto::encode(&[3; 32]), 1, 1).is_err());
    assert!(storage.startup.load(Ordering::SeqCst));
    let snapshot = device.snapshot().unwrap();
    assert_eq!(snapshot.resume, "127.0.0.1");
    assert_eq!(snapshot.devices.len(), 1);
    assert!(snapshot.devices.contains_key(&code));
    assert_eq!(*storage.bytes.lock().unwrap(), before);

    storage.fail_write.store(false, Ordering::SeqCst);
    storage.fail_startup.store(true, Ordering::SeqCst);
    assert!(device.resume("", "").is_err());
    assert_eq!(device.snapshot().unwrap(), snapshot);
    assert_eq!(*storage.bytes.lock().unwrap(), before);
    storage.fail_startup.store(false, Ordering::SeqCst);
    device.revoke(&code).unwrap();
    assert!(!storage.startup.load(Ordering::SeqCst));
    assert!(device.snapshot().unwrap().devices.is_empty());
}

#[test]
fn trusted_peers_revoke_and_expire_independently() {
    use netgo_domain::{CAP_INPUT, CAP_VIEW};
    let storage = Arc::new(Storage::default());
    let device = Device::new(storage.clone()).unwrap();
    let a = crypto::encode(&[2; 32]);
    let b = crypto::encode(&[3; 32]);
    let control = CAP_VIEW | CAP_INPUT;
    assert!(device.resume(AUTO_ADDRESS, "").is_err());
    let expires = device.remember(&a, CAP_VIEW, 30).unwrap();
    assert!(device.resume(AUTO_ADDRESS, "192.0.2.1@29991").is_err());
    device.resume(AUTO_ADDRESS, "").unwrap();
    device.remember(&b, control, 1).unwrap();
    let state = device.snapshot().unwrap();
    assert_eq!(state.resume, AUTO_ADDRESS);
    let stop_a = Arc::new(CancellationToken::new());
    let stop_b = Arc::new(CancellationToken::new());
    assert_eq!(state.devices[&a].expires, expires);
    assert!(device.track_grant(&a, control, expires, &stop_a).is_err());
    device.track_grant(&a, CAP_VIEW, expires, &stop_a).unwrap();
    device
        .track_grant(&b, CAP_VIEW, state.devices[&b].expires, &stop_b)
        .unwrap();
    storage.fail_write.store(true, Ordering::SeqCst);
    assert!(device.revoke(&a).is_err());
    assert!(!stop_a.is_cancelled());
    storage.fail_write.store(false, Ordering::SeqCst);
    device.revoke(&a).unwrap();
    assert!(stop_a.is_cancelled());
    assert!(device.track_grant(&a, CAP_VIEW, expires, &stop_a).is_err());
    assert!(!stop_b.is_cancelled());
    assert!(storage.startup.load(Ordering::SeqCst));
    assert_eq!(device.snapshot().unwrap().resume, AUTO_ADDRESS);
    assert!(device.expire(state.devices[&b].expires).unwrap());
    assert!(stop_b.is_cancelled());
    assert!(!storage.startup.load(Ordering::SeqCst));
    assert!(device.snapshot().unwrap().resume.is_empty());
}
