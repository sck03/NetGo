use super::*;
use netgo_domain::media::PictureSettings;

#[derive(Clone)]
pub(super) struct RecentDirect {
    pub invitation: String,
    pub permissions: u32,
    pub platform: String,
}

/// One viewing attempt's presentation. The memory-only target survives the
/// terminal state; reconnect creates a new session and obtains fresh consent.
#[derive(Default)]
pub(super) struct ViewerPresentation {
    pub context: std::sync::Weak<crate::runtime::Context>,
    target: Option<ViewTarget>,
    recorded: bool,
    pub reason: String,
    pub stats: String,
    pub picture: PicturePresentation,
    pub next_file: String,
    pub files_loaded: bool,
    pub files: Vec<Value>,
    pub transfers: Vec<Value>,
}

#[derive(Clone, PartialEq, Eq)]
struct ViewTarget {
    invitation: String,
    used_password: bool,
    site: Option<(String, String)>,
    caps: u32,
    platform: String,
    account: String,
}

pub(super) struct EndedView {
    pub title: &'static str,
    pub reason: String,
    pub reconnect: Option<&'static str>,
}

impl ViewerPresentation {
    fn finish(&mut self, status: &str) {
        self.reason = human(status);
        self.stats.clear();
        self.picture = PicturePresentation::default();
        self.files.clear();
        self.next_file.clear();
        self.files_loaded = false;
        for task in &mut self.transfers {
            if task["done"] != true {
                task["done"] = true.into();
                task["error"] = "remote_disconnected".into();
            }
        }
    }
}

#[derive(Clone, Default)]
pub(super) struct PicturePresentation {
    pub settings: Option<PictureSettings>,
    pub pending: bool,
}

