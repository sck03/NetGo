//! Validate stale IPC endpoints without following links or waiting on a listener.
use netgo_domain::{Error, Result};
use std::os::{
    fd::{AsRawFd, FromRawFd, OwnedFd},
    unix::{
        ffi::OsStrExt,
        fs::{FileTypeExt, MetadataExt},
    },
};

/// Resolve the same service account for startup, recovery and uninstall. The
/// root-owned configuration is not the identity of the unprivileged server.
pub fn helper_uid() -> Result<u32> {
    account_uid(c"netgo")
}

fn account_uid(name: &std::ffi::CStr) -> Result<u32> {
    let mut buffer = vec![0u8; 1024];
    loop {
        // SAFETY: passwd contains only pointers and integers.
        let mut account: libc::passwd = unsafe { std::mem::zeroed() };
        let mut found = std::ptr::null_mut();
        // SAFETY: the record, buffer and result pointer are writable and stay
        // alive until pw_uid is copied; name is a valid NUL-terminated string.
        let status = unsafe {
            libc::getpwnam_r(
                name.as_ptr(),
                &mut account,
                buffer.as_mut_ptr().cast(),
                buffer.len(),
                &mut found,
            )
        };
        if status == libc::ERANGE && buffer.len() < 64 * 1024 {
            buffer.resize(buffer.len() * 2, 0);
            continue;
        }
        if status != 0 {
            return Err(std::io::Error::from_raw_os_error(status).into());
        }
        return if found.is_null() {
            Err(Error::Platform(
                "NetGo service account is missing; install the service or pass --allow-uid for a custom helper".into(),
            ))
        } else {
            Ok(account.pw_uid)
        };
    }
}

pub fn remove_stale_socket(path: &std::path::Path, uid: u32) -> Result<()> {
    let metadata = match path.symlink_metadata() {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error.into()),
    };
    if !metadata.file_type().is_socket() || ![0, uid].contains(&metadata.uid()) {
        return Err(Error::Invalid("invalid_helper_socket_path"));
    }
    // SAFETY: sockaddr_un consists entirely of integer fields and bytes.
    let mut address: libc::sockaddr_un = unsafe { std::mem::zeroed() };
    let bytes = path.as_os_str().as_bytes();
    if bytes.len() >= address.sun_path.len() || bytes.contains(&0) {
        return Err(Error::Invalid("invalid_socket_path"));
    }
    address.sun_family = libc::AF_UNIX as _;
    for (target, byte) in address.sun_path.iter_mut().zip(bytes) {
        *target = *byte as libc::c_char;
    }
    // SAFETY: the returned descriptor is checked before taking ownership;
    // nonblocking connect cannot hang on a full listener backlog.
    let descriptor = unsafe {
        libc::socket(
            libc::AF_UNIX,
            libc::SOCK_STREAM | libc::SOCK_NONBLOCK | libc::SOCK_CLOEXEC,
            0,
        )
    };
    if descriptor < 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    // SAFETY: this newly created descriptor has exactly one owner.
    let descriptor = unsafe { OwnedFd::from_raw_fd(descriptor) };
    // SAFETY: address is initialized, NUL-terminated and has the exact length
    // of its family and populated path. descriptor stays open for this call.
    let connected = unsafe {
        libc::connect(
            descriptor.as_raw_fd(),
            (&address as *const libc::sockaddr_un).cast(),
            (std::mem::offset_of!(libc::sockaddr_un, sun_path) + bytes.len() + 1)
                as libc::socklen_t,
        )
    };
    if connected == 0 {
        return Err(Error::Unavailable("helper_already_running"));
    }
    let error = std::io::Error::last_os_error();
    match error.raw_os_error() {
        Some(libc::ECONNREFUSED) => std::fs::remove_file(path).map_err(Into::into),
        Some(libc::ENOENT) => Ok(()),
        Some(libc::EAGAIN | libc::EINPROGRESS | libc::EALREADY) => {
            Err(Error::Unavailable("helper_already_running"))
        }
        _ => Err(error.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn helper_account_lookup_uses_the_named_account() {
        assert_eq!(account_uid(c"root").unwrap(), 0);
        assert!(matches!(
            account_uid(c"netgo-account-that-does-not-exist"),
            Err(Error::Platform(_))
        ));
    }
}
