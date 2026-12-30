//! Bounded, latest-snapshot persistence for presentation-only files.
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tokio::sync::{Mutex as AsyncMutex, watch};

#[derive(Clone, Copy)]
pub(super) enum File {
    Preferences,
    Favorites,
}

impl File {
    fn index(self) -> usize {
        self as usize
    }

    fn name(self) -> &'static str {
        match self {
            Self::Preferences => "preferences.json",
            Self::Favorites => "favorites.json",
        }
    }
}

#[derive(Clone, Default, PartialEq)]
pub(super) struct SaveStatus {
    pub pending: bool,
    pub error: Option<String>,
}

#[derive(Default)]
struct State {
    pending: [Option<Arc<[u8]>>; 2],
    errors: [Option<String>; 2],
    writing: bool,
}

struct Inner {
    root: PathBuf,
    state: Mutex<State>,
    writer: AsyncMutex<()>,
    status: watch::Sender<SaveStatus>,
}

#[derive(Clone)]
pub(super) struct Persistence {
    inner: Arc<Inner>,
    wake: watch::Sender<u64>,
}

impl Persistence {
    pub fn new(root: PathBuf) -> Self {
        let (status, _) = watch::channel(SaveStatus::default());
        let inner = Arc::new(Inner {
            root,
            state: Mutex::new(State::default()),
            writer: AsyncMutex::new(()),
            status,
        });
        let (wake, mut changes) = watch::channel(0u64);
        let worker = inner.clone();
        netgo_core::runtime().spawn(async move {
            while changes.changed().await.is_ok() {
                // A fixed debounce bounds latency even during repeated changes.
                tokio::time::sleep(std::time::Duration::from_millis(120)).await;
                changes.borrow_and_update();
                let _ = worker.flush().await;
            }
        });
        Self { inner, wake }
    }

    pub fn save(&self, file: File, bytes: Vec<u8>) {
        let mut state = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
        state.pending[file.index()] = Some(bytes.into());
        state.errors[file.index()] = None;
        self.inner.publish(&state);
        drop(state);
        self.retry();
    }

    pub fn retry(&self) {
        self.wake
            .send_modify(|revision| *revision = revision.wrapping_add(1));
    }

    pub fn status(&self) -> SaveStatus {
        self.inner.status.borrow().clone()
    }

    pub fn subscribe(&self) -> watch::Receiver<SaveStatus> {
        self.inner.status.subscribe()
    }

    pub async fn flush(&self) -> Result<(), String> {
        self.inner.flush().await
    }
}

impl Inner {
    fn publish(&self, state: &State) {
        let next = SaveStatus {
            pending: state.writing || state.pending.iter().any(Option::is_some),
            error: state.errors.iter().find_map(Clone::clone),
        };
        self.status.send_if_modified(|current| {
            if *current == next {
                return false;
            }
            *current = next;
            true
        });
    }

    async fn flush(&self) -> Result<(), String> {
        // The worker and exit flush share one writer; an older snapshot can
        // never overwrite a newer one after exit reports success.
        let _writer = self.writer.lock().await;
        loop {
            let batch = {
                let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
                if state.pending.iter().all(Option::is_none) {
                    return Ok(());
                }
                state.writing = true;
                let batch = std::mem::take(&mut state.pending);
                for (i, bytes) in batch.iter().enumerate() {
                    if bytes.is_some() {
                        state.errors[i] = None;
                    }
                }
                self.publish(&state);
                batch
            };
            let root = self.root.clone();
            let writes = batch.clone();
            let result = tokio::task::spawn_blocking(move || {
                [File::Preferences, File::Favorites].map(|file| {
                    writes[file.index()].as_ref().and_then(|bytes| {
                        netgo_core::vault::atomic_write(&root.join(file.name()), bytes)
                            .err()
                            .map(|error| format!("{}：{error}", file.name()))
                    })
                })
            })
            .await;
            let errors = result.unwrap_or_else(|error| {
                std::array::from_fn(|i| batch[i].as_ref().map(|_| error.to_string()))
            });
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            state.writing = false;
            for (i, error) in errors.into_iter().enumerate() {
                // A failed older write must not replace the latest queued data.
                if let Some(error) = error
                    && state.pending[i].is_none()
                {
                    state.pending[i] = batch[i].clone();
                    state.errors[i] = Some(error);
                }
            }
            self.publish(&state);
            if let Some(error) = state.errors.iter().find_map(Clone::clone) {
                return Err(error);
            }
        }
    }
}

#[cfg(test)]
#[path = "../../../../tests/desktop/persistence.rs"]
mod tests;
