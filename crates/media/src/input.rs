//! Input state belongs to one authorized connection. Release only keys and
//! buttons we actually pressed. Text is interruptible between Unicode scalars.
use super::*;
use serde::Deserialize;

#[derive(Debug, PartialEq, Clone, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub(super) enum Input {
    Move {
        x: u16,
        y: u16,
    },
    Wheel {
        delta: i32,
        #[serde(default)]
        horizontal: bool,
    },
    Button {
        button: u8,
        down: bool,
    },
    Key {
        code: u8,
        #[serde(default)]
        extended: bool,
        down: bool,
    },
    Text {
        text: String,
    },
    Release,
}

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
    pub fn release(&mut self, device: &mut impl Injector) {
        self.offset = 0;
        self.progress = 0;
        for event in self.held.drain(..).rev() {
            let _ = device.send(&event);
        }
    }

    pub fn progress(&self) -> usize {
        self.progress
    }

    pub fn apply(
        &mut self,
        device: &mut impl Injector,
        event: Input,
        allowed: &dyn Fn() -> bool,
    ) -> Result<bool> {
        if !allowed() {
            return Err(Error::Cancelled);
        }
        let pair = match &event {
            Input::Text { text } => {
                if self.offset == 0 {
                    self.release(device);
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
                    return Ok(false);
                }
                self.offset = 0;
                // Successful receipts count the source text in core. Retain
                // progress only while partial, so a subsequent rejected event
                // cannot inherit the previous text's completed count.
                self.progress = 0;
                return Ok(true);
            }
            Input::Release => {
                self.release(device);
                return Ok(true);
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
                return Ok(true);
            }
            device.send(&event)?;
            match (down, index) {
                (true, None) => self.held.push(release),
                (false, Some(i)) => {
                    self.held.remove(i);
                }
                _ => {}
            }
        } else {
            device.send(&event)?;
        }
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[derive(Default)]
    struct TestDevice(String, Vec<Input>);
    impl Injector for TestDevice {
        fn send(&mut self, event: &Input) -> Result<()> {
            self.1.push(event.clone());
            Ok(())
        }
        fn character(&mut self, ch: char) -> Result<()> {
            self.0.push(ch);
            Ok(())
        }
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
            keys.apply(&mut device, key(down), &|| true).unwrap();
        }
        let text = || Input::Text {
            text: "好".repeat(20),
        };
        assert!(!keys.apply(&mut device, text(), &|| true).unwrap());
        assert!(keys.apply(&mut device, text(), &|| false).is_err());
        assert_eq!(keys.progress(), 16);
        keys.release(&mut device);
        assert_eq!(keys.progress(), 0);
        assert_eq!(device.1, [key(true), key(true), key(false)]);
        assert_eq!(device.0, "好".repeat(16));
        assert!(
            keys.apply(
                &mut device,
                Input::Text {
                    text: "😀".into()
                },
                &|| true
            )
            .unwrap()
        );
        assert!(device.0.ends_with('😀'));
        assert!(keys.apply(&mut device, text(), &|| false).is_err());
        assert_eq!(keys.progress(), 0);
    }
}
