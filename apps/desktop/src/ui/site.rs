mod panel;

use super::*;
use netgo_core::{Status, client::MAX_PROFILE};
use netgo_domain::RemoteHostPage;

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
                    .spawn(async move { runtime.execute(json!({"operation":"status"})).await })
                    .await;
                if this
                    .update(cx, |this, cx| {
                        // A mutation may have started and completed while IPC was in flight.
                        if this.quitting || this.pending || revision != this.site_revision {
                            return;
                        }
                        match result {
                            Ok(Ok(value)) => {
                                let recovered = this.service_down;
                                this.service_down = false;
                                let changed = value["profiles_revision"].as_u64()
                                    != Some(this.site_status.profiles_revision);
                                if recovered || changed {
                                    this.site_error.clear();
                                    this.load_profiles(cx);
                                }
                                this.set_status(value, cx);
                            }
                            _ if !this.service_down => {
                                this.service_lost();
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
    fn stop_site_sessions(&mut self) {
        if self
            .viewer
            .as_ref()
            .is_some_and(|job| job.context.site.is_some())
        {
            self.end_view();
            self.transfers.clear();
        }
        if self
            .sharing
            .as_ref()
            .is_some_and(|job| job.context.site.is_some())
        {
            self.sharing.take();
            self.sharing_state = SessionState::default();
        }
        self.unattended = false;
    }
    fn service_lost(&mut self) {
        self.service_down = true;
        self.hosts.clear();
        self.next_host.clear();
        self.site_status = Status::default();
        self.stop_site_sessions();
    }
    fn set_status(&mut self, value: Value, cx: &mut Context<Self>) {
        let Ok(status) = serde_json::from_value::<Status>(value) else {
            self.service_lost();
            self.site_error = "站点状态格式无效".into();
            cx.notify();
            return;
        };
        let connected = self.site_connected();
        // The agent may have kept a different site connected while the UI was closed.
        if !matches!(status.state.as_str(), "disconnected" | "failed")
            && !status.site_id.is_empty()
            && status.site_id != self.selected
        {
            self.select_site(status.site_id.clone());
        }
        let previous = std::mem::replace(&mut self.site_status, status);
        let current = &self.site_status;
        let replaced =
            previous.generation != current.generation || previous.site_id != current.site_id;
        let changed = replaced
            || previous.state != current.state
            || previous.error != current.error
            || previous.path != current.path
            || previous.data.rx != current.data.rx
            || previous.data.tx != current.data.tx
            || previous.data.stats_stale != current.data.stats_stale
            || previous.data.peers != current.data.peers
            || previous.data.total_rx != current.data.total_rx
            || previous.data.total_tx != current.data.total_tx;
        if replaced || (previous.remote_active && !current.remote_active) {
            self.stop_site_sessions();
        }
        if replaced || !self.site_connected() {
            self.hosts.clear();
            self.next_host.clear();
        }
        if self.site_connected() && (replaced || !connected) && !self.pending {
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
        request: Value,
        cx: &mut Context<Self>,
        apply: impl FnOnce(&mut Self, Value, &mut Context<Self>) + 'static,
    ) {
        if self.pending {
            return;
        }
        self.site_revision += 1;
        self.pending = true;
        self.site_error.clear();
        cx.notify();
        let runtime = self.runtime.clone();
        cx.spawn(async move |this, cx| {
            let result = netgo_core::runtime()
                .spawn(async move { runtime.execute(request).await })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.pending = false;
                match result {
                    Ok(Ok(value)) => {
                        this.service_down = false;
                        apply(this, value, cx);
                    }
                    Ok(Err(error)) => {
                        if error.to_string() == "network_service_unavailable" {
                            this.service_lost();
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
        self.request(json!({"operation":"profiles"}), cx, |this, value, cx| {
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
                        this.select_site(id);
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
        let request = json!({
            "operation": "connect", "site": self.selected, "alias": alias, "password": password,
            "internet": self.internet, "remember": self.remember, "replace": self.replace_session,
        });
        self.request(request, cx, |this, value, cx| {
            this.replace_session = false;
            this.set_status(value, cx);
        });
    }
    pub(super) fn load_hosts(&mut self, more: bool, cx: &mut Context<Self>) {
        if !self.site_connected() || (more && self.next_host.is_empty()) {
            return;
        }
        let after = if more {
            self.next_host.clone()
        } else {
            String::new()
        };
        let path = if more {
            format!("/netgo/v3/remote?after={after}")
        } else {
            "/netgo/v3/remote".into()
        };
        self.request(
            json!({"operation":"remote_command","site":self.selected,"method":"GET","path":path}),
            cx,
            move |this, value, _| {
                let page = serde_json::from_value::<RemoteHostPage>(value)
                    .ok()
                    .filter(|page| page.valid_after(&after));
                let Some(page) = page else {
                    this.site_error = human("remote_invalid_page");
                    return;
                };
                if !more {
                    this.hosts.clear();
                }
                this.next_host = page.merge_into(&mut this.hosts);
            },
        );
    }

    fn start_service(&mut self, cx: &mut Context<Self>) {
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
        let request = json!({"operation":"import","profile":profile,"trusted":changed});
        self.reset_credentials(window, cx);
        self.request(request, cx, move |this, _, cx| {
            this.review = None;
            this.show_import = false;
            this.select_site(id);
            this.load_profiles(cx);
        });
    }
    fn reset_credentials(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for input in [&self.alias, &self.password] {
            input.update(cx, |field, cx| field.set_value("", window, cx));
        }
    }
    fn select_site(&mut self, id: String) {
        self.site_revision += 1;
        if self.selected != id {
            self.stop_site_sessions();
        }
        self.site_error.clear();
        self.selected_host.clear();
        self.group = devices::Group::All;
        self.selected = id;
        self.hosts.clear();
        self.next_host.clear();
        self.replace_session = false;
        self.internet = false;
        self.remember = false;
        self.unattended = false;
    }
}
