//! Native calls cannot be cancelled. Retire their owners without blocking control.
use std::{
    io,
    sync::{
        Arc, OnceLock,
        atomic::{AtomicUsize, Ordering},
        mpsc::{self, Sender},
    },
    thread::{self, JoinHandle},
    time::Duration,
};

// Includes running, retiring and finished-but-not-yet-joined owners. A stuck
// driver therefore cannot accumulate a new native thread on every reconnect.
const MAX_WORKERS: usize = 8;

pub(super) struct Worker {
    handle: Option<JoinHandle<()>>,
    retired: Sender<JoinHandle<()>>,
}

struct Reaper {
    retired: Sender<JoinHandle<()>>,
    count: Arc<AtomicUsize>,
    limit: usize,
}

impl Reaper {
    fn new(limit: usize) -> io::Result<Self> {
        let (retired, incoming) = mpsc::channel::<JoinHandle<()>>();
        let count = Arc::new(AtomicUsize::new(0));
        let owners = count.clone();
        thread::Builder::new()
            .name("netgo-media-reap".into())
            .spawn(move || {
                let mut pending = Vec::with_capacity(limit);
                loop {
                    let next = if pending.is_empty() {
                        incoming
                            .recv()
                            .map_err(|_| mpsc::RecvTimeoutError::Disconnected)
                    } else {
                        incoming.recv_timeout(Duration::from_millis(20))
                    };
                    match next {
                        Ok(worker) => pending.push(worker),
                        Err(mpsc::RecvTimeoutError::Timeout) => {}
                        Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    }
                    let mut i = 0;
                    while i < pending.len() {
                        if pending[i].is_finished() {
                            let _ = pending.swap_remove(i).join();
                            owners.fetch_sub(1, Ordering::AcqRel);
                        } else {
                            i += 1;
                        }
                    }
                }
                // Every outstanding Worker retains a sender, so disconnection
                // means all handles have already been transferred here.
                for worker in pending {
                    let _ = worker.join();
                    owners.fetch_sub(1, Ordering::AcqRel);
                }
            })?;
        Ok(Self {
            retired,
            count,
            limit,
        })
    }

    fn spawn(&self, name: &str, run: impl FnOnce() + Send + 'static) -> io::Result<Worker> {
        self.count
            .try_update(Ordering::AcqRel, Ordering::Acquire, |count| {
                (count < self.limit).then_some(count + 1)
            })
            .map_err(|_| io::Error::new(io::ErrorKind::WouldBlock, "media worker limit reached"))?;
        match thread::Builder::new().name(name.into()).spawn(run) {
            Ok(handle) => Ok(Worker {
                handle: Some(handle),
                retired: self.retired.clone(),
            }),
            Err(error) => {
                self.count.fetch_sub(1, Ordering::AcqRel);
                Err(error)
            }
        }
    }
}

impl Worker {
    pub(super) fn spawn(name: &str, run: impl FnOnce() + Send + 'static) -> io::Result<Self> {
        static REAPER: OnceLock<Reaper> = OnceLock::new();
        if REAPER.get().is_none() {
            // A temporary thread limit must not disable media for this process.
            // Concurrent initializers only retain the first successful reaper;
            // unused empty reapers exit when their sender is dropped.
            let _ = REAPER.set(Reaper::new(MAX_WORKERS)?);
        }
        REAPER
            .get()
            .expect("media worker reaper initialized")
            .spawn(name, run)
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        if let Some(handle) = self.handle.take() {
            // The reaper only joins completed owners and never executes native
            // code itself. Its queue is logically bounded by the reserved slots.
            let _ = self.retired.send(handle);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocked_owner_retires_without_blocking_and_keeps_its_slot() {
        let reaper = Reaper::new(1).unwrap();
        let (release, blocked) = mpsc::channel();
        let worker = reaper
            .spawn("blocked-media-test", move || {
                blocked.recv().unwrap();
            })
            .unwrap();
        drop(worker);
        assert_eq!(reaper.count.load(Ordering::Acquire), 1);
        assert!(reaper.spawn("excess-media-test", || {}).is_err());
        release.send(()).unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        while reaper.count.load(Ordering::Acquire) != 0 {
            assert!(std::time::Instant::now() < deadline, "owner was not joined");
            thread::sleep(Duration::from_millis(1));
        }
        drop(reaper.spawn("replacement-media-test", || {}).unwrap());
    }
}
