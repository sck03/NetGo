//! Picture controls shared by capture owners and every remote client.
use crate::{Error, Result};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PictureConfig {
    pub quality: Option<u32>,
    pub display: Option<u64>,
}

impl PictureConfig {
    pub fn validate(&self) -> Result<()> {
        if (self.quality.is_none() && self.display.is_none())
            || self.quality.is_some_and(|quality| quality > 4)
        {
            return Err(Error::Invalid("remote_invalid_options"));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct PictureDisplay {
    pub id: u64,
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct PictureSettings {
    pub quality: u32,
    pub active_quality: u32,
    pub display: u64,
    pub can_switch_display: bool,
    pub displays: Vec<PictureDisplay>,
}

impl PictureSettings {
    pub fn validate(&self) -> Result<()> {
        if self.quality > 4
            || !(1..=4).contains(&self.active_quality)
            || (self.quality != 0 && self.quality != self.active_quality)
            || self.displays.len() > 64
            || self.displays.iter().any(|display| {
                display.width == 0
                    || display.height == 0
                    || display.width > 32768
                    || display.height > 32768
            })
        {
            return Err(Error::Protocol);
        }
        Ok(())
    }
}
