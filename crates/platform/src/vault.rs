//! Device secrets live in the OS store; Unix file fallback uses owner-only permissions.
use netgo_domain::{Error, Result, crypto};
use std::path::{Path, PathBuf};
pub trait Vault: Send + Sync {
    fn read(&self, scope: &str) -> Result<Option<Vec<u8>>>;
    fn write(&self, scope: &str, bytes: &[u8]) -> Result<()>;
}
pub struct NativeVault {
    root: PathBuf,
    #[cfg(any(windows, target_os = "macos", target_os = "ios"))]
    namespace: std::sync::OnceLock<String>,
}
impl NativeVault {
    pub fn new(root: PathBuf) -> Self {
        Self {
            root,
            #[cfg(any(windows, target_os = "macos", target_os = "ios"))]
            namespace: std::sync::OnceLock::new(),
        }
    }
    #[cfg(any(windows, target_os = "macos", target_os = "ios"))]
    fn account(&self, scope: &str) -> Result<String> {
        if let Some(namespace) = self.namespace.get() {
            return Ok(format!("{namespace}/{scope}"));
        }
        let path = self.root.join("namespace");
        let namespace = match std::fs::read_to_string(&path) {
            Ok(value) => value,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                let value = crypto::id();
                atomic_write(&path, value.as_bytes())?;
                value
            }
            Err(error) => return Err(error.into()),
        };
        crypto::fixed::<32>(&namespace)?;
        let _ = self.namespace.set(namespace.clone());
        Ok(format!("{namespace}/{scope}"))
    }
}
pub fn atomic_write(path: &Path, bytes: &[u8]) -> Result<()> {
    if path
        .symlink_metadata()
        .is_ok_and(|m| m.file_type().is_symlink())
    {
        return Err(Error::Invalid("linked_storage_file"));
    }
    let parent = path
        .parent()
        .ok_or(Error::Invalid("invalid_storage_path"))?;
    std::fs::create_dir_all(parent)?;
    let temp = parent.join(format!(".netgo-{}.tmp", crypto::id()));
    let operation = (|| -> Result<()> {
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
            options.mode(0o600);
            std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700))?;
        }
        use std::io::Write;
        let mut file = options.open(&temp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&temp, path)?;
        Ok(())
    })();
    if operation.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    operation
}
impl Vault for NativeVault {
    fn read(&self, scope: &str) -> Result<Option<Vec<u8>>> {
        #[cfg(windows)]
        {
            use windows::{
                Win32::Security::Credentials::{
                    CRED_TYPE_GENERIC, CREDENTIALW, CredFree, CredReadW,
                },
                core::PCWSTR,
            };
            let target: Vec<u16> = format!("NetGo/Rust/{}\0", self.account(scope)?)
                .encode_utf16()
                .collect();
            let mut credential: *mut CREDENTIALW = std::ptr::null_mut();
            // SAFETY: target is NUL terminated; CredRead allocates the returned record, released below.
            let result = unsafe {
                CredReadW(
                    PCWSTR(target.as_ptr()),
                    CRED_TYPE_GENERIC,
                    None,
                    &mut credential,
                )
            };
            if let Err(error) = result {
                if error.code().0 as u32 == 0x80070490 {
                    return Ok(None);
                }
                return Err(Error::Platform(error.to_string()));
            }
            let bytes = unsafe {
                std::slice::from_raw_parts(
                    (*credential).CredentialBlob,
                    (*credential).CredentialBlobSize as usize,
                )
                .to_vec()
            };
            unsafe {
                CredFree(credential.cast());
            }
            Ok(Some(bytes))
        }
        #[cfg(any(target_os = "macos", target_os = "ios"))]
        {
            match security_framework::passwords::get_generic_password(
                "org.netgo.rust",
                &self.account(scope)?,
            ) {
                Ok(bytes) => Ok(Some(bytes)),
                Err(error) if error.code() == -25300 => Ok(None),
                Err(error) => Err(Error::Platform(error.to_string())),
            }
        }
        #[cfg(not(any(windows, target_os = "macos", target_os = "ios")))]
        {
            let path = self.root.join(crypto::hash(scope));
            match std::fs::read(&path) {
                Ok(bytes) => Ok(Some(bytes)),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
                Err(error) => Err(error.into()),
            }
        }
    }
    fn write(&self, scope: &str, bytes: &[u8]) -> Result<()> {
        #[cfg(windows)]
        {
            use windows::{
                Win32::Security::Credentials::{
                    CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC, CREDENTIALW, CredWriteW,
                },
                core::PWSTR,
            };
            let mut target: Vec<u16> = format!("NetGo/Rust/{}\0", self.account(scope)?)
                .encode_utf16()
                .collect();
            let mut user: Vec<u16> = "NetGo\0".encode_utf16().collect();
            let credential = CREDENTIALW {
                Type: CRED_TYPE_GENERIC,
                TargetName: PWSTR(target.as_mut_ptr()),
                CredentialBlobSize: bytes
                    .len()
                    .try_into()
                    .map_err(|_| Error::Invalid("secret_too_large"))?,
                CredentialBlob: bytes.as_ptr().cast_mut(),
                Persist: CRED_PERSIST_LOCAL_MACHINE,
                UserName: PWSTR(user.as_mut_ptr()),
                ..Default::default()
            };
            // SAFETY: all pointers remain alive through the synchronous CredWrite call.
            unsafe { CredWriteW(&credential, 0) }.map_err(|e| Error::Platform(e.to_string()))
        }
        #[cfg(any(target_os = "macos", target_os = "ios"))]
        {
            security_framework::passwords::set_generic_password(
                "org.netgo.rust",
                &self.account(scope)?,
                bytes,
            )
            .map_err(|e| Error::Platform(e.to_string()))
        }
        #[cfg(not(any(windows, target_os = "macos", target_os = "ios")))]
        {
            atomic_write(&self.root.join(crypto::hash(scope)), bytes)
        }
    }
}
pub fn seed(vault: &dyn Vault, scope: &str) -> Result<[u8; 32]> {
    match vault.read(scope)? {
        Some(bytes) => bytes
            .try_into()
            .map_err(|_| Error::Invalid("device_identity_corrupt")),
        None => {
            let seed = crypto::random_bytes::<32>();
            vault.write(scope, &seed)?;
            Ok(seed)
        }
    }
}
