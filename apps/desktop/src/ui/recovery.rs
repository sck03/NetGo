//! GPUI owns one cancellable timer. Selection, identity and retry limits are
//! checked again after blocking desktop / keychain probes return.
use super::*;
use netgo_core::remote::{
    device::{AUTO_ADDRESS, mapping_socket},
    recovery::{SiteResume, SiteStep, Target},
};
use std::time::Duration;

impl Workspace {
    fn saved_target(&self) -> Option<Target> {
        self.login_startup
            .then(|| Target::saved(&self.device_snapshot, self.site_resume.as_ref()))
            .flatten()
    }

    pub(super) fn recovering(&self) -> bool {
        self.recovery_task.is_some() || self.recovery.waiting()
    }

    pub(super) fn wake_recovery(&mut self, cx: &mut Context<Self>) {
        if self.quitting || self.sharing.is_some() || !self.recovering() || !self.recovery.wake() {
            return;
        }
        self.recovery_note = "正在重新检查登录和共享条件…".into();
        self.schedule_recovery(Duration::ZERO, cx);
        cx.notify();
    }

    pub(super) fn cancel_recovery(&mut self) {
        self.recovery.arm(None);
        self.recovery_task = None;
        self.recovery_note.clear();
        self.restored = false;
    }

    pub(super) fn cancel_site_recovery(&mut self) {
        // An explicit site action also supersedes the initial vault lookup,
        // even when no target has been loaded yet.
        if !matches!(self.recovery.target(), Some(Target::Direct { .. })) {
            self.cancel_recovery();
        }
    }

    pub(super) fn reconcile_recovery(&mut self, cx: &mut Context<Self>) {
        if self.recovery.target().is_some()
            && self.recovery.target() != self.saved_target().as_ref()
        {
            if self.restored && self.sharing.is_some() {
                self.stop_sharing(cx);
            } else {
                self.cancel_recovery();
            }
            self.recovery_note = human("sharing_resume_cancelled");
        }
    }

    pub(super) fn arm_active_share(&mut self, cx: &mut Context<Self>) {
        if self.sharing.is_none() || self.share_settings.display != 0 {
            return;
        }
        let saved = self.saved_target().filter(|target| match target {
            Target::Direct { address, mapping } => {
                !self.site_share
                    && address == &self.bind_choice(cx)
                    && mapping == &self.shared_mapping
            }
            Target::Site(site) => {
                self.site_share
                    && SiteResume::new(&self.site_status, self.unattended)
                        .as_ref()
                        .ok()
                        == Some(site)
            }
        });
        self.recovery.arm(saved);
        self.observe_path(cx);
    }

    pub(super) fn restore_sharing(&mut self, resume: bool, cx: &mut Context<Self>) {
        if self.sharing.is_some()
            || self.site_share
            || self.share_settings.display != 0
            || !self.bind.read(cx).value().is_empty()
            || !self.mapping.read(cx).value().is_empty()
        {
            return;
        }
        let Some(target) = self.saved_target() else {
            return;
        };
        match &target {
            Target::Direct { address, mapping } => {
                let bind = self.bind.clone();
                let address = if address == AUTO_ADDRESS {
                    String::new()
                } else {
                    address.clone()
                };
                let field = self.mapping.clone();
                let mapped = if mapping.is_empty() {
                    String::new()
                } else if let Ok(socket) = mapping_socket(mapping) {
                    socket.to_string()
                } else {
                    self.message = human("invalid_direct_mapping");
                    return;
                };
                if self
                    .main_window
                    .update(cx, |_, window, cx| {
                        bind.update(cx, |state, cx| state.set_value(address, window, cx));
                        field.update(cx, |state, cx| state.set_value(mapped, window, cx));
                    })
                    .is_err()
                {
                    self.message = "未能恢复指定的本机地址，请重新选择共享地址".into();
                    return;
                }
            }
            Target::Site(site) => {
                if !resume || self.runtime.remote_only() {
                    return;
                }
                if !self.site_status.site_id.is_empty() && self.site_status.site_id != site.site {
                    self.recovery_note = human("sharing_site_changed");
                    return;
                }
                self.select_site(site.site.clone(), cx);
                self.site_share = true;
            }
        }
        if resume {
            self.set_page(Page::Sharing);
            self.share_settings.allow_display_switch = false;
            self.recovery.arm(Some(target));
            self.recovery_note = "正在检查登录恢复条件…".into();
            self.schedule_recovery(Duration::ZERO, cx);
        }
    }

