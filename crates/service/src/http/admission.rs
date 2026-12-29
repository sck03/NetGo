//! Bound slow body readers separately from blocking database and password work.
use super::*;
use std::sync::{Arc, atomic::Ordering};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

const BODY_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

#[derive(Clone)]
pub(super) struct Boundary {
    pub service: Service,
    pub admission: Arc<Admission>,
}

pub(super) struct Admission {
    requests: Arc<Semaphore>,
    workers: Arc<Semaphore>,
    passwords: Arc<Semaphore>,
}

impl Default for Admission {
    fn default() -> Self {
        Self {
            requests: Arc::new(Semaphore::new(128)),
            workers: Arc::new(Semaphore::new(16)),
            passwords: Arc::new(Semaphore::new(2)),
        }
    }
}

pub(super) struct Work {
    _request: OwnedSemaphorePermit,
    _worker: OwnedSemaphorePermit,
    _password: Option<OwnedSemaphorePermit>,
}

impl Admission {
    pub fn accept(&self) -> Result<OwnedSemaphorePermit> {
        self.requests
            .clone()
            .try_acquire_owned()
            .map_err(|_| Error::Capacity("control_capacity_exceeded"))
    }

    pub fn work(&self, request: OwnedSemaphorePermit, method: &str, path: &str) -> Result<Work> {
        // Account creation and password updates also invoke Argon2.
        let password = (method == "POST"
            && path.starts_with("auth/transactions/")
            && path.ends_with("/complete"))
            || (method == "POST" && path == "admin/users")
            || (method == "PUT" && path.starts_with("admin/users/"));
        let password = password
            .then(|| {
                self.passwords
                    .clone()
                    .try_acquire_owned()
                    .map_err(|_| Error::Capacity("authentication_capacity_exceeded"))
            })
            .transpose()?;
        let worker = self
            .workers
            .clone()
            .try_acquire_owned()
            .map_err(|_| Error::Capacity("control_capacity_exceeded"))?;
        Ok(Work {
            _request: request,
            _worker: worker,
            _password: password,
        })
    }
}

pub(super) async fn body(body: Body) -> Result<axum::body::Bytes> {
    tokio::time::timeout(BODY_TIMEOUT, to_bytes(body, MAX_CONTROL_BODY_BYTES))
        .await
        .map_err(|_| Error::Cancelled)?
        .map_err(|_| Error::Invalid("request_too_large"))
}

pub(super) struct Active(Arc<crate::metrics::Metrics>);
impl Active {
    pub fn start(metrics: Arc<crate::metrics::Metrics>) -> Self {
        metrics.active.fetch_add(1, Ordering::Relaxed);
        Self(metrics)
    }
}
impl Drop for Active {
    fn drop(&mut self) {
        self.0.active.fetch_sub(1, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn cancelled_request_keeps_password_capacity_until_work_really_finishes() {
        let admission = Admission::default();
        let work = admission
            .work(
                admission.accept().unwrap(),
                "POST",
                "auth/transactions/a/complete",
            )
            .unwrap();
        let other = admission
            .work(admission.accept().unwrap(), "POST", "admin/users")
            .unwrap();
        let metrics = Arc::new(crate::metrics::Metrics::default());
        let (started, ready) = tokio::sync::oneshot::channel();
        let (release, wait) = std::sync::mpsc::channel();
        let counter = metrics.clone();
        let task = tokio::task::spawn_blocking(move || {
            let _work = work;
            let _active = Active::start(counter);
            started.send(()).unwrap();
            wait.recv().unwrap();
        });
        ready.await.unwrap();
        task.abort();
        assert!(
            admission
                .work(admission.accept().unwrap(), "PUT", "admin/users/a")
                .is_err()
        );
        assert_eq!(metrics.active.load(Ordering::Relaxed), 1);
        release.send(()).unwrap();
        task.await.unwrap();
        assert_eq!(metrics.active.load(Ordering::Relaxed), 0);
        assert!(
            admission
                .work(admission.accept().unwrap(), "POST", "admin/users")
                .is_ok()
        );
        drop(other);
    }

    #[tokio::test]
    async fn oversized_control_body_is_rejected_before_dispatch() {
        assert!(matches!(
            body(Body::from(vec![0; MAX_CONTROL_BODY_BYTES + 1])).await,
            Err(Error::Invalid("request_too_large"))
        ));
    }
}
