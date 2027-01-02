//! Unix socket ownership stays with the login user across agent restarts.
use netgo_domain::{Error, Result};
use std::os::unix::fs::{FileTypeExt, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use tokio::net::UnixListener;

pub(super) struct SocketGuard(PathBuf, u64, u64);

impl Drop for SocketGuard {
    fn drop(&mut self) {
        if std::fs::symlink_metadata(&self.0).is_ok_and(|m| m.dev() == self.1 && m.ino() == self.2)
        {
            let _ = std::fs::remove_file(&self.0);
        }
    }
}

pub(super) fn assign(path: &Path, owner: u32) -> Result<()> {
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::CString::new(path.as_os_str().as_bytes())
        .map_err(|_| Error::Invalid("invalid_socket_path"))?;
    // SAFETY: path is NUL-terminated. lchown does not follow a replaced symlink.
    if unsafe { libc::lchown(path.as_ptr(), owner, !0) } != 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok(())
}

pub(super) async fn listen(
    endpoint: &str,
    requested: Option<u32>,
) -> Result<(UnixListener, SocketGuard, u32)> {
    // SAFETY: getuid has no arguments or preconditions.
    let owner = requested.unwrap_or_else(|| unsafe { libc::getuid() });
    if let Ok(meta) = std::fs::symlink_metadata(endpoint) {
        if !meta.file_type().is_socket() || meta.uid() != owner {
            return Err(Error::Invalid("invalid_socket_path"));
        }
        match tokio::time::timeout(
            std::time::Duration::from_secs(1),
            tokio::net::UnixStream::connect(endpoint),
        )
        .await
        {
            Ok(Err(e)) if e.kind() == std::io::ErrorKind::ConnectionRefused => {
                let current = std::fs::symlink_metadata(endpoint)?;
                if current.dev() != meta.dev() || current.ino() != meta.ino() {
                    return Err(Error::Invalid("invalid_socket_path"));
                }
                std::fs::remove_file(endpoint)?;
            }
            _ => return Err(Error::Invalid("network_service_already_running")),
        }
    }
    let listener = UnixListener::bind(endpoint)?;
    let meta = std::fs::symlink_metadata(endpoint)?;
    let guard = SocketGuard(PathBuf::from(endpoint), meta.dev(), meta.ino());
    std::fs::set_permissions(endpoint, std::fs::Permissions::from_mode(0o600))?;
    if requested.is_some() {
        assign(Path::new(endpoint), owner)?;
    }
    Ok((listener, guard, owner))
}
