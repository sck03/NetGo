//! Cheap local routing hints. UDP connect performs a route lookup without
//! transmitting anything. A missing default route is not proof that a LAN
//! peer is unreachable, so never suspend lease renewal on this hint alone.
use super::*;
use netgo_core::{
    client::ClientRequest,
    remote::{device::AUTO_ADDRESS, recovery::Target},
};
use std::{
    net::{IpAddr, UdpSocket},
    time::{Duration, SystemTime},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Routes {
    v4: Option<IpAddr>,
    v6: Option<IpAddr>,
    fixed: Option<bool>,
}

impl Routes {
    fn read(fixed: Option<IpAddr>) -> Self {
        fn source(local: &str, destination: &str) -> Option<IpAddr> {
            let socket = UdpSocket::bind(local).ok()?;
            socket.connect(destination).ok()?;
            Some(socket.local_addr().ok()?.ip())
        }
        Self {
            v4: source("0.0.0.0:0", "192.0.2.1:9"),
            v6: source("[::]:0", "[2001:db8::1]:9"),
            fixed: fixed.map(|ip| UdpSocket::bind((ip, 0)).is_ok()),
        }
    }
}

#[derive(Default)]
struct Changes {
    stable: Option<Routes>,
    candidate: Option<Routes>,
}

impl Changes {
    // Require two consecutive samples. A resume also invalidates a route
    // that kept its old IP while the Wi-Fi or gateway changed.
    fn observe(&mut self, next: Routes, resumed: bool) -> bool {
        if self.stable.is_none() || resumed {
            self.stable = Some(next);
            self.candidate = None;
            return resumed;
        }
        if self.stable == Some(next) {
            self.candidate = None;
            return false;
        }
        if self.candidate != Some(next) {
            self.candidate = Some(next);
            return false;
        }
        self.stable = self.candidate.take();
        true
    }
}

impl Workspace {
    fn needs_path_watch(&self) -> bool {
        !self.quitting && (self.recovery.target().is_some() || self.site_status.remote_active)
    }

    /// No polling in an idle remote-only workspace. Only the current, armed
    /// generation can consume a delayed result or replace a listener.
    pub(super) fn observe_path(&mut self, cx: &mut Context<Self>) {
        if self.path_task.is_some() || !self.needs_path_watch() {
            return;
        }
        self.path_task = Some(cx.spawn(async move |this, cx| {
            let mut changes = Changes::default();
            let mut previous = SystemTime::now();
            loop {
                cx.background_executor().timer(Duration::from_secs(2)).await;
                let Ok(Some((ticket, generation, fixed))) = this.update(cx, |this, _| {
                    if !this.needs_path_watch() {
                        this.path_task = None;
                        return None;
                    }
                    let fixed = match this.recovery.target() {
                        Some(Target::Direct { address, .. }) => address.parse().ok(),
                        _ => None,
                    };
                    Some((this.recovery.ticket(), this.site_status.generation, fixed))
                }) else {
                    return;
                };
                let Ok(next) = netgo_core::runtime()
                    .spawn_blocking(move || Routes::read(fixed))
                    .await
                else {
                    continue;
                };
                let now = SystemTime::now();
                let resumed = now
                    .duration_since(previous)
                    .is_ok_and(|d| d >= Duration::from_secs(8));
                previous = now;
                let changed = changes.observe(next, resumed);
                if this
                    .update(cx, |this, cx| {
                        if this.quitting {
                            return;
                        }
                        if changed
                            && this.site_status.remote_active
                            && this.site_status.generation == generation
                        {
                            let runtime = this.runtime.clone();
                            netgo_core::runtime().spawn(async move {
                                let _ = runtime
                                    .execute_request(ClientRequest::NetworkChanged {
                                        available: true,
                                        generation: Some(generation),
                                    })
                                    .await;
                            });
                        }
                        if !this.recovery.current(ticket) {
                            return;
                        }
                        if changed && this.recovering() {
                            this.wake_recovery(cx);
                        } else if changes.stable == Some(next)
                            && this.can_copy_invitation()
                            && let Some(Target::Direct { address, .. }) = this.recovery.target()
                            && if address == AUTO_ADDRESS {
                                next.v4 != this.shared_address.parse().ok()
                            } else {
                                next.fixed == Some(false)
                            }
                        {
                            // Keep an active controller or a pending approval intact.
                            // A fixed address is retried as-is, never widened to '*'.
                            this.sharing.take();
                            this.sharing_state = SessionState::default();
                            this.retry_sharing("sharing_address_unavailable", cx);
                        }
                    })
                    .is_err()
                {
                    return;
                }
            }
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::{Changes, Routes};

    #[test]
    fn routing_hints_debounce_flaps_and_notice_wake_and_fixed_addresses() {
        let a = Routes {
            v4: Some([192, 0, 2, 1].into()),
            v6: None,
            fixed: None,
        };
        let b = Routes {
            v4: Some([192, 0, 2, 2].into()),
            ..a
        };
        let mut changes = Changes::default();
        assert!(!changes.observe(a, false));
        assert!(!changes.observe(b, false));
        assert!(!changes.observe(a, false));
        assert!(!changes.observe(b, false));
        assert!(changes.observe(b, false));
        assert!(!changes.observe(b, false));
        assert!(changes.observe(b, true));
        let fixed = Routes {
            fixed: Some(true),
            ..b
        };
        assert!(!changes.observe(fixed, false));
        assert!(changes.observe(fixed, false));
    }
}
