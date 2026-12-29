//! Live picture configuration is independent of file transfers and OS capture details.
use super::*;

pub(super) fn parse_config(mut value: Value) -> Result<PictureConfig> {
    value
        .as_object_mut()
        .ok_or(Error::Protocol)?
        .remove("action");
    let config: PictureConfig =
        serde_json::from_value(value).map_err(|_| Error::Invalid("remote_invalid_options"))?;
    config.validate()?;
    Ok(config)
}

pub(super) fn required(config: PictureConfig) -> u32 {
    CAP_VIEW
        | if config.display.is_some() {
            CAP_INPUT
        } else {
            0
        }
}

pub(super) fn restrict(settings: &mut PictureSettings, input: bool) {
    settings.can_switch_display &= input;
    if !settings.can_switch_display {
        settings.displays.clear();
    }
}

pub(super) fn event(settings: PictureSettings) -> Result<Value> {
    settings.validate()?;
    let mut value = serde_json::to_value(settings)?;
    value["action"] = "session.settings".into();
    value["done"] = true.into();
    Ok(value)
}

pub(super) fn failure(error: &Error) -> Value {
    json!({"action":"session.configure", "error":lifecycle::status(error), "done":true})
}

pub(super) async fn send(
    options: &dyn Sharer,
    gate: &Gate,
    channels: &Channels,
) -> Result<Option<PictureSettings>> {
    let Some(mut settings) = tokio::task::block_in_place(|| options.picture_settings())? else {
        return Ok(None);
    };
    restrict(&mut settings, gate.allows(CAP_INPUT));
    channels
        .send_control(Message::json(wire::SETTINGS, &event(settings.clone())?)?)
        .await?;
    Ok(Some(settings))
}

pub(super) type Configuration = Option<tokio::task::JoinHandle<Result<()>>>;

pub(super) async fn completed(task: &mut Configuration) -> Result<()> {
    match task.as_mut() {
        Some(task) => task.await.map_err(|_| Error::Cancelled)?,
        None => std::future::pending().await,
    }
}

pub(super) fn start(
    options: Arc<dyn Sharer>,
    gate: Arc<Gate>,
    config: PictureConfig,
    active: Option<u32>,
) -> tokio::task::JoinHandle<Result<()>> {
    crate::runtime().spawn_blocking(move || {
        if active.is_none() {
            config.validate()?;
        } else if config.quality.is_some()
            || config.display.is_some()
            || !matches!(active, Some(1..=4))
        {
            return Err(Error::Invalid("remote_invalid_options"));
        }
        let required = required(config);
        let allowed: Allowed = Arc::new(move || gate.allows(required));
        if !allowed() {
            return Err(Error::Forbidden);
        }
        options.configure(config, active, allowed)
    })
}

/// Windows of actual video queue pressure, with asymmetric hysteresis and cooldown.
/// Latency alone cannot distinguish a distant peer from a slow link.
pub(super) struct Adaptive {
    at: u64,
    changed: u64,
    frames: u32,
    blocked: u32,
    healthy: u8,
}

impl Adaptive {
    pub fn new(now: u64) -> Self {
        Self {
            at: now,
            changed: now,
            frames: 0,
            blocked: 0,
            healthy: 0,
        }
    }
    pub fn observe(&mut self, blocked: bool) {
        self.frames = self.frames.saturating_add(1);
        self.blocked += u32::from(blocked);
    }
    pub fn next(&mut self, now: u64, quality: u32) -> Option<u32> {
        if now.saturating_sub(self.at) < 3000 {
            return None;
        }
        let (frames, blocked) = (self.frames, self.blocked);
        self.at = now;
        self.frames = 0;
        self.blocked = 0;
        if frames < 10 {
            self.healthy = 0;
            return None;
        }
        if blocked * 100 >= frames * 15 {
            self.healthy = 0;
            if quality > 1 && now.saturating_sub(self.changed) >= 6000 {
                self.changed = now;
                return Some(quality - 1);
            }
        } else if blocked == 0 {
            self.healthy = self.healthy.saturating_add(1);
            if self.healthy >= 5 && quality < 3 && now.saturating_sub(self.changed) >= 15000 {
                self.healthy = 0;
                self.changed = now;
                return Some(quality + 1);
            }
        } else {
            self.healthy = 0;
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn configuration_rejects_empty_unknown_and_out_of_range_fields() {
        for value in [
            json!({"action":"session.configure"}),
            json!({"quality":5}),
            json!({"quality":1,"other":true}),
            json!({"display":-1}),
        ] {
            assert!(parse_config(value).is_err());
        }
        assert_eq!(
            required(parse_config(json!({"quality":0})).unwrap()),
            CAP_VIEW
        );
        assert_eq!(
            required(parse_config(json!({"display":123})).unwrap()),
            CAP_VIEW | CAP_INPUT
        );
    }
    #[test]
    fn automatic_quality_uses_pressure_and_requires_sustained_recovery() {
        let mut adaptive = Adaptive::new(0);
        for _ in 0..30 {
            adaptive.observe(true);
        }
        assert_eq!(adaptive.next(3000, 2), None);
        for _ in 0..30 {
            adaptive.observe(true);
        }
        assert_eq!(adaptive.next(6000, 2), Some(1));
        for now in [9000, 12000, 15000, 18000] {
            for _ in 0..30 {
                adaptive.observe(false);
            }
            assert_eq!(adaptive.next(now, 1), None);
        }
        for _ in 0..30 {
            adaptive.observe(false);
        }
        assert_eq!(adaptive.next(21000, 1), Some(2));
    }
}