    pub(super) fn retry_sharing(&mut self, reason: &str, cx: &mut Context<Self>) {
        if self.quitting || self.recovery.target().is_none() || self.sharing.is_some() {
            return;
        }
        let message = human(reason);
        if let Some(delay) = self.recovery.retry(reason) {
            self.recovery_note = format!("{message} · {} 秒后再次检查", delay.as_secs());
            self.schedule_recovery(delay, cx);
        } else if self.recovery.waiting() {
            self.recovery_task = None;
            self.recovery_note = format!("{message} · 等待网络或服务恢复，也可立即重试");
            self.observe_path(cx);
        } else {
            self.recovery_task = None;
            self.restored = false;
            self.recovery_note = format!("自动恢复已暂停 · {message}。请检查后手动开启共享。");
            self.show_main(cx);
        }
        self.sync_tray();
        cx.notify();
    }

    fn schedule_recovery(&mut self, delay: Duration, cx: &mut Context<Self>) {
        let Some(target) = self.recovery.target().cloned() else {
            return;
        };
        self.observe_path(cx);
        let ticket = self.recovery.ticket();
        let runtime = self.runtime.clone();
        self.recovery_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(delay).await;
            let probe = target.clone();
            let result = netgo_core::runtime()
                .spawn_blocking(move || runtime.check_resume(&probe))
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.quitting || !this.recovery.current(ticket) || this.sharing.is_some() {
                    return;
                }
                this.recovery_task = None;
                if this.device_pending || (this.pending && this.site_share) {
                    this.schedule_recovery(Duration::from_secs(1), cx);
                    return;
                }
                let check = result.unwrap_or(Err(netgo_domain::Error::Cancelled));
                if let Err(error) = check.and_then(|_| this.resume_checked(target, cx)) {
                    this.retry_sharing(&error.to_string(), cx);
                }
                this.sync_tray();
                cx.notify();
            });
        }));
        self.sync_tray();
    }

    fn resume_checked(
        &mut self,
        target: Target,
        cx: &mut Context<Self>,
    ) -> netgo_domain::Result<()> {
        use netgo_domain::Error;
        if self.saved_target().as_ref() != Some(&target) || self.share_settings.display != 0 {
            return Err(Error::Invalid("sharing_resume_cancelled"));
        }
        match target {
            Target::Direct { address, mapping } => {
                if self.site_share
                    || self.bind_choice(cx) != address
                    || self.direct_mapping(cx)? != mapping
                {
                    return Err(Error::Invalid("sharing_resume_cancelled"));
                }
            }
            Target::Site(site) => {
                if !self.site_share || self.selected != site.site {
                    return Err(Error::Invalid("sharing_site_changed"));
                }
                if self.service_down {
                    return Err(Error::Unavailable("network_service_unavailable"));
                }
                match site.next(&self.site_status) {
                    SiteStep::Login => {
                        self.retry_sharing("sharing_waiting_network", cx);
                        if self.recovery_task.is_some() {
                            self.restore_site_login(site, cx);
                        }
                        return Ok(());
                    }
                    SiteStep::Wait => return Err(Error::Unavailable("sharing_waiting_network")),
                    SiteStep::Stop(reason) => return Err(Error::Invalid(reason)),
                    SiteStep::Ready => self.unattended = site.unattended,
                }
            }
        }
        self.share_settings.allow_display_switch = false;
        self.open_sharing(cx)?;
        self.restored = true;
        self.recovery_note = "正在重新开启共享…".into();
        Ok(())
    }
}
