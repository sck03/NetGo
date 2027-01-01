//! Inventory reads never take the site mutation lock. Superseded requests are
//! cancelled, and their responses cannot cross a query or account boundary.
use super::*;
use netgo_core::client::ClientRequest;
use netgo_domain::{MAX_HOST_SEARCH_CHARS, RemoteHostPage};
use tokio::task::AbortHandle;

#[derive(Copy, Clone, Default, PartialEq)]
pub(super) enum Group {
    #[default]
    All,
    Favorites,
    Recent,
}

pub(super) fn available(host: &HostSummary) -> bool {
    host.status == HostStatus::Ready
        && host.capabilities & CAP_VIEW != 0
        && host.connect_error.as_deref().unwrap_or_default().is_empty()
}

#[derive(Default)]
pub(super) struct DeviceList {
    pub hosts: Vec<HostSummary>,
    pub rows: Vec<usize>,
    pub after: String,
    pub selected: String,
    position: usize,
    pub query: String,
    pub group: Group,
    pub extras: u32,
    pub permissions_expanded: bool,
    pub details_expanded: bool,
    pub ready_only: bool,
    pub ready_count: usize,
    pub error: String,
    pub scroll: UniformListScrollHandle,
    request: Option<AbortHandle>,
    revision: u64,
}

impl DeviceList {
    pub fn loading(&self) -> bool {
        self.request.is_some()
    }
    pub fn cancel(&mut self) {
        if let Some(task) = self.request.take() {
            task.abort();
        }
        self.revision = self.revision.wrapping_add(1);
    }
    pub fn selected_row(&self) -> Option<&HostSummary> {
        self.rows.get(self.position).map(|&i| &self.hosts[i])
    }
    fn sort(&mut self, bookmarks: &bookmarks::Bookmarks, account: &str) {
        self.ready_count = self.hosts.iter().filter(|host| available(host)).count();
        self.rows.clear();
        self.rows
            .extend(self.hosts.iter().enumerate().filter_map(|(index, host)| {
                let included = match self.group {
                    Group::All => true,
                    Group::Favorites => bookmarks.favorite(account, &host.id),
                    Group::Recent => bookmarks.rank(account, &host.id).is_some(),
                };
                (included && (!self.ready_only || available(host))).then_some(index)
            }));
        self.rows.sort_by_cached_key(|&i| {
            let host = &self.hosts[i];
            (
                !available(host),
                bookmarks.rank(account, &host.id).unwrap_or(usize::MAX),
            )
        });
        let position = self
            .rows
            .iter()
            .position(|&i| self.hosts[i].id == self.selected);
        self.select(position.unwrap_or_default());
    }
    pub fn select(&mut self, position: usize) {
        self.position = position;
        if let Some(&i) = self.rows.get(position) {
            let host = &self.hosts[i];
            if host.id != self.selected {
                self.extras = DEFAULT_REMOTE_CAPS & !CAP_VIEW;
                self.permissions_expanded = false;
                self.details_expanded = false;
                self.selected.clone_from(&host.id);
            }
            self.extras &= host.capabilities;
            self.scroll
                .scroll_to_item(position, ScrollStrategy::Nearest);
        } else {
            self.extras = 0;
            self.permissions_expanded = false;
            self.details_expanded = false;
            self.selected.clear();
        }
    }
    pub fn move_selection(&mut self, down: bool) {
        let next = if down {
            (self.position + 1).min(self.rows.len().saturating_sub(1))
        } else {
            self.position.saturating_sub(1)
        };
        self.select(next);
    }
}

impl Workspace {
    pub(super) fn reset_hosts(&mut self) {
        self.inventory.cancel();
        self.inventory = DeviceList {
            revision: self.inventory.revision,
            ..Default::default()
        };
        self.reset_filter = true;
    }
    pub(super) fn update_rows(&mut self) {
        self.inventory
            .sort(&self.bookmarks, &self.bookmark_account());
    }
    pub(super) fn search_hosts(&mut self, query: String, cx: &mut Context<Self>) {
        if self.reset_filter || query == self.inventory.query || !self.site_connected() {
            return;
        }
        self.inventory.query = query;
        self.inventory.hosts.clear();
        self.inventory.rows.clear();
        self.inventory.after.clear();
        self.inventory.select(0);
        self.inventory.ready_count = 0;
        self.query_hosts(false, true, cx);
    }
    pub(super) fn load_hosts(&mut self, more: bool, cx: &mut Context<Self>) {
        self.query_hosts(more, false, cx);
    }
    fn query_hosts(&mut self, more: bool, debounce: bool, cx: &mut Context<Self>) {
        if !self.site_connected() || self.quitting || (more && self.inventory.after.is_empty()) {
            return;
        }
        let list = &mut self.inventory;
        list.cancel();
        let after = if more {
            list.after.clone()
        } else {
            String::new()
        };
        let Some(path) = RemoteHostPage::path(&after, &list.query) else {
            list.error =
                format!("请输入不含控制字符的搜索词，最多 {MAX_HOST_SEARCH_CHARS} 个字符。");
            cx.notify();
            return;
        };
        let request = ClientRequest::RemoteCommand {
            site: self.selected.clone(),
            generation: Some(self.site_status.generation),
            method: "GET".into(),
            path,
            body: None,
            idempotency: String::new(),
        };
        let revision = list.revision;
        let runtime = self.runtime.clone();
        let task = netgo_core::runtime().spawn(async move {
            if debounce {
                tokio::time::sleep(std::time::Duration::from_millis(250)).await;
            }
            runtime.execute_request(request).await
        });
        list.request = Some(task.abort_handle());
        list.error.clear();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.inventory.revision != revision || !this.site_connected() {
                    return;
                }
                let list = &mut this.inventory;
                list.request = None;
                match result {
                    Ok(Ok(value)) => match serde_json::from_value::<RemoteHostPage>(value) {
                        Ok(page) if page.valid_after(&after) => {
                            if !more {
                                list.hosts.clear();
                            }
                            list.after = page.merge_into(&mut list.hosts);
                            this.update_rows();
                        }
                        _ => list.error = human("remote_invalid_page"),
                    },
                    Ok(Err(error)) => list.error = human(&error.to_string()),
                    Err(_) => list.error = "加载中断，请刷新重试。".into(),
                }
                cx.notify();
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::{DeviceList, Group, RemoteHostPage, bookmarks};

    #[test]
    fn filtering_keeps_only_visible_selections_and_respects_accounts() {
        let page: RemoteHostPage = serde_json::from_str(include_str!(
            "../../../../tests/contracts/remote-inventory.json"
        ))
        .unwrap();
        let mut list = DeviceList::default();
        list.after = page.merge_into(&mut list.hosts);
        let mut bookmarks = bookmarks::Bookmarks::default();
        bookmarks.visited("site/user".into(), list.hosts[1].id.clone());
        list.sort(&bookmarks, "site/user");
        assert_eq!(list.rows.len(), 4);
        list.extras = super::CAP_INPUT;
        list.move_selection(true);
        assert_eq!(
            list.extras,
            super::CAP_INPUT & list.selected_row().unwrap().capabilities
        );
        assert_eq!(list.selected, list.hosts[list.rows[1]].id);
        list.group = Group::Recent;
        list.sort(&bookmarks, "site/user");
        assert_eq!(list.rows, [1]);
        list.sort(&bookmarks, "other/user");
        assert!(list.selected.is_empty() && list.rows.is_empty());
    }
}
