mod panel;

use super::*;
use netgo_core::{
    Status,
    client::{ClientRequest, MAX_PROFILE},
};

impl Workspace {
    fn site_running(&self) -> bool {
        !matches!(self.site_status.state.as_str(), "disconnected" | "failed")
    }

    pub(super) fn site_connected(&self) -> bool {
        !self.service_down
            && !self.selected.is_empty()
            && self.site_status.remote_ready
            && self.site_status.site_id == self.selected
    }
    pub(super) fn observe_site(&self, cx: &mut Context<Self>) {
        let runtime = self.runtime.clone();
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_secs(2))
                    .await;
                let Ok((poll, revision)) = this.update(cx, |this, _| {
                    (!this.pending && !this.quitting, this.site_revision)
                }) else {
                    break;
                };
                if !poll {
                    continue;
                }
                let runtime = runtime.clone();
                let result = netgo_core::runtime()
                    .spawn(async move { runtime.execute_request(ClientRequest::Status).await })
                    .await;
                if this
                    .update(cx, |this, cx| {
                        // A mutation may have started and completed while IPC was in flight.
                        if this.quitting || this.pending || revision != this.site_revision {
                            return;
                        }
                        match result {
                            Ok(Ok(value)) => {
                                let changed = value["profiles_revision"].as_u64()
                                    != Some(this.site_status.profiles_revision);
                                if this.service_down || changed {
                                    this.site_error.clear();
                                    this.load_profiles(cx);
                                }
                                this.set_status(value, cx);
                            }
                            _ if !this.service_down => {
                                this.service_lost(cx);
                                cx.notify();
                            }
                            _ => {}
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
    }
    fn stop_site_sessions(&mut self, cx: &mut Context<Self>) {
        if self
            .viewer
            .as_ref()
            .is_some_and(|job| job.context.site.is_some())
        {
            self.end_view();
        }
        if self
            .sharing
            .as_ref()
            .is_some_and(|job| job.context.site.is_some())
        {
            self.sharing.take();
            self.sharing_state = SessionState::default();
            self.retry_sharing("remote_site_disconnected", cx);
            self.sync_tray();
        }
        self.unattended = false;
    }
    fn service_lost(&mut self, cx: &mut Context<Self>) {
        self.service_down = true;
        self.reset_hosts();
        self.site_status = Status::default();
        self.stop_site_sessions(cx);
    }
    fn set_status(&mut self, value: Value, cx: &mut Context<Self>) {
        let Ok(status) = serde_json::from_value::<Status>(value) else {
            self.service_lost(cx);
            self.site_error = "站点状态格式无效".into();
            cx.notify();
            return;
        };
        let connected = self.site_connected();
        let recovered = std::mem::take(&mut self.service_down);
        // The agent may have kept a different site connected while the UI was closed.
        if !matches!(status.state.as_str(), "disconnected" | "failed")
            && !status.site_id.is_empty()
            && status.site_id != self.selected
        {
            self.select_site(status.site_id.clone(), cx);
        }
        let previous = std::mem::replace(&mut self.site_status, status);
        let current = &self.site_status;
        let replaced =
            previous.generation != current.generation || previous.site_id != current.site_id;
        let changed = replaced
            || previous.state != current.state
            || previous.error != current.error
            || previous.remote_active != current.remote_active
            || previous.remote_ready != current.remote_ready
            || previous.path != current.path
            || previous.data.rx != current.data.rx
            || previous.data.tx != current.data.tx
            || previous.data.stats_stale != current.data.stats_stale
            || previous.data.peers != current.data.peers
            || previous.data.total_rx != current.data.total_rx
            || previous.data.total_tx != current.data.total_tx;
        if replaced || (previous.remote_active && !current.remote_active) {
            self.stop_site_sessions(cx);
            self.reset_hosts();
        } else if !self.site_connected() {
            self.inventory.cancel();
        }
        self.observe_path(cx);
        let ready = self.site_connected() && (replaced || !connected);
        if (recovered || ready)
            && matches!(
                self.recovery.target(),
                Some(netgo_core::remote::recovery::Target::Site(_))
            )
        {
            self.wake_recovery(cx);
        }
        if ready && !self.pending {
            self.load_hosts(false, cx);
        }
        if previous.state != self.site_status.state
            || (changed && matches!(self.page, Page::Site | Page::Devices))
            || connected != self.site_connected()
            || replaced
        {
            cx.notify();
        }
    }
    // Site mutations are serialized. Poll results never supersede an in-flight action.
    fn request(
        &mut self,
        request: ClientRequest,
        cx: &mut Context<Self>,
        apply: impl FnOnce(&mut Self, Value, &mut Context<Self>) + 'static,
    ) {
        if self.pending {
            return;
        }
        let restoring = matches!(&request, ClientRequest::RestoreSharing { .. });
        let discovering = matches!(&request, ClientRequest::Profiles);
        if matches!(
            &request,
            ClientRequest::Connect { .. }
                | ClientRequest::Restore { .. }
                | ClientRequest::Disconnect
                | ClientRequest::Forget { .. }
                | ClientRequest::Import { .. }
        ) {
            self.cancel_site_recovery();
        }
        let ticket = self.recovery.ticket();
        self.site_revision += 1;
        self.pending = true;
        self.site_error.clear();
        cx.notify();
        let runtime = self.runtime.clone();
        cx.spawn(async move |this, cx| {
            let result = netgo_core::runtime()
                .spawn(async move { runtime.execute_request(request).await })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.pending = false;
                if this.quitting || (restoring && !this.recovery.current(ticket)) {
                    cx.notify();
                    return;
                }
                match result {
                    Ok(Ok(value)) => {
                        let recovered = std::mem::take(&mut this.service_down);
                        apply(this, value, cx);
                        if recovered
                            && discovering
                            && this.recovery.current(ticket)
                            && matches!(
                                this.recovery.target(),
                                Some(netgo_core::remote::recovery::Target::Site(_))
                            )
                        {
                            this.wake_recovery(cx);
                        }
                    }
                    Ok(Err(error)) => {
                        if error.to_string() == "network_service_unavailable" {
                            this.service_lost(cx);
                        } else if restoring
                            && !matches!(error, netgo_domain::Error::Conflict)
                            && !netgo_core::remote::recovery::retryable(&error.to_string())
                        {
                            this.cancel_site_recovery();
                            this.recovery_note =
                                format!("站点恢复已停止 · {}", human(&error.to_string()));
                            this.sync_tray();
                            this.show_main(cx);
                        }
                        this.site_error = human(&error.to_string());
                    }
                    Err(_) => this.site_error = "操作中断，请重试".into(),
                }
                cx.notify();
            });
        })
        .detach();
    }
    pub(super) fn load_profiles(&mut self, cx: &mut Context<Self>) {
        self.request(ClientRequest::Profiles, cx, |this, value, cx| {
            match serde_json::from_value::<Vec<netgo_core::client::ProfileSummary>>(value) {
                Ok(profiles) => {
                    this.profiles = profiles;
                    if !this.profiles.iter().any(|p| p.id == this.selected) {
                        let id = this
                            .profiles
                            .iter()
                            .find(|p| this.site_status.site_id == p.id)
                            .or_else(|| this.profiles.first())
                            .map(|p| p.id.clone())
                            .unwrap_or_default();
                        this.select_site(id, cx);
                    }
                    if this.site_connected() {
                        this.load_hosts(false, cx);
                    }
                }
                Err(_) => this.site_error = "站点列表格式无效".into(),
            }
        });
    }
    fn review_profile(&mut self, bytes: &[u8], cx: &mut Context<Self>) {
        self.review = None;
        if bytes.len() > MAX_PROFILE {
            self.site_error = "站点配置不能超过 1 MiB".into();
        } else {
            match serde_json::from_slice::<Profile>(bytes) {
                Ok(profile) if profile.validate().is_ok() => {
                    self.review = Some(profile);
                    self.site_error.clear();
                }
                _ => self.site_error = "站点配置格式无效".into(),
            }
        }
        cx.notify();
    }
    fn import_file(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let Some(file) = rfd::AsyncFileDialog::new()
                .set_title("导入站点配置")
                .add_filter("NetGo 站点", &["json"])
                .pick_file()
                .await
            else {
                return;
            };
            let bytes = netgo_core::runtime()
                .spawn_blocking(move || {
                    use std::io::Read;
                    let mut bytes = Vec::new();
                    std::fs::File::open(file.path())?
                        .take(MAX_PROFILE as u64 + 1)
                        .read_to_end(&mut bytes)?;
                    Ok::<_, std::io::Error>(bytes)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if let Ok(Ok(bytes)) = bytes {
                    this.review_profile(&bytes, cx);
                } else {
                    this.site_error = "无法读取站点文件".into();
                    cx.notify();
                }
            });
        })
        .detach();
    }
    fn connect_site(&mut self, cx: &mut Context<Self>) {
        let alias = self.value(&self.alias, cx);
        let password = self.value(&self.password, cx);
        let request = ClientRequest::connect(
            self.selected.clone(),
            alias,
            password,
            self.internet,
            self.replace_session,
            self.remember,
        );
        self.request(request, cx, |this, value, cx| {
            this.replace_session = false;
            this.set_status(value, cx);
        });
    }
    pub(super) fn restore_site_login(
        &mut self,
        choice: netgo_core::remote::recovery::SiteResume,
        cx: &mut Context<Self>,
    ) {
        self.request(
            ClientRequest::RestoreSharing {
                site: choice.site,
                binding: choice.binding,
            },
            cx,
            Self::set_status,
        );
    }
    fn start_service(&mut self, cx: &mut Context<Self>) {
        if self.pending || self.quitting || !self.service_down {
            return;
        }
        let service = self.runtime.clone();
        self.site_revision += 1;
        self.pending = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = netgo_core::runtime()
                .spawn_blocking(move || service.start_network())
                .await;
            let _ = this.update(cx, |this, cx| {
                this.pending = false;
                if this.quitting {
                    return;
                }
                match result {
                    Ok(Ok(())) => this.load_profiles(cx),
                    Ok(Err(err)) => this.site_error = human(&err.to_string()),
                    Err(_) => this.site_error = "服务启动中断".into(),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn save_profile(&mut self, changed: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.site_running() || self.pending {
            return;
        }
        let Some(profile) = &self.review else {
            return;
        };
        let id = profile.id.clone();
        let request = ClientRequest::import(profile.clone(), changed);
        self.reset_credentials(window, cx);
        self.request(request, cx, move |this, _, cx| {
            this.review = None;
            this.show_import = false;
            this.select_site(id, cx);
            this.load_profiles(cx);
        });
    }
    fn reset_credentials(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for input in [&self.alias, &self.password] {
            input.update(cx, |field, cx| field.set_value("", window, cx));
        }
    }
    pub(super) fn select_site(&mut self, id: String, cx: &mut Context<Self>) {
        self.site_revision += 1;
        if self.selected != id {
            // Profile discovery may select a default before the saved target
            // has been read. Only invalidate an already armed site here.
            if self.recovery.target().is_some() {
                self.cancel_site_recovery();
            }
            self.stop_site_sessions(cx);
        }
        self.site_error.clear();
        self.reset_hosts();
        self.selected = id;
        self.replace_session = false;
        self.internet = false;
        self.remember = false;
        self.unattended = false;
    }
}