impl Workspace {
    pub(super) fn end_view(&mut self) {
        self.finish_view(SessionState {
            status: "remote_disconnected".into(),
            finished: true,
            ..SessionState::default()
        });
        self.view.reason = "站点连接已断开或切换，请先重新连接原站点。".into();
    }
    pub(super) fn finish_view(&mut self, mut state: SessionState) {
        self.viewer.take();
        state.capabilities = 0;
        self.view.finish(&state.status);
        self.viewer_state = state;
    }
    pub(super) fn dismiss_view(&mut self) {
        self.viewer.take();
        self.view.finish("remote_disconnected");
        self.viewer_state = SessionState::default();
        self.viewer_window = None;
        self.view.context = std::sync::Weak::new();
        self.view.target = None;
        self.view.reason.clear();
    }
    pub(super) fn viewer_platform(&self) -> &str {
        self.view
            .target
            .as_ref()
            .map_or("", |target| target.platform.as_str())
    }
    pub(super) fn remember_platform(&mut self, platform: &str) {
        if let Some(target) = &mut self.view.target
            && target.site.is_none()
        {
            platform.clone_into(&mut target.platform);
            if let Some(entry) = self
                .recent
                .iter_mut()
                .find(|r| r.invitation == target.invitation)
            {
                platform.clone_into(&mut entry.platform);
            }
        }
    }
    fn reconnect_target(&self) -> Option<&ViewTarget> {
        self.view.target.as_ref().filter(|target| {
            self.viewer.is_none()
                && target.site.as_ref().is_none_or(|(site, _)| {
                    self.selected == *site
                        && self.site_connected()
                        && self.bookmark_account() == target.account
                })
        })
    }
    pub(super) fn ended_view(&self) -> EndedView {
        EndedView {
            title: if self.view.recorded || self.viewer_state.status == "remote_disconnected" {
                "远程会话已结束"
            } else {
                "未能建立远程连接"
            },
            reason: self.view.reason.clone(),
            reconnect: self.reconnect_target().map(|target| {
                if target.used_password {
                    "重新输入密码"
                } else {
                    "重新连接"
                }
            }),
        }
    }
    pub(super) fn reconnect_view(&mut self, cx: &mut Context<Self>) {
        if let Some(target) = self.reconnect_target().cloned() {
            if target.used_password {
                self.retry_with_password(target.invitation, target.caps, cx);
            } else {
                self.connect_view(target, &[], cx);
            }
        }
    }
    pub(super) fn watch(&mut self, job: RemoteJob, viewer: bool, cx: &mut Context<Self>) {
        let expected = Arc::downgrade(&job.context);
        let mut state = job.context.state.subscribe();
        if viewer {
            self.view.context = expected.clone();
            self.view.recorded = false;
            self.view.reason.clear();
            self.viewer = Some(job);
            self.view.next_file.clear();
            self.view.files_loaded = false;
            self.view.stats.clear();
            self.view.picture = PicturePresentation::default();
            self.view.files.clear();
            self.view.transfers.clear();
            self.viewer_state = SessionState::default();
        } else {
            self.sharing = Some(job);
            self.sharing_state = SessionState::default();
        }
        cx.spawn(async move |this, cx| {
            loop {
                // Also observe a job that completed before subscribe().
                let next = state.borrow_and_update().clone();
                let keep = this
                    .update(cx, |this, cx| {
                        let Some(job) = (if viewer { &this.viewer } else { &this.sharing }) else {
                            return false;
                        };
                        if !std::ptr::eq(Arc::as_ptr(&job.context), expected.as_ptr()) {
                            return false;
                        }
                        let events = job.context.take_events();
                        let previous = if viewer {
                            &this.viewer_state
                        } else {
                            &this.sharing_state
                        };
                        let changed = next.status != previous.status
                            || next.capabilities != previous.capabilities
                            || next.input != previous.input
                            || !events.is_empty();
                        if !viewer && !this.quitting {
                            let consent_changed = next.consent.as_ref().map(|v| v.0)
                                != previous.consent.as_ref().map(|v| v.0);
                            let startup_failed = previous.status.is_empty()
                                && next.finished
                                && next.status != "remote_disconnected";
                            if let Some(error) = next.consent_error
                                && next.consent_error != previous.consent_error
                            {
                                this.message = human(error);
                            }
                            if consent_changed || next.status != previous.status {
                                this.refresh_device_settings(cx);
                            }
                            if (startup_failed && this.recovery.target().is_none())
                                || (consent_changed && next.consent.is_some())
                            {
                                this.set_page(Page::Sharing);
                                this.show_main(cx);
                            }
                        }
                        if viewer {
                            if next.status == "remote_connected" && !next.finished {
                                this.record_view(next.capabilities, cx);
                            }
                            if next.capabilities & CAP_VIEW == 0 {
                                this.view.picture = PicturePresentation::default();
                            }
                            if next.capabilities & CAP_DOWNLOAD == 0 {
                                this.view.files.clear();
                                this.view.files_loaded = false;
                                this.view.next_file.clear();
                            }
                            let caps = if next.finished { 0 } else { next.capabilities };
                            for event in events {
                                this.on_event(event, caps, cx);
                            }
                        }
                        if next.finished {
                            this.message = human(&next.status);
                            if viewer {
                                this.finish_view(next);
                            } else {
                                this.sharing.take();
                                this.sharing_state = SessionState::default();
                                this.unattended = false;
                                this.retry_sharing(&next.status, cx);
                            }
                            this.sync_tray();
                            cx.notify();
                            return false;
                        }
                        if viewer {
                            this.viewer_state = next;
                        } else {
                            this.sharing_state = next;
                            if this.share_ready() {
                                this.recovery.ready();
                                if this.restored {
                                    this.recovery_note =
                                        "已恢复共享 · 仅默认屏幕，未授权切屏".into();
                                }
                            }
                        }
                        if !viewer || changed {
                            this.sync_tray();
                            cx.notify();
                        }
                        true
                    })
                    .unwrap_or(false);
                if !keep || state.changed().await.is_err() {
                    break;
                }
            }
        })
        .detach();
    }
    fn on_event(&mut self, value: Value, caps: u32, cx: &mut Context<Self>) {
        if value["action"] == "session.configure" && value["error"].is_string() {
            self.view.picture.pending = false;
        }
        if value["action"] == "input" && value["type"] == "text" && !self.confirm_text(&value, cx) {
            return;
        }
        if let Some(code) = value["error"].as_str().filter(|s| !s.is_empty()) {
            self.message = human(code);
        } else {
            match value["action"].as_str().unwrap_or_default() {
                "session.settings" if caps & CAP_VIEW != 0 => {
                    if let Ok(settings) = serde_json::from_value::<PictureSettings>(value.clone())
                        && settings.validate().is_ok()
                    {
                        self.view.picture = PicturePresentation {
                            settings: Some(settings),
                            pending: false,
                        };
                    }
                }
                "clipboard.get" if caps & CAP_CLIPBOARD != 0 && value["done"] == true => {
                    if let Some(text) = value["text"]
                        .as_str()
                        .filter(|text| netgo_core::remote::input::valid_text(text))
                    {
                        cx.write_to_clipboard(ClipboardItem::new_string(text.to_owned()));
                        self.message = "已复制远程剪贴板内容".into();
                    } else {
                        self.message = human("remote_clipboard_invalid");
                    }
                }
                "clipboard.set" if caps & CAP_CLIPBOARD != 0 && value["done"] == true => {
                    self.message = "剪贴板已发送".into()
                }
                "input" if value["type"] == "text" => self.message = "文字已送达".into(),
                "video.stats" => {
                    self.view.stats = value["summary"].as_str().unwrap_or_default().to_owned();
                    if let Some(count) = value["recoveries"].as_u64().filter(|n| *n > 0) {
                        self.view.stats.push_str(&format!(" · 解码恢复 {count} 次"));
                    }
                }
                "file.list" if caps & CAP_DOWNLOAD != 0 => {
                    self.view.files = value["files"].as_array().cloned().unwrap_or_default();
                    self.view.next_file =
                        value["next_after"].as_str().unwrap_or_default().to_owned();
                    self.view.files_loaded = true;
                }
                _ => {}
            }
        }
        if value["action"] == "upload" || value["action"] == "download" {
            if let Some(row) = self.view.transfers.iter_mut().find(|v| {
                value["transfer_id"].is_number() && v["transfer_id"] == value["transfer_id"]
            }) {
                *row = value;
            } else {
                self.view.transfers.push(value);
                if self.view.transfers.len() > 32
                    && let Some(index) = self.view.transfers.iter().position(|t| t["done"] == true)
                {
                    self.view.transfers.remove(index);
                }
            }
        }
    }
    pub(super) fn start_view(&mut self, host: Option<(String, u32)>, cx: &mut Context<Self>) {
        if self.viewer.is_some() {
            self.raise_view(cx);
            return;
        }
        let invitation = self.value(&self.invitation, cx).trim().to_owned();
        let caps = host.as_ref().map_or(self.requested, |(_, caps)| *caps);
        let platform = host
            .as_ref()
            .and_then(|(id, _)| self.inventory.hosts.iter().find(|row| row.id == *id))
            .map(|row| row.platform.clone())
            .or_else(|| {
                self.recent
                    .iter()
                    .find(|entry| host.is_none() && entry.invitation == invitation)
                    .map(|entry| entry.platform.clone())
            })
            .unwrap_or_default();
        let site = host.map(|(host, _)| (self.selected.clone(), host));
        if site.is_none()
            && self.direct_secret.as_ref().is_some_and(|input| {
                input.read(cx).value().len() > netgo_core::remote::device::MAX_ACCESS_PASSWORD_BYTES
            })
        {
            self.message = human("remote_password_too_long");
            cx.notify();
            return;
        }
        let password = zeroize::Zeroizing::new(
            self.direct_secret
                .take()
                .filter(|_| site.is_none())
                .map(|input| self.value(&input, cx))
                .unwrap_or_default(),
        );
        self.connect_view(
            ViewTarget {
                invitation,
                used_password: !password.is_empty(),
                site,
                caps,
                platform,
                account: self.bookmark_account(),
            },
            password.as_bytes(),
            cx,
        );
    }
    fn connect_view(&mut self, target: ViewTarget, password: &[u8], cx: &mut Context<Self>) {
        match self.runtime.view(
            &target.invitation,
            target
                .site
                .clone()
                .map(|(site, host)| (site, host, self.site_status.generation)),
            target.caps,
            password,
        ) {
            Ok(job) => {
                self.view.target = Some(target);
                self.watch(job, true, cx);
                self.open_session(cx);
                self.message.clear();
            }
            Err(error) => {
                self.message = human(&error.to_string());
                if self.view.target.as_ref() == Some(&target) {
                    self.view.reason = self.message.clone();
                }
            }
        }
        cx.notify();
    }
    fn record_view(&mut self, granted: u32, cx: &App) {
        if granted & CAP_VIEW == 0 {
            return;
        }
        let Some(target) = &mut self.view.target else {
            return;
        };
        if self.view.recorded && target.caps & !granted == 0 {
            return;
        }
        target.caps &= granted;
        if let Some((_, id)) = &target.site {
            if self.view.recorded {
                return;
            }
            self.bookmarks.visited(target.account.clone(), id.clone());
            self.update_rows();
        } else {
            if self.invitation.read(cx).value().trim() == target.invitation {
                self.requested &= granted;
            }
            self.recent.retain(|v| v.invitation != target.invitation);
            self.recent.insert(
                0,
                RecentDirect {
                    invitation: target.invitation.clone(),
                    permissions: target.caps,
                    platform: target.platform.clone(),
                },
            );
            self.recent.truncate(5);
        }
        self.view.recorded = true;
    }
    pub(super) fn command(&mut self, request: ViewerCommand, cx: &mut Context<Self>) {
        if let Some(job) = &self.viewer
            && let Err(err) = job.command(request)
        {
            self.message = human(&err.to_string());
            cx.notify();
        }
    }

