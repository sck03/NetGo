use super::*;

pub(super) struct DeviceStore {
    pub vault: Arc<dyn Vault>,
    pub(super) startup: super::startup::LoginStartup,
    pub smoke: bool,
}
impl netgo_core::remote::device::DeviceStore for DeviceStore {
    fn read(&self, name: &str) -> Result<Option<Vec<u8>>> {
        self.vault.read(&format!("direct:{name}"))
    }
    fn write(&self, name: &str, bytes: &[u8]) -> Result<()> {
        self.vault.write(&format!("direct:{name}"), bytes)
    }
    fn startup(&self, enabled: bool) -> Result<()> {
        if self.smoke {
            return if enabled {
                Err(Error::Invalid("direct_startup_unavailable"))
            } else {
                Ok(())
            };
        }
        self.startup.set_resume(enabled)
    }
}
impl Runtime {
    pub fn start_network(&self) -> Result<()> {
        let agent = self.network_agent()?;
        #[cfg(windows)]
        if agent.managed() {
            return netgo_core::rpc::system::start();
        }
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
                agent.endpoint,
                agent.token_file.display()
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
            Ok(())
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
                quote(&agent.endpoint),
                quote(&agent.token_file.to_string_lossy()),
                owner
            );
            let script = format!(
                "do shell script \"{}\" with administrator privileges",
                command.replace('\\', "\\\\").replace('"', "\\\"")
            );
            std::process::Command::new("osascript")
                .args(["-e", &script])
                .spawn()?;
            Ok(())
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
                    &agent.endpoint,
                    "--token-file",
                    &agent.token_file.to_string_lossy(),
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
