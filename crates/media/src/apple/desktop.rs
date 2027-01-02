use super::*;
use crate::input::{Injector, Input};
use objc2_core_foundation::{CFString, CGPoint, kCFBooleanTrue};
use std::{ptr, time::Instant};

pub fn displays() -> Result<Vec<Display>> {
    let mut ids = [0; 32];
    let mut count = 0;
    // SAFETY: capacity and count correspond to the stack array.
    if unsafe { CGGetActiveDisplayList(ids.len() as u32, ids.as_mut_ptr(), &mut count) }
        != CGError::Success
    {
        return Err(capture_error());
    }
    ids.iter()
        .take(count as usize)
        .map(|id| select(u64::from(*id)))
        .collect()
}

pub(super) fn select(id: u64) -> Result<Display> {
    let id = if id == 0 {
        CGMainDisplayID()
    } else {
        u32::try_from(id).map_err(|_| capture_error())?
    };
    if !CGDisplayIsActive(id) {
        return Err(capture_error());
    }
    // Use logical points throughout, including negative origins on secondary displays.
    let rect = CGDisplayBounds(id);
    let (width, height) = (rect.size.width as u32, rect.size.height as u32);
    if width < 2 || height < 2 {
        return Err(capture_error());
    }
    Ok(Display {
        id: id.into(),
        left: rect.origin.x as i32,
        top: rect.origin.y as i32,
        width,
        height,
    })
}

pub(super) fn active() -> bool {
    let Some(session) = CGSessionCopyCurrentDictionary() else {
        return false;
    };
    // The public kCGSessionOnConsoleKey macro expands to this CFString.
    // Session dictionary values are borrowed; do not retain or reinterpret them.
    let flag = |name: &str| {
        let key = CFString::from_str(name);
        unsafe {
            let value = session.value(ptr::from_ref(&*key).cast());
            kCFBooleanTrue.is_some_and(|yes| value == ptr::from_ref(yes).cast())
        }
    };
    flag("kCGSSessionOnConsoleKey") && !flag("CGSSessionScreenIsLocked")
}

#[derive(Default)]
pub(super) struct Controls {
    point: CGPoint,
    buttons: [bool; 3],
    modifiers: [bool; 8],
    wheel: [i32; 2],
    click: Option<(Instant, CGPoint, u8, i64)>,
}
impl Controls {
    pub fn new(display: Display) -> Self {
        let mut point = CGEvent::location(CGEvent::new(None).as_deref());
        point.x = point.x.clamp(
            display.left as f64,
            display.left as f64 + display.width as f64 - 1.,
        );
        point.y = point.y.clamp(
            display.top as f64,
            display.top as f64 + display.height as f64 - 1.,
        );
        Self {
            point,
            ..Self::default()
        }
    }
    fn post(&self, event: &CGEvent) -> Result<()> {
        if !input_allowed() {
            return Err(Error::Unavailable("remote_input_denied"));
        }
        let mut flags = CGEventFlags::empty();
        for (pair, mask) in self.modifiers.as_chunks::<2>().0.iter().zip([
            CGEventFlags::MaskCommand,
            CGEventFlags::MaskShift,
            CGEventFlags::MaskAlternate,
            CGEventFlags::MaskControl,
        ]) {
            if pair[0] || pair[1] {
                flags |= mask;
            }
        }
        CGEvent::set_flags(Some(event), flags);
        CGEvent::post(CGEventTapLocation::HIDEventTap, Some(event));
        Ok(())
    }
}

