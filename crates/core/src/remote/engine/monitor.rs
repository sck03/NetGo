//! Run blocking control callbacks away from media. The owner must outlive them.
use netgo_domain::Result;
use std::{sync::mpsc as blocking, thread, time::Duration};
use tokio::sync::mpsc;

pub(super) struct Monitor<T> {
    stop: blocking::Sender<()>,
    updates: mpsc::Receiver<Result<T>>,
    worker: Option<thread::JoinHandle<()>>,
}

impl<T: Send + 'static> Monitor<T> {
    /// Successful heartbeats do not carry a payload. Only queue meaningful updates.
    pub(super) fn start(mut poll: impl FnMut() -> Result<Option<T>> + Send + 'static) -> Self {
        let (stop, stopped) = blocking::channel();
        let (tx, updates) = mpsc::channel(1);
        let worker = thread::spawn(move || {
            while !tx.is_closed() {
                if let Some(update) = poll().transpose()
                    && tx.blocking_send(update).is_err()
                {
                    break;
                }
                if stopped.recv_timeout(Duration::from_secs(3))
                    != Err(blocking::RecvTimeoutError::Timeout)
                {
                    break;
                }
            }
        });
        Self {
            stop,
            updates,
            worker: Some(worker),
        }
    }

    pub(super) async fn next(owner: &mut Option<Self>) -> Option<Result<T>> {
        match owner {
            Some(monitor) => monitor.updates.recv().await,
            None => std::future::pending().await,
        }
    }
}

impl<T> Drop for Monitor<T> {
    fn drop(&mut self) {
        // Wake both a blocked sender and a worker between control calls.
        self.updates.close();
        let _ = self.stop.send(());
        if let Some(worker) = self.worker.take() {
            let _ = tokio::task::block_in_place(|| worker.join());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use netgo_domain::Error;

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn reports_errors_and_joins_before_releasing_context() {
        let (released, mut done) = tokio::sync::oneshot::channel::<()>();
        let mut monitor = Some(Monitor::<()>::start(move || {
            let _guard = &released;
            Err(Error::Forbidden)
        }));
        assert!(matches!(
            Monitor::next(&mut monitor).await,
            Some(Err(Error::Forbidden))
        ));
        drop(monitor);
        assert!(matches!(
            done.try_recv(),
            Err(tokio::sync::oneshot::error::TryRecvError::Closed)
        ));
    }
}
