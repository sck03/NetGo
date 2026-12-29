//! Bookmarks contain opaque site / account / host IDs only. Never persist invitations.
use super::*;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

#[derive(Default)]
pub(super) struct Bookmarks {
    favorites: BTreeMap<String, BTreeSet<String>>,
    recent: BTreeMap<String, Vec<String>>,
}

impl Bookmarks {
    pub fn load(root: &Path) -> Self {
        let favorites = std::fs::read(root.join("favorites.json"))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        Self {
            favorites,
            ..Self::default()
        }
    }
    pub fn favorite(&self, account: &str, id: &str) -> bool {
        self.favorites
            .get(account)
            .is_some_and(|ids| ids.contains(id))
    }
    pub fn rank(&self, account: &str, id: &str) -> Option<usize> {
        self.recent.get(account)?.iter().position(|item| item == id)
    }
    pub fn visited(&mut self, account: String, id: String) {
        let ids = self.recent.entry(account).or_default();
        ids.retain(|item| item != &id);
        ids.insert(0, id);
        ids.truncate(12);
    }
    fn toggle(&mut self, account: String, id: &str, root: &Path) -> netgo_domain::Result<()> {
        let mut next = self.favorites.clone();
        let ids = next.entry(account.clone()).or_default();
        if !ids.remove(id) {
            ids.insert(id.to_owned());
        }
        if ids.is_empty() {
            next.remove(&account);
        }
        netgo_core::vault::atomic_write(&root.join("favorites.json"), &serde_json::to_vec(&next)?)?;
        self.favorites = next;
        Ok(())
    }
}

impl Workspace {
    pub(super) fn bookmark_account(&self) -> String {
        let user = self
            .site_status
            .lease
            .as_ref()
            .map_or("", |lease| lease.user_id.as_str());
        format!("{}/{user}", self.selected)
    }
    pub(super) fn toggle_favorite(&mut self, id: &str, cx: &mut Context<Self>) {
        if self
            .bookmarks
            .toggle(self.bookmark_account(), id, &self.runtime.root)
            .is_err()
        {
            self.message = "无法保存收藏，请检查数据目录".into();
        } else {
            self.update_rows();
        }
        cx.notify();
    }
}
