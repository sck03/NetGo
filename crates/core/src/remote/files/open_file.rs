//! Validate the object actually opened, rather than trusting an earlier lstat.
use std::{
    fs::{File, OpenOptions},
    io,
    path::Path,
};

pub(super) fn download(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        // NONBLOCK also prevents a file replaced with a FIFO from blocking the
        // transfer worker before its ordinary-file metadata check can run.
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // Open the reparse point itself. This flag is atomic with the open,
        // unlike symlink_metadata followed by an ordinary File::open.
        const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let file = options.open(path);
    #[cfg(unix)]
    let file = file.map_err(|error| {
        if error.raw_os_error() == Some(libc::ELOOP) {
            return linked();
        }
        error
    });
    let file = file?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        if file.metadata()?.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(linked());
        }
    }
    Ok(file)
}

fn linked() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, "linked download file")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{io::Read, path::PathBuf};

    struct Directory(PathBuf);
    impl Directory {
        fn new() -> Self {
            static SEQUENCE: std::sync::atomic::AtomicUsize =
                std::sync::atomic::AtomicUsize::new(0);
            let root =
                Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.cache/tests/remote-file-open");
            let path = root.join(format!(
                "{}-{}",
                std::process::id(),
                SEQUENCE.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            ));
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }
    impl Drop for Directory {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.0).unwrap();
        }
    }

    #[test]
    fn opens_and_reads_an_ordinary_file() {
        let dir = Directory::new();
        let path = dir.0.join("download.txt");
        std::fs::write(&path, b"expected").unwrap();
        let mut contents = Vec::new();
        download(&path).unwrap().read_to_end(&mut contents).unwrap();
        assert_eq!(contents, b"expected");
    }

    #[test]
    fn rejects_file_replaced_with_a_link_after_validation() {
        let dir = Directory::new();
        let target = dir.0.join("download.txt");
        let secret = dir.0.join("secret.txt");
        std::fs::write(&target, b"public").unwrap();
        std::fs::write(&secret, b"private").unwrap();
        assert!(target.symlink_metadata().unwrap().is_file());
        std::fs::remove_file(&target).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&secret, &target).unwrap();
        #[cfg(windows)]
        if let Err(error) = std::os::windows::fs::symlink_file(&secret, &target) {
            if error.raw_os_error() == Some(1314) {
                eprintln!(
                    "symbolic link test requires Windows Developer Mode or symlink privilege"
                );
                return;
            }
            panic!("create test symbolic link: {error}");
        }
        assert_eq!(
            download(&target).unwrap_err().kind(),
            io::ErrorKind::InvalidInput
        );
    }

    #[cfg(unix)]
    #[test]
    fn replaced_fifo_does_not_wait_for_a_writer() {
        use std::{ffi::CString, os::unix::ffi::OsStrExt};
        let dir = Directory::new();
        let path = dir.0.join("download.pipe");
        let name = CString::new(path.as_os_str().as_bytes()).unwrap();
        // SAFETY: name is a valid, NUL-terminated path owned by this test.
        assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
        let file = download(&path).unwrap();
        assert!(!file.metadata().unwrap().is_file());
    }
}
