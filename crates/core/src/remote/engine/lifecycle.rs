//! The connection owns its reservation until every exit, including failed setup.
use super::*;

pub(super) struct Reservation<'a> {
    owner: &'a dyn Endpoint,
    pub(super) id: Option<String>,
    pub(super) reason: &'static str,
}

impl<'a> Reservation<'a> {
    pub(super) fn new(owner: &'a dyn Endpoint) -> Self {
        Self {
            owner,
            id: None,
            reason: "setup_failed",
        }
    }
    pub(super) fn close(&mut self) {
        let Some(id) = self.id.take() else { return };
        // DELETE is idempotent and allowed during shutdown.
        let _ = self.owner.control(
            "DELETE",
            &format!("/netgo/v4/remote/sessions/{id}"),
            Some(json!({"reason": self.reason})),
            "",
        );
    }
}
impl Drop for Reservation<'_> {
    fn drop(&mut self) {
        self.close();
    }
}

pub(super) fn status(error: &Error) -> &str {
    match error {
        Error::Forbidden | Error::Unauthorized => "remote_view_forbidden",
        Error::Cancelled => "remote_disconnected",
        Error::Transport(_) | Error::Platform(_) => "remote_connect_failed",
        Error::Invalid(code) | Error::Unavailable(code) | Error::Capacity(code)
            if code.starts_with("remote_") =>
        {
            code
        }
        Error::Remote(code) if code.starts_with("remote_") => code,
        Error::Protocol => "protocol_incompatible",
        _ => "remote_failed",
    }
}

pub(super) struct Gate {
    pub(super) caps: AtomicU32,
    pub(super) deadline: AtomicU64,
    pub(super) stop: CancellationToken,
}
impl Gate {
    pub(super) fn new(stop: CancellationToken) -> Arc<Self> {
        Arc::new(Self {
            caps: AtomicU32::new(0),
            deadline: AtomicU64::new(0),
            stop,
        })
    }
    pub(super) fn allows(&self, cap: u32) -> bool {
        !self.stop.is_cancelled()
            && crate::clock::millis() < self.deadline.load(Ordering::Acquire)
            && self.caps.load(Ordering::Acquire) & cap == cap
    }
    // Site renewals may narrow a local decision but must never enlarge it.
    pub(super) fn renew(&self, granted: u32, deadline: u64) -> Result<bool> {
        let previous = self.caps.load(Ordering::Acquire);
        let effective = previous & granted;
        if !capabilities_valid(effective)
            || !self.allows(CAP_VIEW)
            || deadline <= crate::clock::millis()
        {
            return Err(Error::Forbidden);
        }
        self.set(effective, deadline);
        Ok(effective != previous)
    }
    pub(super) fn set(&self, caps: u32, deadline: u64) {
        // Publish a narrowed grant before making the new lifetime visible.
        self.caps.store(caps, Ordering::Release);
        self.deadline.store(deadline, Ordering::Release);
    }
    pub(super) fn check(self: &Arc<Self>, cap: u32) -> Allowed {
        let gate = self.clone();
        Arc::new(move || gate.allows(cap))
    }
}
/// Use the start of the request as a conservative monotonic anchor. A slow
/// control call or an update sitting in a channel cannot lengthen a grant.
pub(super) fn deadline(auth: &Authorization, requested_at: u64) -> Result<u64> {
    let remaining = auth
        .session
        .expires_at
        .timestamp_millis()
        .saturating_sub(auth.server_unix_ms);
    if !(1..=30_000).contains(&remaining) {
        return Err(Error::Forbidden);
    }
    Ok(requested_at.saturating_add(remaining as u64))
}
