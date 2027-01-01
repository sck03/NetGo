//! The login item is shared, but site identity and direct grants are separate.
use super::*;
use netgo_core::remote::recovery::{SiteResume, Target};

const SITE_RESUME: &str = "sharing:site";

impl Runtime {
    pub fn site_resume(&self) -> Result<Option<SiteResume>> {
        let Some(bytes) = self.store.vault.read(SITE_RESUME)? else {
            return Ok(None);
        };
        Ok(serde_json::from_slice(&bytes)?)
    }

    pub fn set_direct_resume(&self, address: &str, mapping: &str) -> Result<()> {
        if !address.is_empty() && self.site_resume()?.is_some() {
            return Err(Error::Invalid("sharing_resume_conflict"));
        }
        self.device.resume(address, mapping)
    }

    pub fn set_site_resume(&self, choice: Option<&SiteResume>) -> Result<()> {
        if choice.is_some() && (self.remote_only() || !self.device.snapshot()?.resume.is_empty()) {
            return Err(Error::Invalid("sharing_resume_conflict"));
        }
        let previous = self.site_resume()?;
        if previous.is_none() && choice.is_none() {
            return Ok(());
        }
        let bytes = serde_json::to_vec(&choice)?;
        self.store.startup.set_resume(choice.is_some())?;
        if let Err(error) = self.store.vault.write(SITE_RESUME, &bytes) {
            self.store.startup.set_resume(previous.is_some())?;
            return Err(error);
        }
        Ok(())
    }

    pub(super) fn disable_resume(&self) -> Result<()> {
        if self.site_resume()?.is_some() {
            self.set_site_resume(None)
        } else {
            self.device.resume("", "")
        }
    }

    /// Called off the GPUI thread before every recovery attempt. A stale
    /// snapshot cannot reopen the listener after revocation or expiry.
    pub fn check_resume(&self, target: &Target) -> Result<()> {
        let device = self.device.snapshot()?;
        let site = self.site_resume()?;
        if !self.store.startup.enabled(true)?
            || (site.is_some() && self.remote_only())
            || Target::saved(&device, site.as_ref()).as_ref() != Some(target)
        {
            return Err(Error::Invalid("sharing_resume_cancelled"));
        }
        netgo_media::check_desktop()
    }
}
