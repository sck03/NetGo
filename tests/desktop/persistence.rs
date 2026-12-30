use super::{File, Persistence};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

fn root() -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../.cache/tests/desktop-persistence")
        .join(std::process::id().to_string())
        .join(NEXT.fetch_add(1, Ordering::Relaxed).to_string());
    std::fs::create_dir_all(&root).unwrap();
    root
}

#[tokio::test]
async fn concurrent_flushes_keep_the_latest_snapshot_for_each_file() {
    let root = root();
    let store = Persistence::new(root.clone());
    let producer = store.clone();
    let writes = tokio::spawn(async move {
        for revision in 0..128u32 {
            producer.save(File::Preferences, revision.to_le_bytes().to_vec());
            producer.save(File::Favorites, revision.to_be_bytes().to_vec());
            tokio::task::yield_now().await;
        }
    });
    for _ in 0..8 {
        store.flush().await.unwrap();
        tokio::task::yield_now().await;
    }
    writes.await.unwrap();
    store.flush().await.unwrap();
    assert_eq!(
        std::fs::read(root.join("preferences.json")).unwrap(),
        127u32.to_le_bytes()
    );
    assert_eq!(
        std::fs::read(root.join("favorites.json")).unwrap(),
        127u32.to_be_bytes()
    );
    assert!(!store.status().pending);
    assert!(store.status().error.is_none());
}

#[tokio::test]
async fn failed_writes_keep_dirty_data_and_can_be_retried() {
    let parent = root();
    let root = parent.join("data");
    std::fs::write(&root, b"blocked").unwrap();
    let store = Persistence::new(root.clone());
    store.save(File::Preferences, b"first".to_vec());
    assert!(store.flush().await.is_err());
    assert!(store.status().pending && store.status().error.is_some());
    store.save(File::Preferences, b"latest".to_vec());
    std::fs::remove_file(&root).unwrap();
    std::fs::create_dir(&root).unwrap();
    store.flush().await.unwrap();
    assert_eq!(
        std::fs::read(root.join("preferences.json")).unwrap(),
        b"latest"
    );
    assert!(!store.status().pending);
    assert!(store.status().error.is_none());
}
