//! A saved choice is not a live listener. Every retry must re-check the
//! current desktop, the durable choice and (for sites) the network session.
use super::device::DeviceSnapshot;
use crate::Status;
use netgo_domain::{Error, Result};
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SiteResume {
    pub site: String,
    pub binding: String,
    pub unattended: bool,
}

impl SiteResume {
    pub fn new(status: &Status, unattended: bool) -> Result<Self> {
        if !status.remote_ready || status.site_id.is_empty() || status.host_binding.is_empty() {
            return Err(Error::Invalid("sharing_saved_login_required"));
        }
        Ok(Self {
            site: status.site_id.clone(),
            binding: status.host_binding.clone(),
            unattended,
        })
    }

    pub fn next(&self, status: &Status) -> SiteStep {
        Self::step(&self.site, &self.binding, status)
    }

    /// Re-evaluate under the agent's operation lock. Its state can change
    /// between a desktop poll and a queued automatic login.
    pub(crate) fn step(site: &str, binding: &str, status: &Status) -> SiteStep {
        if binding.is_empty() || site.is_empty() {
            return SiteStep::Stop("sharing_identity_changed");
        }
        if !status.site_id.is_empty() && status.site_id != site {
            return SiteStep::Stop("sharing_site_changed");
        }
        if status.error == "session_ended" {
            return SiteStep::Stop("session_ended");
        }
        if status.state == "disconnecting" {
            return SiteStep::Stop("sharing_resume_cancelled");
        }
        if status.state == "disconnected" {
            // A running agent retains the site on explicit disconnect.
            return if status.site_id.is_empty() && status.error.is_empty() {
                SiteStep::Login
            } else {
                SiteStep::Stop("sharing_resume_cancelled")
            };
        }
        if status.state == "failed" {
            return if retryable(&status.error) {
                SiteStep::Login
            } else {
                SiteStep::Stop("sharing_login_failed")
            };
        }
        if !status.remote_ready {
            return SiteStep::Wait;
        }
        if status.site_id != site || status.host_binding != binding {
            return SiteStep::Stop("sharing_identity_changed");
        }
        SiteStep::Ready
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SiteStep {
    Login,
    Wait,
    Ready,
    Stop(&'static str),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    Direct { address: String, mapping: String },
    Site(SiteResume),
}

impl Target {
    pub fn saved(device: &DeviceSnapshot, site: Option<&SiteResume>) -> Option<Self> {
        match (device.resume.is_empty(), site) {
            (true, Some(site)) => Some(Self::Site(site.clone())),
            (false, None) if device.unattended() => Some(Self::Direct {
                address: device.resume.clone(),
                mapping: device.mapping.clone(),
            }),
            _ => None,
        }
    }
}

pub fn retryable(reason: &str) -> bool {
    matches!(
        reason,
        "remote_disconnected"
            | "remote_site_disconnected"
            | "remote_desktop_locked"
            | "sharing_address_unavailable"
            | "remote_listen_failed"
            | "remote_connect_failed"
            | "remote_transport_timeout"
            | "network_service_unavailable"
            | "network_service_timeout"
            | "network_unavailable"
            | "control_unavailable"
            | "transport_failure"
            | "control_timeout"
            | "sharing_waiting_network"
    )
}

#[derive(Default)]
pub struct Recovery {
    generation: u64,
    target: Option<Target>,
    retries: usize,
    waiting: bool,
    ready_since: Option<Instant>,
}

impl Recovery {
    pub fn target(&self) -> Option<&Target> {
        self.target.as_ref()
    }

    pub fn arm(&mut self, target: Option<Target>) {
        self.generation = self.generation.wrapping_add(1);
        self.target = target;
        self.waiting = false;
        self.retries = 0;
        self.ready_since = None;
    }

    pub fn ticket(&self) -> u64 {
        self.generation
    }

    pub fn current(&self, ticket: u64) -> bool {
        self.target.is_some() && self.generation == ticket
    }

    /// Exhaustion stops the timer but leaves an observable, cancellable target.
    pub fn waiting(&self) -> bool {
        self.waiting
    }

    pub fn wake(&mut self) -> bool {
        if self.target.is_none() || self.ready_since.is_some() {
            return false;
        }
        self.arm(self.target.clone());
        true
    }

    pub fn ready(&mut self) {
        self.waiting = false;
        self.ready_since.get_or_insert_with(Instant::now);
    }

    /// Waiting for the same user to unlock does not attempt capture, login or
    /// binding a socket. Transient operation failures have a finite budget.
    pub fn retry(&mut self, reason: &str) -> Option<Duration> {
        const BACKOFF: [u64; 7] = [1, 2, 5, 10, 20, 40, 60];
        self.target.as_ref()?;
        if self
            .ready_since
            .take()
            .is_some_and(|start| start.elapsed() >= Duration::from_secs(30))
        {
            self.retries = 0;
        }
        if reason == "remote_desktop_locked" {
            return Some(Duration::from_secs(5));
        }
        if !retryable(reason) {
            self.arm(None);
            return None;
        }
        if let Some(&seconds) = BACKOFF.get(self.retries) {
            self.retries += 1;
            return Some(Duration::from_secs(seconds));
        }
        self.waiting = true;
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn connected() -> Status {
        Status {
            site_id: "home".into(),
            host_binding: "identity".into(),
            remote_ready: true,
            state: "connected".into(),
            ..Status::default()
        }
    }

    #[test]
    fn host_recovery_requires_the_same_saved_identity() {
        let mut current = connected();
        let choice = SiteResume::new(&current, false).unwrap();
        assert_eq!(choice.next(&Status::default()), SiteStep::Login);
        current.remote_ready = false;
        assert_eq!(choice.next(&current), SiteStep::Wait);
        current.remote_ready = true;
        assert_eq!(choice.next(&current), SiteStep::Ready);
        current.host_binding = "another".into();
        assert!(matches!(choice.next(&current), SiteStep::Stop(_)));
        current.site_id = "other".into();
        assert!(matches!(choice.next(&current), SiteStep::Stop(_)));
        current.host_binding.clear();
        assert!(SiteResume::new(&current, true).is_err());
    }

    #[test]
    fn host_recovery_does_not_reconnect_a_terminated_lease() {
        let mut current = connected();
        let choice = SiteResume::new(&current, true).unwrap();
        current.remote_ready = false;
        for (state, error) in [
            ("disconnecting", ""),
            ("disconnected", ""),
            ("failed", "session_ended"),
            ("failed", "forbidden"),
            ("failed", "engine_cleanup_failed"),
        ] {
            current.state = state.into();
            current.error = error.into();
            let SiteStep::Stop(reason) = choice.next(&current) else {
                panic!("{state} {error}")
            };
            assert!(!retryable(reason));
        }
        current.error = "control_timeout".into();
        assert_eq!(choice.next(&current), SiteStep::Login);
        assert!(!retryable("session_ended"));
    }

    #[test]
    fn host_recovery_cancels_stale_callbacks_and_bounds_failures() {
        let target = Target::Site(SiteResume::new(&connected(), true).unwrap());
        let mut recovery = Recovery::default();
        recovery.arm(Some(target.clone()));
        let first = recovery.ticket();
        for _ in 0..30 {
            assert!(recovery.retry("remote_desktop_locked").is_some());
        }
        assert_eq!(
            recovery.retry("remote_listen_failed"),
            Some(Duration::from_secs(1))
        );
        recovery.arm(None);
        assert!(!recovery.current(first));
        assert!(recovery.retry("remote_disconnected").is_none());
        recovery.arm(Some(target.clone()));
        assert!(!recovery.current(first));
        for _ in 0..7 {
            recovery.ready();
            assert!(recovery.retry("network_unavailable").is_some());
        }
        let exhausted = recovery.ticket();
        assert!(recovery.retry("network_unavailable").is_none());
        assert!(recovery.waiting());
        assert_eq!(recovery.target(), Some(&target));
        assert!(recovery.wake());
        assert!(!recovery.current(exhausted));
        assert!(!recovery.waiting());
        assert_eq!(
            recovery.retry("network_unavailable"),
            Some(Duration::from_secs(1))
        );
        recovery.ready();
        assert!(!recovery.wake());
        recovery.arm(None);
        assert!(!recovery.wake());
        recovery.arm(Some(target));
        assert!(recovery.retry("forbidden").is_none());
        assert!(!recovery.wake());
        assert!(recovery.target().is_none());
    }
}
