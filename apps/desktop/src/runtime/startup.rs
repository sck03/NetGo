//! One per-user OS entry combines application startup and trusted-share resume.
use super::*;
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Clone, Copy, Default, Deserialize, Serialize)]
struct Preferences {
    launch: bool,
    resume: bool,
}

impl Preferences {
    fn enabled(self, require_resume: bool) -> bool {
        self.resume || (self.launch && !require_resume)
    }
}

pub(super) struct LoginStartup {
    root: PathBuf,
    edition: Edition,
    state: Mutex<Preferences>,
    smoke: bool,
}

impl LoginStartup {
    pub fn new(root: &Path, edition: Edition, smoke: bool) -> Result<Self> {
        let state = match std::fs::read(root.join("startup.json")) {
            Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_default(),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Preferences::default(),
            Err(error) => return Err(error.into()),
        };
        Ok(Self {
            root: root.to_path_buf(),
            edition,
            state: Mutex::new(state),
            smoke,
        })
    }

    pub fn enabled(&self, require_resume: bool) -> Result<bool> {
        if self.smoke {
            return Ok(false);
        }
        let state = *self
            .state
            .lock()
            .map_err(|_| Error::Invalid("direct_startup_failed"))?;
        Ok(state.enabled(require_resume) && self.read()? == Some(self.entry(state)?))
    }

    pub fn set_launch(&self, enabled: bool) -> Result<()> {
        self.update(Some(enabled), None)
    }
    pub fn launch_requested(&self) -> Result<bool> {
        self.state
            .lock()
            .map(|state| state.launch)
            .map_err(|_| Error::Invalid("direct_startup_failed"))
    }
    pub fn set_resume(&self, enabled: bool) -> Result<()> {
        self.update(None, Some(enabled))
    }

    fn update(&self, launch: Option<bool>, resume: Option<bool>) -> Result<()> {
        if self.smoke {
            return Err(Error::Invalid("direct_startup_unavailable"));
        }
        let mut state = self
            .state
            .lock()
            .map_err(|_| Error::Invalid("direct_startup_failed"))?;
        let next = Preferences {
            launch: launch.unwrap_or(state.launch),
            resume: resume.unwrap_or(state.resume),
        };
        let previous = self.read()?;
        let desired = if next.enabled(false) {
            Some(self.entry(next)?)
        } else {
            None
        };
        self.write(desired.as_deref())?;
        let persist = (|| {
            if self.read()? != desired {
                return Err(Error::Invalid("direct_startup_failed"));
            }
            netgo_core::vault::atomic_write(
                &self.root.join("startup.json"),
                &serde_json::to_vec(&next)?,
            )
        })();
        if let Err(error) = persist {
            self.write(previous.as_deref())?;
            return Err(error);
        }
        *state = next;
        Ok(())
    }

    fn arguments(&self, state: Preferences) -> Result<Vec<String>> {
        let mut arguments = vec![
            std::env::current_exe()?.to_string_lossy().into_owned(),
            "--background".into(),
            "--data-dir".into(),
            self.root.to_string_lossy().into_owned(),
        ];
        if arguments
            .iter()
            .any(|arg| arg.chars().any(char::is_control))
        {
            return Err(Error::Invalid("direct_startup_failed"));
        }
        if self.edition == Edition::Remote {
            arguments.push("--remote-only".into());
        }
        if state.resume {
            arguments.push("--resume-sharing".into());
        }
        Ok(arguments)
    }

