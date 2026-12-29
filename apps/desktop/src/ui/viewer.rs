use super::*;

#[derive(Clone, Default, serde::Deserialize)]
pub(super) struct PictureSettings {
    pub quality: u32,
    pub active_quality: u32,
    pub display: u64,
    pub can_switch_display: bool,
    pub displays: Vec<PictureDisplay>,
    #[serde(skip)]
    pub ready: bool,
    #[serde(skip)]
    pub pending: bool,
}

#[derive(Clone, serde::Deserialize)]
pub(super) struct PictureDisplay {
    pub id: u64,
    pub width: u32,
    pub height: u32,
}

impl Workspace {
    pub(super) fn end_view(&mut self) {
        self.viewer.take();
        self.viewer_state = SessionState::default();
        self.viewer_window = None;
        self.stats.clear();
        self.picture = PictureSettings::default();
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
    pub(super) fn watch(&mut self, job: RemoteJob, viewer: bool, cx: &mut Context<Self>) {
        let expected = Arc::downgrade(&job.context);
        let mut state = job.context.state.subscribe();
        if viewer {
            self.viewer = Some(job);
            self.next_file.clear();
            self.files_loaded = false;
            self.stats.clear();
            self.picture = PictureSettings::default();
            self.files.clear();
            self.transfers.clear();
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
                            || !events.is_empty();
                        if !viewer
                            && (next.status != previous.status
                                || next.consent.as_ref().map(|v| v.0)
                                    != previous.consent.as_ref().map(|v| v.0))
                        {
                            this.login_startup =
                                this.runtime.login_startup_enabled().unwrap_or(false);
                        }
                        if !viewer
                            && next.consent.as_ref().map(|v| v.0)
                                != previous.consent.as_ref().map(|v| v.0)
                            && next.consent.is_some()
                        {
                            this.page = Page::Sharing;
                            this.show_main(cx);
                        }
                        if viewer {
                            if next.capabilities & CAP_VIEW == 0 {
                                this.picture = PictureSettings::default();
                            }
                            if next.capabilities & CAP_DOWNLOAD == 0 {
                                this.files.clear();
                                this.files_loaded = false;
                                this.next_file.clear();
                            }
                            let caps = if next.finished { 0 } else { next.capabilities };
                            for event in events {
                                this.on_event(event, caps, cx);
                            }
                        }
                        if next.finished {
                            this.message = human(&next.status);
                            if viewer {
                                this.end_view();
                            } else {
                                this.sharing.take();
                                this.sharing_state = SessionState::default();
                                this.unattended = false;
                            }
                            this.sync_tray();
                            cx.notify();
                            return false;
                        }
                        if viewer {
                            this.viewer_state = next;
                        } else {
                            this.sharing_state = next;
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
            self.picture.pending = false;
        }
        if value["action"] == "input" && value["type"] == "text" && !self.confirm_text(&value, cx) {
            return;
        }
        if let Some(code) = value["error"].as_str().filter(|s| !s.is_empty()) {
            self.message = human(code);
        } else {
            match value["action"].as_str().unwrap_or_default() {
                "session.settings" if caps & CAP_VIEW != 0 => {
                    if let Ok(mut settings) =
                        serde_json::from_value::<PictureSettings>(value.clone())
                    {
                        settings.ready = true;
                        self.picture = settings;
                    }
                }
                "clipboard.get" if caps & CAP_CLIPBOARD != 0 && value["done"] == true => {
                    if let Some(text) = value["text"].as_str() {
                        cx.write_to_clipboard(ClipboardItem::new_string(text.to_owned()));
                        self.message = "已复制远程剪贴板内容".into();
                    }
                }
                "clipboard.set" if caps & CAP_CLIPBOARD != 0 => {
                    self.message = "剪贴板已发送".into()
                }
                "input" if value["type"] == "text" => self.message = "文字已送达".into(),
                "video.stats" => {
                    self.stats = value["summary"].as_str().unwrap_or_default().to_owned();
                }
                "file.list" if caps & CAP_DOWNLOAD != 0 => {
                    self.files = value["files"].as_array().cloned().unwrap_or_default();
                    self.next_file = value["next_after"].as_str().unwrap_or_default().to_owned();
                    self.files_loaded = true;
                }
                _ => {}
            }
        }
        if value["action"] == "upload" || value["action"] == "download" {
            if let Some(row) = self.transfers.iter_mut().find(|v| {
                value["transfer_id"].is_number() && v["transfer_id"] == value["transfer_id"]
            }) {
                *row = value;
            } else {
                self.transfers.push(value);
                if self.transfers.len() > 32
                    && let Some(index) = self.transfers.iter().position(|t| t["done"] == true)
                {
                    self.transfers.remove(index);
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
        let site = host.map(|(host, _)| (self.selected.clone(), host));
        let host_id = site.as_ref().map(|(_, id)| id.clone());
        match self.runtime.view(&invitation, site, caps) {
            Ok(job) => {
                if let Some(id) = host_id {
                    self.bookmarks.visited(self.bookmark_account(), id);
                    self.update_rows();
                } else {
                    self.recent.retain(|v| v != &invitation);
                    self.recent.insert(0, invitation);
                    self.recent.truncate(5);
                }
                self.watch(job, true, cx);
                self.open_session(cx);
                self.message.clear();
            }
            Err(error) => self.message = human(&error.to_string()),
        }
        cx.notify();
    }
    pub(super) fn command(&mut self, request: Value, cx: &mut Context<Self>) {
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
        if !self.picture.ready
            || self.picture.pending
            || self.viewer_state.capabilities & CAP_VIEW == 0
        {
            return;
        }
        let Some(job) = &self.viewer else { return };
        let mut request = json!({"action":"session.configure"});
        if let Some(quality) = quality {
            request["quality"] = quality.into();
        }
        if let Some(display) = display {
            if !self.picture.can_switch_display {
                return;
            }
            request["display"] = display.into();
        }
        match job.command(request) {
            Ok(()) => self.picture.pending = true,
            Err(error) => self.message = human(&error.to_string()),
        }
        cx.notify();
    }
}
