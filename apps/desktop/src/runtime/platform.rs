use super::*;

pub(super) struct DeviceStore {
    pub vault: Arc<dyn Vault>,
    pub(super) root: PathBuf,
}
pub(super) unsafe extern "C" fn read_device(
    pointer: *mut c_void,
    name: *const c_char,
    out: *mut u8,
    capacity: usize,
    length: *mut usize,
) -> i32 {
    let store = unsafe { &*pointer.cast::<DeviceStore>() };
    let name = unsafe { CStr::from_ptr(name) }.to_str().unwrap_or("");
    unsafe {
        *length = 0;
    }
    match store.vault.read(&format!("direct:{name}")) {
        Ok(Some(bytes)) if bytes.len() <= capacity => {
            unsafe {
                std::ptr::copy_nonoverlapping(bytes.as_ptr(), out, bytes.len());
                *length = bytes.len();
            }
            0
        }
        Ok(None) => 0,
        _ => -1,
    }
}
pub(super) unsafe extern "C" fn write_device(
    pointer: *mut c_void,
    name: *const c_char,
    bytes: *const u8,
    length: usize,
) -> i32 {
    let store = unsafe { &*pointer.cast::<DeviceStore>() };
    let name = unsafe { CStr::from_ptr(name) }.to_str().unwrap_or("");
    let bytes = unsafe { std::slice::from_raw_parts(bytes, length) };
    if store.vault.write(&format!("direct:{name}"), bytes).is_ok() {
        0
    } else {
        -1
    }
}
pub(super) unsafe extern "C" fn startup(pointer: *mut c_void, enabled: i32) -> i32 {
    let store = unsafe { &*pointer.cast::<DeviceStore>() };
    if login_startup(&store.root, enabled != 0).is_ok() {
        0
    } else {
        -1
    }
}
impl Runtime {
    pub fn start_network(&self) -> Result<()> {
        let executable = std::env::current_exe()?
            .parent()
            .ok_or(Error::Invalid("invalid_application_path"))?
            .join(if cfg!(windows) {
                "netgo-agent.exe"
            } else {
                "netgo-agent"
            });
        if !executable.is_file() {
            return Err(Error::Unavailable("network_service_unavailable"));
        }
        #[cfg(windows)]
        {
            use windows::{
                Win32::{Foundation::HWND, UI::Shell::ShellExecuteW},
                core::PCWSTR,
            };
            let verb: Vec<_> = "runas\0".encode_utf16().collect();
            let file: Vec<_> = format!("{}\0", executable.display())
                .encode_utf16()
                .collect();
            let args: Vec<_> = format!(
                "--root \"{}\" --endpoint \"{}\" --token-file \"{}\"\0",
                self.root.join("network").display(),
                self.agent.endpoint,
                self.agent.token_file.display()
            )
            .encode_utf16()
            .collect();
            let instance = unsafe {
                ShellExecuteW(
                    Some(HWND::default()),
                    PCWSTR(verb.as_ptr()),
                    PCWSTR(file.as_ptr()),
                    PCWSTR(args.as_ptr()),
                    PCWSTR::null(),
                    windows::Win32::UI::WindowsAndMessaging::SW_HIDE,
                )
            };
            if instance.0 as usize <= 32 {
                return Err(Error::Unavailable("network_service_start_cancelled"));
            }
            return Ok(());
        }
        #[cfg(target_os = "macos")]
        {
            let owner = unsafe { libc::getuid() };
            let root =
                PathBuf::from("/Library/Application Support/NetGo/client").join(owner.to_string());
            let quote = |text: &str| format!("'{}'", text.replace('\'', "'\\''"));
            let command = format!(
                "{} --root {} --endpoint {} --token-file {} --owner-uid {} >/dev/null 2>&1 &",
                quote(&executable.to_string_lossy()),
                quote(&root.to_string_lossy()),
                quote(&self.agent.endpoint),
                quote(&self.agent.token_file.to_string_lossy()),
                owner
            );
            let script = format!(
                "do shell script \"{}\" with administrator privileges",
                command.replace('\\', "\\\\").replace('"', "\\\"")
            );
            std::process::Command::new("osascript")
                .args(["-e", &script])
                .spawn()?;
            return Ok(());
        }
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            let owner = unsafe { libc::getuid() };
            std::process::Command::new("pkexec")
                .arg(executable)
                .args([
                    "--root",
                    &format!("/var/lib/netgo/client/{owner}"),
                    "--endpoint",
                    &self.agent.endpoint,
                    "--token-file",
                    &self.agent.token_file.to_string_lossy(),
                    "--owner-uid",
                    &owner.to_string(),
                ])
                .spawn()?;
            Ok(())
        }
    }
}
pub(super) fn hostname() -> String {
    std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .unwrap_or_else(|_| "NetGo desktop".into())
}
fn login_startup(root: &std::path::Path, enabled: bool) -> Result<()> {
    let executable = std::env::current_exe()?;
    let label = format!(
        "NetGoDirect-{}",
        &crypto::hash(root.to_string_lossy().as_bytes())[..16]
    );
    #[cfg(windows)]
    {
        let value = format!(
            "\"{}\" --resume-direct --data-dir \"{}\"",
            executable.display(),
            root.display()
        );
        let arguments = if enabled {
            vec![
                "ADD".into(),
                "HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Run".into(),
                "/v".into(),
                label,
                "/t".into(),
                "REG_SZ".into(),
                "/d".into(),
                value,
                "/f".into(),
            ]
        } else {
            vec![
                "DELETE".into(),
                "HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Run".into(),
                "/v".into(),
                label,
                "/f".into(),
            ]
        };
        use std::os::windows::process::CommandExt;
        let output = std::process::Command::new("reg.exe")
            .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
            .args(arguments)
            .output()?;
        if enabled && !output.status.success() {
            return Err(Error::Invalid("direct_startup_failed"));
        }
        return Ok(());
    }
    #[cfg(target_os = "macos")]
    {
        let home =
            PathBuf::from(std::env::var_os("HOME").ok_or(Error::Invalid("home_unavailable"))?);
        let file = home
            .join("Library/LaunchAgents")
            .join(format!("org.netgo.{label}.plist"));
        let escape = |value: &str| {
            value
                .replace('&', "&amp;")
                .replace('<', "&lt;")
                .replace('>', "&gt;")
                .replace('"', "&quot;")
        };
        if enabled {
            let xml = format!(
                "<?xml version=\"1.0\"?><plist version=\"1.0\"><dict><key>Label</key><string>org.netgo.{label}</string><key>ProgramArguments</key><array><string>{}</string><string>--resume-direct</string><string>--data-dir</string><string>{}</string></array><key>RunAtLoad</key><true/></dict></plist>",
                escape(&executable.to_string_lossy()),
                escape(&root.to_string_lossy())
            );
            netgo_core::vault::atomic_write(&file, xml.as_bytes())?;
        } else if file.exists() {
            std::fs::remove_file(file)?;
        }
        return Ok(());
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let home = PathBuf::from(std::env::var_os("XDG_CONFIG_HOME").unwrap_or_else(|| {
            PathBuf::from(std::env::var_os("HOME").unwrap_or_default())
                .join(".config")
                .into_os_string()
        }));
        let file = home.join("autostart").join(format!("{label}.desktop"));
        if enabled {
            let quote = |value: &str| value.replace('\\', "\\\\").replace('"', "\\\"");
            let text = format!(
                "[Desktop Entry]\nType=Application\nName=NetGo Desktop Sharing\nExec=\"{}\" --resume-direct --data-dir \"{}\"\nTerminal=false\n",
                quote(&executable.to_string_lossy()),
                quote(&root.to_string_lossy())
            );
            netgo_core::vault::atomic_write(&file, text.as_bytes())?;
        } else if file.exists() {
            std::fs::remove_file(file)?;
        }
        Ok(())
    }
}
#[derive(Default)]
pub(super) struct MemoryVault(Mutex<std::collections::BTreeMap<String, Vec<u8>>>);
impl Vault for MemoryVault {
    fn read(&self, scope: &str) -> Result<Option<Vec<u8>>> {
        Ok(self
            .0
            .lock()
            .map_err(|_| Error::Invalid("storage_failed"))?
            .get(scope)
            .cloned())
    }
    fn write(&self, scope: &str, bytes: &[u8]) -> Result<()> {
        self.0
            .lock()
            .map_err(|_| Error::Invalid("storage_failed"))?
            .insert(scope.into(), bytes.to_vec());
        Ok(())
    }
}
