//! The connection owns its reservation until every exit, including failed setup.
use super::*;

enum Owner<'a> {
    Controller(&'a ClientOptions),
    Host(&'a HostOptions),
}

pub(super) struct Reservation<'a> {
    owner: Owner<'a>,
    pub(super) id: Option<String>,
    pub(super) reason: &'static str,
}

impl<'a> Reservation<'a> {
    pub(super) fn viewer(options: &'a ClientOptions) -> Self {
        Self {
            owner: Owner::Controller(options),
            id: None,
            reason: "setup_failed",
        }
    }
    pub(super) fn host(options: &'a HostOptions) -> Self {
        Self {
            owner: Owner::Host(options),
            id: None,
            reason: "setup_failed",
        }
    }
    pub(super) fn close(&mut self) {
        let Some(id) = self.id.take() else { return };
        let (callback, context) = match self.owner {
            Owner::Controller(options) => (options.control, options.context),
            Owner::Host(options) => (options.control, options.context),
        };
        // DELETE is idempotent. Native adapters also permit this bounded callback after stop.
        let _ = control(
            callback,
            context,
            "DELETE",
            &format!("/netgo/v3/remote/sessions/{id}"),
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
        if !capabilities_valid(effective) {
            return Err(Error::Forbidden);
        }
        self.set(effective, deadline);
        Ok(effective != previous)
    }
    pub(super) fn set(&self, caps: u32, deadline: u64) {
        self.deadline.store(deadline, Ordering::Release);
        self.caps.store(caps, Ordering::Release);
    }
}
pub(super) struct ActiveContext {
    pub(super) gate: Arc<Gate>,
    pub(super) cap: u32,
}
pub(super) unsafe extern "C" fn active(context: *mut c_void) -> i32 {
    if context.is_null() {
        return 0;
    }
    let context = unsafe { &*(context as *const ActiveContext) };
    i32::from(context.gate.allows(context.cap))
}
pub(super) fn deadline(auth: &Authorization) -> Result<u64> {
    let remaining = auth.session.expires_at.timestamp_millis() - auth.server_unix_ms;
    if remaining <= 0 || remaining > 30000 {
        return Err(Error::Forbidden);
    }
    Ok(crate::clock::millis() + remaining as u64)
}
// This fixed local cleanup command must also work after the capability expires.
unsafe extern "C" fn releasing(_: *mut c_void) -> i32 {
    1
}

pub(super) fn release_input(options: &HostOptions) {
    if let Some(callback) = options.input {
        let text = cstring("{\"type\":\"release\"}");
        tokio::task::block_in_place(|| unsafe {
            callback(
                options.context,
                text.as_ptr(),
                text.as_bytes().len(),
                Some(releasing),
                std::ptr::null_mut(),
            )
        });
    }
}
