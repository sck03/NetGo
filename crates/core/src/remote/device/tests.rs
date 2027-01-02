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

#[test]
fn a_missing_registry_is_fresh_but_unsupported_saved_records_are_rejected() {
    assert_eq!(State::load(None).unwrap().version, STATE_VERSION);
    for version in [None, Some(0), Some(3), Some(999)] {
        let mut stored = serde_json::to_value(State::default()).unwrap();
        if let Some(version) = version {
            stored["version"] = version.into();
        } else {
            stored.as_object_mut().unwrap().remove("version");
        }
        assert!(matches!(
            State::load(Some(serde_json::to_vec(&stored).unwrap())),
            Err(Error::Invalid("direct_grants_incompatible"))
        ));
    }
}

#[test]
fn corrupt_authorizations_do_not_replace_valid_installation_data() {
    let peer = crypto::encode(&[18; 32]);
    let empty = State::load(None).unwrap();
    let mut saved = serde_json::to_value(&empty).unwrap();
    let bad = |v: &serde_json::Value| {
        assert!(matches!(
            State::load(Some(serde_json::to_vec(v).unwrap())),
            Err(Error::Invalid("direct_grants_incompatible"))
        ));
    };
    saved["resume"] = AUTO_ADDRESS.into();
    saved["mapping"] = "192.0.2.1@29991".into();
    bad(&saved);
    saved["mapping"] = "".into();
    saved["resume"] = "0.0.0.0".into();
    bad(&saved);
    saved["resume"] = "".into();
    saved["devices"][&peer] = serde_json::json!({"issued":10, "expires":40, "caps":1});
    bad(&saved);
    saved["devices"] = serde_json::json!({});
    saved["password"] = serde_json::json!({"caps":1, "verifier":"$argon2id"});
    bad(&saved);
    saved["password"] = serde_json::Value::Null;
    saved["last_access"] = serde_json::json!({"peer":peer, "approval":"manual","caps":0,"at":100});
    bad(&saved);

    struct MissingIdentity(Vec<u8>);
    impl DeviceStore for MissingIdentity {
        fn read(&self, key: &str) -> Result<Option<Vec<u8>>> {
            Ok((key == "devices").then(|| self.0.clone()))
        }
        fn write(&self, _: &str, _: &[u8]) -> Result<()> {
            panic!("must not replace a missing identity")
        }
    }
    let store = MissingIdentity(serde_json::to_vec(&empty).unwrap());
    assert!(matches!(
        Device::new(Arc::new(store)),
        Err(Error::Invalid("direct_identity_corrupt"))
    ));
}

#[test]
fn narrowing_keeps_the_deadline_and_renewal_cannot_restore_revoked_permissions() {
    let device = Device::new(Arc::new(Storage::default())).unwrap();
    let peer = crypto::encode(&[2; 32]);
    let expires = device.remember(&peer, 3, 7).unwrap();
    let stop = Arc::new(CancellationToken::new());
    device.track_grant(&peer, 3, expires, &stop).unwrap();
    device.edit_grant(&peer, 1, None).unwrap();
    assert!(stop.is_cancelled());
    assert_eq!(
        device.permits(&peer, 1, now().timestamp()).unwrap(),
        Some(expires)
    );
    assert!(device.edit_grant(&peer, 3, Some(30)).is_err());
    assert!(device.edit_grant(&peer, 1, Some(2)).is_err());
    device.edit_grant(&peer, 1, Some(30)).unwrap();
    assert!(device.snapshot().unwrap().devices[&peer].expires > expires);
    device.revoke(&peer).unwrap();
    assert!(device.edit_grant(&peer, 1, Some(30)).is_err());
}

#[test]
fn password_only_resume_verification_and_revocation_are_atomic() {
    let storage = Arc::new(Storage::default());
    let device = Device::new(storage.clone()).unwrap();
    let password = "this is a local test only";
    for weak in [
        "短密码",
        "aaaaaaaaaaaa",
        " leading space",
        "a long\npassword",
    ] {
        assert!(validate_access_password(weak).is_err());
    }
    device.set_access_password(password, 1).unwrap();
    device.resume(AUTO_ADDRESS, "").unwrap();
    let snapshot = device.snapshot().unwrap();
    assert!(snapshot.devices.is_empty());
    assert_eq!(snapshot.password_caps, Some(1));
    assert!(crate::remote::recovery::Target::saved(&snapshot, None).is_some());
    let stored = storage.bytes.lock().unwrap().clone();
    assert!(!String::from_utf8_lossy(&stored).contains(password));
    assert!(!serde_json::to_string(&snapshot).unwrap().contains("argon2"));
    let loaded = State::load(Some(stored)).unwrap();
    assert!(loaded.unattended());
    *device.state.lock().unwrap() = loaded;
    let stop = Arc::new(CancellationToken::new());
    assert_eq!(
        device
            .admit_password(password.as_bytes(), 3, &stop)
            .unwrap(),
        1
    );
    let peer = crypto::encode(&[9; 32]);
    device.remember(&peer, 1, 1).unwrap();
    device.revoke(&peer).unwrap();
    assert!(!stop.is_cancelled());
    storage.fail_write.store(true, Ordering::SeqCst);
    assert!(device.disable_access_password().is_err());
    assert!(storage.startup.load(Ordering::SeqCst));
    assert!(!stop.is_cancelled());
    storage.fail_write.store(false, Ordering::SeqCst);
    device
        .set_access_password("changed local test only", 3)
        .unwrap();
    assert!(stop.is_cancelled());
    let other = Arc::new(CancellationToken::new());
    assert!(matches!(
        device.admit_password(password.as_bytes(), 3, &other),
        Err(Error::Unavailable("remote_password_failed"))
    ));
    assert!(matches!(
        device.admit_password(password.as_bytes(), 3, &other),
        Err(Error::Unavailable("remote_password_limited"))
    ));
    device.disable_access_password().unwrap();
    assert!(!storage.startup.load(Ordering::SeqCst));
    assert!(device.snapshot().unwrap().resume.is_empty());
}

#[test]
fn a_full_registry_with_password_and_last_access_fits_the_windows_vault() {
    let storage = Arc::new(Storage::default());
    let device = Device::new(storage.clone()).unwrap();
    device
        .set_access_password("this is a local test only", 63)
        .unwrap();
    for index in 0..MAX_TRUSTED {
        device
            .remember(&crypto::encode(&[index as u8 + 1; 32]), 63, 30)
            .unwrap();
    }
    assert!(device.remember(&crypto::encode(&[99; 32]), 63, 30).is_err());
    device
        .resume("2001:db8:1:2:3:4:5:6", "2001:db8:1:2:3:4:5:7@29991")
        .unwrap();
    device
        .record_access(crypto::encode(&[3; 32]), DirectApproval::Password, 63)
        .unwrap();
    assert!(storage.bytes.lock().unwrap().len() <= 2560);
}
