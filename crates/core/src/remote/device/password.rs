//! Local, opt-in access for pinned direct connections. Never part of a site ticket.
use super::*;
use argon2::{Argon2, PasswordHash, PasswordHasher, PasswordVerifier};
use std::time::{Duration, Instant};

pub const MAX_ACCESS_PASSWORD_BYTES: usize = 256;
const DENIED: &str = "remote_password_failed";

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct PasswordGrant {
    pub(super) caps: u32,
    verifier: String,
}

impl PasswordGrant {
    pub(super) fn valid(&self) -> bool {
        // Accept the format and resource budget written by this release.
        capabilities_valid(self.caps)
            && PasswordHash::new(&self.verifier).is_ok_and(|hash| {
                hash.algorithm == argon2::Algorithm::default().ident()
                    && hash.version == Some(argon2::Version::default().into())
                    && hash.salt.is_some()
                    && hash
                        .hash
                        .is_some_and(|output| output.len() == argon2::Params::DEFAULT_OUTPUT_LEN)
                    && argon2::Params::try_from(&hash.params)
                        .is_ok_and(|params| params == argon2::Params::default())
            })
    }
}

pub fn validate_access_password(value: &str) -> Result<()> {
    if value.len() > MAX_ACCESS_PASSWORD_BYTES
        || value.chars().count() < 12
        || value.trim() != value
        || value.chars().any(char::is_control)
        || value
            .chars()
            .collect::<std::collections::BTreeSet<_>>()
            .len()
            < 6
    {
        return Err(Error::Invalid("remote_password_weak"));
    }
    Ok(())
}

// One limiter per host. Changing a controller identity cannot reset the budget.
#[derive(Clone, Default)]
pub(super) struct Throttle {
    failures: u8,
    after: Option<Instant>,
    verifying: bool,
}

impl Throttle {
    fn begin(&mut self, at: Instant) -> Result<()> {
        if self.verifying || self.after.is_some_and(|after| at < after) {
            return Err(Error::Unavailable("remote_password_limited"));
        }
        self.verifying = true;
        Ok(())
    }
    fn finish(&mut self, success: bool, at: Instant) {
        if success {
            *self = Self::default();
        } else {
            self.verifying = false;
            self.after = Some(at + Duration::from_secs((1u64 << self.failures).min(300)));
            self.failures = (self.failures + 1).min(9);
        }
    }
}

impl Device {
    /// Hash outside the registry lock and call from a blocking worker.
    pub fn set_access_password(&self, password: &str, caps: u32) -> Result<()> {
        validate_access_password(password)?;
        if !capabilities_valid(caps) {
            return Err(Error::Invalid("invalid_direct_capabilities"));
        }
        let verifier = Argon2::default()
            .hash_password(password.as_bytes())
            .map(|hash: PasswordHash| hash.to_string())
            .map_err(|_| Error::Invalid("direct_storage_failed"))?;
        self.replace_password(Some(PasswordGrant { caps, verifier }))
    }

    pub fn disable_access_password(&self) -> Result<()> {
        self.replace_password(None)
    }

    fn replace_password(&self, grant: Option<PasswordGrant>) -> Result<()> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| Error::Invalid("direct_storage_failed"))?;
        let mut next = state.clone();
        next.prune(now().timestamp());
        next.password = grant;
        next.throttle = Throttle::default();
        self.commit(&mut state, next)
    }

    /// Recheck the exact grant under the same lock used by revocation, after
    /// the slow verification. A password never creates a trusted device.
    pub(in crate::remote) fn admit_password(
        &self,
        password: &[u8],
        offered: u32,
        stop: &Arc<CancellationToken>,
    ) -> Result<u32> {
        let lock = || {
            self.state
                .lock()
                .map_err(|_| Error::Invalid("direct_storage_failed"))
        };
        let grant = {
            let mut state = lock()?;
            let grant = state.password.clone().ok_or(Error::Unavailable(DENIED))?;
            state.throttle.begin(Instant::now())?;
            grant
        };
        let accepted = password.len() <= MAX_ACCESS_PASSWORD_BYTES
            && PasswordHash::new(&grant.verifier)
                .is_ok_and(|hash| Argon2::default().verify_password(password, &hash).is_ok());
        let mut state = lock()?;
        if state.password.as_ref() != Some(&grant) {
            return Err(Error::Unavailable(DENIED));
        }
        state.throttle.finish(accepted, Instant::now());
        if !accepted {
            return Err(Error::Unavailable(DENIED));
        }
        let caps = grant.caps & offered;
        if stop.is_cancelled() || !capabilities_valid(caps) {
            return Err(Error::Forbidden);
        }
        state.track(Binding::Password, stop);
        Ok(caps)
    }
}
