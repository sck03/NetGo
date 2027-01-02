//! Input state belongs to one authorized connection. Release only keys and
//! buttons we actually pressed. Text is interruptible between Unicode scalars.
use super::*;
pub(super) use netgo_domain::{InputOutcome, RemoteInput as Input};

pub(super) trait Injector {
    fn send(&mut self, event: &Input) -> Result<()>;
    fn prepare_text(&mut self, _text: &str) -> Result<()> {
        Ok(())
    }
    fn character(&mut self, ch: char) -> Result<()>;
}

#[derive(Default)]
pub(super) struct Keys {
    held: Vec<Input>,
    offset: usize,
    progress: usize,
}

impl Keys {
    pub fn release(&mut self, device: &mut impl Injector) -> Result<()> {
        self.offset = 0;
        self.progress = 0;
        // Retry only unconfirmed releases, in reverse press order.
        for _ in 0..2 {
            for index in (0..self.held.len()).rev() {
                if device.send(&self.held[index]).is_ok() {
                    self.held.remove(index);
                }
            }
            if self.held.is_empty() {
                return Ok(());
            }
        }
        Err(Error::Unavailable("remote_input_unavailable"))
    }

    pub fn progress(&self) -> usize {
        self.progress
    }

    /// Discard input ownership after an OS permission loss. Retain the count
    /// until the interrupted text's receipt has been generated.
    #[cfg(any(target_os = "macos", test))]
    pub fn revoke(&mut self, device: &mut impl Injector) {
        let processed = self.progress;
        let _ = self.release(device);
        self.held.clear();
        self.progress = processed;
    }

    pub fn apply(
        &mut self,
        device: &mut impl Injector,
        event: &Input,
        allowed: &dyn Fn() -> bool,
    ) -> Result<InputOutcome> {
        if !allowed() {
            return Err(Error::Cancelled);
        }
        let pair = match event {
            Input::Text { text, .. } => {
                if self.offset == 0 {
                    self.release(device)?;
                    device.prepare_text(text)?;
                }
                let rest = text.get(self.offset..).ok_or_else(unsupported)?;
                for ch in rest.chars().take(16) {
                    if !allowed() {
                        return Err(Error::Cancelled);
                    }
                    device.character(ch)?;
                    self.offset += ch.len_utf8();
                    self.progress += 1;
                }
                if self.offset != text.len() {
                    return Ok(InputOutcome::Pending);
                }
                self.offset = 0;
                // Successful receipts count the source text in core. Retain
                // progress only while partial, so a subsequent rejected event
                // cannot inherit the previous text's completed count.
                self.progress = 0;
                return Ok(InputOutcome::Applied);
            }
            Input::Release => {
                self.release(device)?;
                return Ok(InputOutcome::Applied);
            }
            Input::Key {
                code,
                extended,
                down,
            } => Some((
                Input::Key {
                    code: *code,
                    extended: *extended,
                    down: false,
                },
                *down,
            )),
            Input::Button { button, down } => Some((
                Input::Button {
                    button: *button,
                    down: false,
                },
                *down,
            )),
            _ => None,
        };
        if let Some((release, down)) = pair {
            let index = self.held.iter().position(|event| event == &release);
            if !down && index.is_none() {
                return Ok(InputOutcome::Ignored);
            }
            device.send(event)?;
            match (down, index) {
                (true, None) => self.held.push(release),
                (false, Some(i)) => {
                    self.held.remove(i);
                }
                _ => {}
            }
        } else {
            device.send(event)?;
        }
        Ok(InputOutcome::Applied)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[derive(Default)]
    struct TestDevice(String, Vec<Input>, usize);
    impl Injector for TestDevice {
        fn send(&mut self, event: &Input) -> Result<()> {
            if self.2 > 0 {
                self.2 -= 1;
                return Err(Error::Cancelled);
            }
            self.1.push(event.clone());
            Ok(())
        }
        fn character(&mut self, ch: char) -> Result<()> {
            self.0.push(ch);
            Ok(())
        }
    }
    #[test]
    fn cleanup_retries_only_unconfirmed_releases_and_preserves_ownership() {
        let mut device = TestDevice::default();
        let mut keys = Keys::default();
        let button = |button, down| Input::Button { button, down };
        assert_eq!(
            keys.apply(&mut device, &button(1, false), &|| true)
                .unwrap(),
            InputOutcome::Ignored
        );
        for i in 1..=2 {
            keys.apply(&mut device, &button(i, true), &|| true).unwrap();
        }
        device.2 = 1;
        keys.release(&mut device).unwrap();
        assert_eq!(&device.1[2..], &[button(1, false), button(2, false)]);
        keys.apply(&mut device, &button(1, true), &|| true).unwrap();
        device.2 = 3;
        assert!(keys.release(&mut device).is_err());
        assert_eq!(keys.held, [button(1, false)]);
        keys.release(&mut device).unwrap();
        assert!(keys.held.is_empty());
        assert_eq!(device.1.len(), 6);
    }

    #[test]
    fn permission_loss_preserves_partial_text_and_drops_failed_releases() {
        let mut device = TestDevice::default();
        let mut keys = Keys::default();
        let text = Input::Text {
            text: "你好😀".repeat(6).into(),
            id: Some(2),
        };
        assert_eq!(
            keys.apply(&mut device, &text, &|| true).unwrap(),
            InputOutcome::Pending
        );
        keys.revoke(&mut device);
        assert_eq!(device.0.chars().count(), 16);
        assert_eq!(keys.progress(), 16);
        keys.release(&mut device).unwrap();
        assert_eq!(keys.progress(), 0);
        keys.apply(
            &mut device,
            &Input::Button {
                button: 1,
                down: true,
            },
            &|| true,
        )
        .unwrap();
        device.2 = 2;
        keys.revoke(&mut device);
        keys.release(&mut device).unwrap();
        assert_eq!(device.1.len(), 1);
    }

    #[test]
    fn cancellation_releases_only_held_keys_and_resets_utf8_offset() {
        let mut device = TestDevice::default();
        let mut keys = Keys::default();
        let key = |down| Input::Key {
            code: 17,
            extended: false,
            down,
        };
        for down in [false, true, true] {
            keys.apply(&mut device, &key(down), &|| true).unwrap();
        }
        let text = || Input::Text {
            text: "好".repeat(20).into(),
            id: None,
        };
        assert_eq!(
            keys.apply(&mut device, &text(), &|| true).unwrap(),
            InputOutcome::Pending
        );
        assert!(keys.apply(&mut device, &text(), &|| false).is_err());
        assert_eq!(keys.progress(), 16);
        keys.release(&mut device).unwrap();
        assert_eq!(keys.progress(), 0);
        assert_eq!(device.1, [key(true), key(true), key(false)]);
        assert_eq!(device.0, "好".repeat(16));
        assert_eq!(
            keys.apply(
                &mut device,
                &Input::Text {
                    text: "😀".into(),
                    id: None
                },
                &|| true
            )
            .unwrap(),
            InputOutcome::Applied
        );
        assert!(device.0.ends_with('😀'));
        assert!(keys.apply(&mut device, &text(), &|| false).is_err());
        assert_eq!(keys.progress(), 0);
    }
}
