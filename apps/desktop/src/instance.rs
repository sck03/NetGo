//! Own the workbench before opening the vault. The only interprocess signal
//! is a request to reveal the existing window in this user's data directory.
use crate::Edition;
use notify::{RecommendedWatcher, RecursiveMode, Watcher};
use std::{
    fs::{self, File, TryLockError},
    io,
    path::Path,
};
use tokio::sync::mpsc;

pub struct Owner {
    _watcher: RecommendedWatcher,
    _lock: File,
}

pub type Instance = (Owner, mpsc::Receiver<()>);

// Directory notifications can arrive while CreateDirectoryW still owns the
// new directory. Retry on the watcher thread, never on GPUI's event loop.
// Only remove an empty marker and never hold up a background launch.
fn consume_signal(signal: &Path) -> bool {
    for delay in [0, 2, 8, 32, 128] {
        if delay != 0 {
            std::thread::sleep(std::time::Duration::from_millis(delay));
        }
        match fs::remove_dir(signal) {
            Ok(()) => return true,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return false,
            Err(_) => {}
        }
    }
    // Foreground activation is still valid when a scanner holds the marker.
    signal.is_dir()
}

pub fn acquire(
    root: &Path,
    edition: Edition,
    foreground: bool,
) -> Result<Option<Instance>, Box<dyn std::error::Error>> {
    // Aliases of a directory resolve to the same lock. Never unlink the lock
    // file, even on clean exit, or two processes could lock different inodes.
    let dir = root.join(format!(".{}.instance", edition.app_id()));
    fs::create_dir_all(&dir)?;
    let dir = dir.canonicalize()?;
    let lock = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join("owner"))?;
    let signal = dir.join("show");
    match lock.try_lock() {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => {
            if foreground
                && let Err(error) = fs::create_dir(&signal)
                && error.kind() != io::ErrorKind::AlreadyExists
            {
                return Err(error.into());
            }
            return Ok(None);
        }
        Err(TryLockError::Error(error)) => return Err(error.into()),
    }

    let (tx, rx) = mpsc::channel(1);
    let wake = move || {
        // Only consume our empty marker. Bursts of launches need one wakeup.
        if consume_signal(&signal) {
            let _ = tx.try_send(());
        }
    };
    let notify = wake.clone();
    let mut watcher =
        notify::recommended_watcher(move |_: notify::Result<notify::Event>| notify())?;
    watcher.watch(&dir, RecursiveMode::NonRecursive)?;
    wake(); // A second process may have arrived before the watcher was armed.
    Ok(Some((
        Owner {
            _watcher: watcher,
            _lock: lock,
        },
        rx,
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn foreground_process() {
        if let Some(root) = std::env::var_os("NETGO_TEST_INSTANCE_ROOT") {
            assert!(
                acquire(Path::new(&root), Edition::Remote, true)
                    .unwrap()
                    .is_none()
            );
        }
    }

    #[tokio::test]
    async fn foreground_process_wakes_a_background_instance_repeatedly() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../.cache/tests/desktop-instance")
            .join(netgo_domain::crypto::id());
        let (_owner, mut events) = acquire(&root, Edition::Remote, false).unwrap().unwrap();
        for _ in 0..3 {
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .env("NETGO_TEST_INSTANCE_ROOT", &root)
                .args(["--exact", "instance::tests::foreground_process"])
                .stdout(std::process::Stdio::null())
                .status()
                .unwrap();
            assert!(status.success());
            assert_eq!(
                tokio::time::timeout(std::time::Duration::from_secs(4), events.recv())
                    .await
                    .unwrap(),
                Some(())
            );
        }
    }

    #[tokio::test]
    async fn repeated_launch_wakes_only_the_same_workbench_and_exit_releases_lock() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../.cache/tests/desktop-instance")
            .join(netgo_domain::crypto::id());
        let (owner, mut wake) = acquire(&root, Edition::Remote, false).unwrap().unwrap();
        let (_full, mut other) = acquire(&root, Edition::Full, true).unwrap().unwrap();
        assert!(acquire(&root, Edition::Remote, false).unwrap().is_none());
        assert!(wake.try_recv().is_err());
        assert!(
            acquire(&root.join("."), Edition::Remote, true)
                .unwrap()
                .is_none()
        );
        assert_eq!(
            tokio::time::timeout(std::time::Duration::from_secs(4), wake.recv())
                .await
                .unwrap(),
            Some(())
        );
        assert!(other.try_recv().is_err());
        drop(owner);
        assert!(acquire(&root, Edition::Remote, true).unwrap().is_some());
    }
}