    pub(super) fn configure_picture(
        &mut self,
        quality: Option<u32>,
        display: Option<u64>,
        cx: &mut Context<Self>,
    ) {
        if self.view.picture.pending || self.viewer_state.capabilities & CAP_VIEW == 0 {
            return;
        }
        let Some(settings) = &self.view.picture.settings else {
            return;
        };
        let Some(job) = &self.viewer else { return };
        let request =
            ViewerCommand::Configure(netgo_domain::media::PictureConfig { quality, display });
        if let Some(display) = display {
            if self.viewer_state.capabilities & CAP_INPUT == 0
                || !settings.can_switch_display
                || !settings.displays.iter().any(|screen| screen.id == display)
                || display == settings.display
                || job.context.frames.switching()
            {
                return;
            }
            job.context.frames.request_display(Some(display));
        }
        match job.command(request) {
            Ok(()) => self.view.picture.pending = true,
            Err(error) => {
                if display.is_some() {
                    job.context.frames.request_display(None);
                }
                self.message = human(&error.to_string());
            }
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{CAP_VIEW, PicturePresentation, ViewTarget, ViewerPresentation, human};
    use serde_json::json;

    #[test]
    fn finishing_retains_retry_target_and_completed_transfer_results() {
        let mut view = ViewerPresentation {
            target: Some(ViewTarget {
                invitation: "memory-only".into(),
                used_password: false,
                site: None,
                caps: CAP_VIEW,
                platform: "windows".into(),
                account: String::new(),
            }),
            picture: PicturePresentation {
                settings: Some(netgo_domain::media::PictureSettings {
                    quality: 0,
                    active_quality: 2,
                    display: 0,
                    can_switch_display: false,
                    displays: Vec::new(),
                }),
                pending: true,
            },
            stats: "old statistics".into(),
            next_file: "cursor".into(),
            files_loaded: true,
            files: vec![json!({"name":"file.txt"})],
            transfers: vec![
                json!({"transfer_id":1,"done":false,"bytes":10}),
                json!({"transfer_id":2,"done":true,"error":"remote_transfer_cancelled"}),
            ],
            ..Default::default()
        };
        view.finish("remote_disconnected");
        assert_eq!(view.target.as_ref().unwrap().invitation, "memory-only");
        assert!(view.picture.settings.is_none() && !view.picture.pending);
        assert!(view.stats.is_empty() && view.files.is_empty() && view.next_file.is_empty());
        assert!(!view.files_loaded);
        assert_eq!(view.transfers[0]["done"], true);
        assert_eq!(view.transfers[0]["error"], "remote_disconnected");
        assert_eq!(view.transfers[0]["bytes"], 10);
        assert_eq!(view.transfers[1]["error"], "remote_transfer_cancelled");
        assert_eq!(view.reason, human("remote_disconnected"));
    }
}
