use super::*;
use input::{Injector, Input};
use windows::{
    Win32::{
        Foundation::{ERROR_ACCESS_DENIED, GetLastError, LPARAM, RECT, SetLastError, WIN32_ERROR},
        Graphics::Gdi::*,
        System::{RemoteDesktop::*, Threading::GetCurrentProcessId},
        UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
    core::{BOOL, PWSTR},
};

pub fn displays() -> Result<Vec<Display>> {
    unsafe extern "system" fn visit(
        monitor: HMONITOR,
        _: HDC,
        rect: *mut RECT,
        data: LPARAM,
    ) -> BOOL {
        // EnumDisplayMonitors invokes this synchronously on the caller's thread.
        let (list, rect) = unsafe { (&mut *(data.0 as *mut Vec<Display>), &*rect) };
        list.push(Display {
            id: monitor.0 as usize as u64,
            left: rect.left,
            top: rect.top,
            width: rect.right.abs_diff(rect.left),
            height: rect.bottom.abs_diff(rect.top),
        });
        BOOL(1)
    }
    let mut list = Vec::new();
    unsafe {
        EnumDisplayMonitors(
            None,
            None,
            Some(visit),
            LPARAM(&mut list as *mut _ as isize),
        )
        .ok()
        .map_err(|_| capture_error())?;
    }
    Ok(list)
}

pub(super) struct Desktop;
impl Desktop {
    pub fn find(id: u64) -> Result<Display> {
        displays()?
            .into_iter()
            .find(|d| {
                if id == 0 {
                    d.left == 0 && d.top == 0
                } else {
                    d.id == id
                }
            })
            .ok_or(Error::Invalid("remote_invalid_display"))
    }

    pub fn unlocked() -> bool {
        unsafe {
            let (mut id, mut size, mut buffer) = (0, 0, PWSTR::null());
            if ProcessIdToSessionId(GetCurrentProcessId(), &mut id).is_err()
                || id == 0
                || WTSQuerySessionInformationW(None, id, WTSSessionInfoEx, &mut buffer, &mut size)
                    .is_err()
                || buffer.is_null()
            {
                return false;
            }
            let active = if size as usize >= size_of::<WTSINFOEXW>() {
                let info = &*buffer.0.cast::<WTSINFOEXW>();
                let state = &info.Data.WTSInfoExLevel1;
                info.Level == 1
                    && state.SessionId == id
                    && state.SessionState == WTSActive
                    && state.SessionFlags == WTS_SESSIONSTATE_UNLOCK as i32
            } else {
                false
            };
            WTSFreeMemory(buffer.0.cast());
            active
        }
    }
}

#[derive(Default)]
pub(super) struct InputState {
    failure: Option<u32>,
}

impl InputState {
    fn inject(&mut self, events: &[INPUT]) -> Result<()> {
        // SendInput does not identify UIPI failures. Clear stale thread errors,
        // report only what Windows actually returned, and never log key contents.
        unsafe { SetLastError(WIN32_ERROR(0)) };
        let inserted = unsafe { SendInput(events, size_of::<INPUT>() as i32) } as usize;
        if inserted != events.len() {
            let error = unsafe { GetLastError() };
            if self.failure != Some(error.0) {
                tracing::warn!(
                    expected = events.len(),
                    inserted,
                    win32_error = error.0,
                    "remote input injection failed; check host desktop and privilege level"
                );
            }
            self.failure = Some(error.0);
            return Err(injection_error(error.0));
        }
        if self.failure.take().is_some() {
            tracing::info!("remote input injection recovered");
        }
        Ok(())
    }
}

fn injection_error(error: u32) -> Error {
    Error::Unavailable(if error == ERROR_ACCESS_DENIED.0 {
        "remote_input_denied"
    } else {
        "remote_input_unavailable"
    })
}
fn key(code: u16, scan: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(code),
                wScan: scan,
                dwFlags: flags,
                ..Default::default()
            },
        },
    }
}
fn position(value: u16, origin: i32, length: u32, start: i32, total: i32) -> i32 {
    let pixel = i64::from(origin) - i64::from(start)
        + (i64::from(value) * i64::from(length.saturating_sub(1)) + 32767) / 65535;
    ((pixel * 65536 + i64::from(total) / 2) / i64::from(total.max(1))).clamp(0, 65535) as i32
}

impl Injector for Host {
    fn send(&mut self, event: &Input) -> Result<()> {
        let mut mouse = MOUSEINPUT::default();
        mouse.dwFlags = match *event {
            Input::Key {
                code,
                extended,
                down,
            } => {
                let mut flags = KEYBD_EVENT_FLAGS::default();
                if !down {
                    flags |= KEYEVENTF_KEYUP;
                }
                if extended {
                    flags |= KEYEVENTF_EXTENDEDKEY;
                }
                return self.input.inject(&[key(code.into(), 0, flags)]);
            }
            Input::Move { x, y } => unsafe {
                let d = self.display;
                mouse.dx = position(
                    x,
                    d.left,
                    d.width,
                    GetSystemMetrics(SM_XVIRTUALSCREEN),
                    GetSystemMetrics(SM_CXVIRTUALSCREEN),
                );
                mouse.dy = position(
                    y,
                    d.top,
                    d.height,
                    GetSystemMetrics(SM_YVIRTUALSCREEN),
                    GetSystemMetrics(SM_CYVIRTUALSCREEN),
                );
                MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK
            },
            Input::Button { button, down } => match (button, down) {
                (1, true) => MOUSEEVENTF_LEFTDOWN,
                (1, false) => MOUSEEVENTF_LEFTUP,
                (2, true) => MOUSEEVENTF_RIGHTDOWN,
                (2, false) => MOUSEEVENTF_RIGHTUP,
                (3, true) => MOUSEEVENTF_MIDDLEDOWN,
                (3, false) => MOUSEEVENTF_MIDDLEUP,
                _ => return Err(unsupported()),
            },
            Input::Wheel { delta, horizontal } => {
                mouse.mouseData = delta as u32;
                if horizontal {
                    MOUSEEVENTF_HWHEEL
                } else {
                    MOUSEEVENTF_WHEEL
                }
            }
            _ => return Err(unsupported()),
        };
        self.input.inject(&[INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 { mi: mouse },
        }])
    }
    fn character(&mut self, ch: char) -> Result<()> {
        let mut events = [INPUT::default(); 4];
        let mut count = 0;
        for &unit in ch.encode_utf16(&mut [0; 2]).iter() {
            events[count] = key(0, unit, KEYEVENTF_UNICODE);
            events[count + 1] = key(0, unit, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP);
            count += 2;
        }
        self.input.inject(&events[..count])
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn display_left_of_primary_maps_without_wrapping() {
        assert!(position(0, -1920, 1920, -1920, 3840) < 20);
        assert!(position(65535, -1920, 1920, -1920, 3840) < 32768);
        assert!(position(0, 0, 1920, -1920, 3840) >= 32768);
    }

    #[test]
    fn injection_failures_preserve_runtime_reason() {
        assert_eq!(
            injection_error(ERROR_ACCESS_DENIED.0).to_string(),
            "remote_input_denied"
        );
        assert_eq!(injection_error(0).to_string(), "remote_input_unavailable");
    }
}
