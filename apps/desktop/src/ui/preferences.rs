//! Local presentation choices. Credentials and permissions live in the runtime.
use super::*;
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Deserialize, Serialize)]
#[serde(default)]
struct Preferences {
    dark: Option<bool>,
    quality: u32,
    prefer_av1: bool,
    close_to_tray: bool,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            dark: None,
            quality: 0,
            prefer_av1: false,
            close_to_tray: true,
        }
    }
}

impl Preferences {
    fn load(root: &Path) -> Self {
        let mut settings: Self = std::fs::read(root.join("preferences.json"))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        if settings.quality > 4 {
            settings.quality = 0;
        }
        settings
    }

    #[cfg(test)]
    fn save(&self, root: &Path) -> netgo_domain::Result<()> {
        netgo_core::vault::atomic_write(&root.join("preferences.json"), &serde_json::to_vec(self)?)
    }
}

impl Workspace {
    pub(super) fn restore_preferences(&mut self, window: &mut Window, cx: &mut App) {
        let settings = Preferences::load(&self.runtime.root);
        self.follow_system = settings.dark.is_none();
        self.dark = settings
            .dark
            .unwrap_or_else(|| is_dark(window.appearance()));
        self.share_settings.quality = settings.quality;
        self.share_settings.prefer_av1 = settings.prefer_av1;
        self.minimize_on_close = settings.close_to_tray;
        set_theme(self.dark, Some(window), cx);
    }

    pub(super) fn save_preferences(&mut self) {
        let settings = Preferences {
            dark: (!self.follow_system).then_some(self.dark),
            quality: self.share_settings.quality,
            prefer_av1: self.share_settings.prefer_av1,
            close_to_tray: self.minimize_on_close,
        };
        match serde_json::to_vec(&settings) {
            Ok(bytes) => self.persistence.save(persistence::File::Preferences, bytes),
            Err(_) => self.message = "无法保存偏好设置，请检查数据目录".into(),
        }
    }
}

#[cfg(test)]
#[path = "../../../../tests/desktop/preferences.rs"]
mod tests;