    fn entry(&self, state: Preferences) -> Result<String> {
        let arguments = self.arguments(state)?;
        #[cfg(windows)]
        {
            Ok(arguments
                .iter()
                .map(|arg| windows_quote(arg))
                .collect::<Vec<_>>()
                .join(" "))
        }
        #[cfg(target_os = "macos")]
        {
            Ok(format!(
                "<?xml version=\"1.0\"?><plist version=\"1.0\"><dict><key>Label</key><string>org.netgo.{}</string><key>ProgramArguments</key><array>{}</array><key>RunAtLoad</key><true/></dict></plist>",
                self.edition.name(),
                arguments
                    .iter()
                    .map(|arg| format!("<string>{}</string>", xml(arg)))
                    .collect::<String>()
            ))
        }
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            Ok(format!(
                "[Desktop Entry]\nType=Application\nName={}\nExec={}\nTerminal=false\n",
                self.edition.name(),
                arguments
                    .iter()
                    .map(|arg| desktop_quote(arg))
                    .collect::<Vec<_>>()
                    .join(" ")
            ))
        }
    }

    #[cfg(windows)]
    fn read(&self) -> Result<Option<String>> {
        let missing = |error: &windows::core::Error| error.code().0 as u32 == 0x80070002;
        let key = match windows_registry::CURRENT_USER
            .open("Software\\Microsoft\\Windows\\CurrentVersion\\Run")
        {
            Ok(key) => key,
            Err(error) if missing(&error) => return Ok(None),
            Err(_) => return Err(Error::Invalid("direct_startup_failed")),
        };
        match key.get_string(self.edition.name()) {
            Ok(value) => Ok(Some(value)),
            Err(error) if missing(&error) => Ok(None),
            Err(_) => Err(Error::Invalid("direct_startup_failed")),
        }
    }

    #[cfg(windows)]
    fn write(&self, value: Option<&str>) -> Result<()> {
        let key = windows_registry::CURRENT_USER
            .create("Software\\Microsoft\\Windows\\CurrentVersion\\Run")
            .map_err(|_| Error::Invalid("direct_startup_failed"))?;
        match value {
            Some(value) => key.set_string(self.edition.name(), value),
            None => match key.remove_value(self.edition.name()) {
                Err(error) if error.code().0 as u32 == 0x80070002 => Ok(()),
                result => result,
            },
        }
        .map_err(|_| Error::Invalid("direct_startup_failed"))
    }

    #[cfg(not(windows))]
    fn path(&self) -> Result<PathBuf> {
        let home = || {
            std::env::var_os("HOME")
                .map(PathBuf::from)
                .ok_or(Error::Invalid("home_unavailable"))
        };
        #[cfg(target_os = "macos")]
        {
            Ok(home()?
                .join("Library/LaunchAgents")
                .join(format!("org.netgo.{}.plist", self.edition.name())))
        }
        #[cfg(not(target_os = "macos"))]
        {
            Ok(std::env::var_os("XDG_CONFIG_HOME")
                .map(PathBuf::from)
                .map(Ok)
                .unwrap_or_else(|| home().map(|p| p.join(".config")))?
                .join("autostart")
                .join(format!("{}.desktop", self.edition.name())))
        }
    }

    #[cfg(not(windows))]
    fn read(&self) -> Result<Option<String>> {
        match std::fs::read_to_string(self.path()?) {
            Ok(value) => Ok(Some(value)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    #[cfg(not(windows))]
    fn write(&self, value: Option<&str>) -> Result<()> {
        let path = self.path()?;
        match value {
            Some(value) => netgo_core::vault::atomic_write(&path, value.as_bytes()),
            None => match std::fs::remove_file(path) {
                Ok(()) => Ok(()),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(error) => Err(error.into()),
            },
        }
    }
}

#[cfg(windows)]
fn windows_quote(value: &str) -> String {
    let mut quoted = String::from("\"");
    let mut slashes = 0;
    for ch in value.chars() {
        if ch == '\\' {
            slashes += 1;
            continue;
        }
        quoted.extend(std::iter::repeat_n(
            '\\',
            if ch == '"' { slashes * 2 + 1 } else { slashes },
        ));
        quoted.push(ch);
        slashes = 0;
    }
    quoted.extend(std::iter::repeat_n('\\', slashes * 2));
    quoted.push('"');
    quoted
}

#[cfg(target_os = "macos")]
fn xml(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

#[cfg(all(unix, not(target_os = "macos")))]
fn desktop_quote(value: &str) -> String {
    let argument = value
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('`', "\\`")
        .replace('$', "\\$")
        .replace('%', "%%");
    format!("\"{}\"", argument.replace('\\', "\\\\"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordinary_startup_never_authorizes_sharing_recovery() {
        for launch in [true, false] {
            for resume in [true, false] {
                let state = Preferences { launch, resume };
                assert_eq!(state.enabled(false), launch || resume);
                assert_eq!(state.enabled(true), resume);
            }
        }
    }

    #[test]
    fn login_preserves_edition_and_resume_without_modifying_system_entries() {
        for (name, flag, expected) in [
            ("NetGo.exe", false, Edition::Full),
            ("NetGo.exe", true, Edition::Remote),
            ("netgoremote.exe", false, Edition::Remote),
            ("netgo-remote", false, Edition::Remote),
            ("netgo-desktop", false, Edition::Full),
        ] {
            let edition = Edition::resolve(Path::new(name), flag);
            assert_eq!(edition, expected);
            let startup = LoginStartup {
                root: PathBuf::from("local data"),
                edition,
                state: Mutex::default(),
                smoke: true,
            };
            let args = startup
                .arguments(Preferences {
                    launch: false,
                    resume: true,
                })
                .unwrap();
            assert_eq!(
                args.iter().any(|s| s == "--remote-only"),
                expected == Edition::Remote
            );
            assert!(args.iter().any(|s| s == "--resume-sharing"));
            assert!(args.iter().any(|s| s == "local data"));
        }
    }
}
