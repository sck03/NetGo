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
    assert_eq!(device.snapshot().unwrap()["resume"], "");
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
    assert_eq!(snapshot["resume"], "127.0.0.1");
    assert_eq!(snapshot["devices"].as_object().unwrap().len(), 1);
    assert!(snapshot["devices"].get(&code).is_some());
    assert_eq!(*storage.bytes.lock().unwrap(), before);

    storage.fail_write.store(false, Ordering::SeqCst);
    storage.fail_startup.store(true, Ordering::SeqCst);
    assert!(device.resume("", "").is_err());
    assert_eq!(device.snapshot().unwrap(), snapshot);
    assert_eq!(*storage.bytes.lock().unwrap(), before);
    storage.fail_startup.store(false, Ordering::SeqCst);
    device.revoke(&code).unwrap();
    assert!(!storage.startup.load(Ordering::SeqCst));
    assert!(
        device.snapshot().unwrap()["devices"]
            .as_object()
            .unwrap()
            .is_empty()
    );
}