impl Injector for Host {
    fn send(&mut self, input: &Input) -> Result<()> {
        use CGEventType as T;
        use CGMouseButton as B;
        let s = &mut self.controls;
        let event = match *input {
            Input::Move { x, y } => {
                let d = self.display;
                s.point = CGPoint::new(
                    d.left as f64 + f64::from(x) * f64::from(d.width - 1) / 65535.,
                    d.top as f64 + f64::from(y) * f64::from(d.height - 1) / 65535.,
                );
                let (kind, button) = match s.buttons {
                    [true, ..] => (T::LeftMouseDragged, B::Left),
                    [_, true, _] => (T::RightMouseDragged, B::Right),
                    [_, _, true] => (T::OtherMouseDragged, B::Center),
                    _ => (T::MouseMoved, B::Left),
                };
                CGEvent::new_mouse_event(None, kind, s.point, button)
            }
            Input::Button { button, down } => {
                let (btn, press, release) = match button {
                    1 => (B::Left, T::LeftMouseDown, T::LeftMouseUp),
                    2 => (B::Right, T::RightMouseDown, T::RightMouseUp),
                    3 => (B::Center, T::OtherMouseDown, T::OtherMouseUp),
                    _ => return Err(unsupported()),
                };
                let event = CGEvent::new_mouse_event(
                    None,
                    if down { press } else { release },
                    s.point,
                    btn,
                )
                .ok_or_else(unsupported)?;
                s.buttons[usize::from(button - 1)] = down;
                if down {
                    let count = s
                        .click
                        .filter(|(at, p, b, _)| {
                            at.elapsed().as_millis() <= 450
                                && *b == button
                                && (p.x - s.point.x).abs() <= 4.
                                && (p.y - s.point.y).abs() <= 4.
                        })
                        .map_or(1, |(_, _, _, n)| n + 1);
                    s.click = Some((Instant::now(), s.point, button, count));
                }
                CGEvent::set_integer_value_field(
                    Some(&event),
                    CGEventField::MouseEventClickState,
                    s.click.map_or(1, |c| c.3),
                );
                Some(event)
            }
            Input::Wheel { delta, horizontal } => {
                let value = &mut s.wheel[usize::from(horizontal)];
                *value = value.saturating_add(delta);
                let steps = *value / 120;
                *value %= 120;
                if steps == 0 {
                    return Ok(());
                }
                let (v, h) = if horizontal { (0, steps) } else { (steps, 0) };
                CGEvent::new_scroll_wheel_event2(None, CGScrollEventUnit::Line, 2, v, h, 0)
            }
            Input::Key {
                code,
                extended,
                down,
            } => {
                let key = key(code, extended)?;
                let event = CGEvent::new_keyboard_event(None, key, down).ok_or_else(unsupported)?;
                if let Some(index) = [55, 54, 56, 60, 58, 61, 59, 62]
                    .iter()
                    .position(|k| *k == key)
                {
                    s.modifiers[index] = down;
                }
                Some(event)
            }
            _ => return Err(unsupported()),
        }
        .ok_or_else(unsupported)?;
        s.post(&event)
    }
    fn character(&mut self, ch: char) -> Result<()> {
        let mut buffer = [0; 2];
        let units = ch.encode_utf16(&mut buffer);
        for down in [true, false] {
            let event = CGEvent::new_keyboard_event(None, 0, down).ok_or_else(unsupported)?;
            // SAFETY: CGEvent copies exactly this many UTF-16 units synchronously.
            unsafe {
                CGEvent::keyboard_set_unicode_string(
                    Some(&event),
                    units.len() as _,
                    units.as_ptr(),
                );
            }
            self.controls.post(&event)?;
        }
        Ok(())
    }
}

fn key(code: u8, extended: bool) -> Result<u16> {
    Ok(match code {
        65..=90 => [
            0, 11, 8, 2, 14, 3, 5, 4, 34, 38, 40, 37, 46, 45, 31, 35, 12, 15, 1, 17, 32, 9, 13, 7,
            16, 6,
        ][usize::from(code - 65)],
        48..=57 => [29, 18, 19, 20, 21, 23, 22, 26, 28, 25][usize::from(code - 48)],
        96..=105 => [82, 83, 84, 85, 86, 87, 88, 89, 91, 92][usize::from(code - 96)],
        112..=131 => [
            122, 120, 99, 118, 96, 97, 98, 100, 101, 109, 103, 111, 105, 107, 113, 106, 64, 79, 80,
            90,
        ][usize::from(code - 112)],
        8 => 51,
        9 => 48,
        13 if extended => 76,
        13 => 36,
        16 | 160 => 56,
        161 => 60,
        17 if extended => 62,
        17 | 162 => 59,
        163 => 62,
        18 if extended => 61,
        18 | 164 => 58,
        165 => 61,
        20 => 57,
        27 => 53,
        32 => 49,
        33 => 116,
        34 => 121,
        35 => 119,
        36 => 115,
        37 => 123,
        38 => 126,
        39 => 124,
        40 => 125,
        45 => 114,
        46 => 117,
        91 => 55,
        92 => 54,
        106 => 67,
        107 => 69,
        109 => 78,
        110 => 65,
        111 => 75,
        144 => 71,
        186 => 41,
        187 => 24,
        188 => 43,
        189 => 27,
        190 => 47,
        191 => 44,
        192 => 50,
        219 => 33,
        220 => 42,
        221 => 30,
        222 => 39,
        _ => return Err(unsupported()),
    })
}
