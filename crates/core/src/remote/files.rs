//! Ordered, hash-checked file exchange. Cancellation removes only owned staging files.
mod open_file;
use netgo_domain::{Error, Result, crypto};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs::{File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
};
pub const MAX_FILE: u64 = 1024 * 1024 * 1024;
pub const CHUNK: usize = 16 * 1024;
pub fn valid_name(name: &str) -> bool {
    if name.is_empty()
        || name.len() > 240
        || name.starts_with('.')
        || name.ends_with(['.', ' '])
        || name
            .chars()
            .any(|c| c.is_control() || "<>:\"/\\|?*".contains(c))
    {
        return false;
    }
    let stem = name.split('.').next().unwrap_or("").to_ascii_uppercase();
    !["CON", "PRN", "AUX", "NUL"].contains(&stem.as_str())
        && !(stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.as_bytes()[3].is_ascii_digit()
            && stem.as_bytes()[3] != b'0')
}
struct Transfer {
    file: Option<File>,
    temp: Option<PathBuf>,
    target: PathBuf,
    size: u64,
    offset: u64,
    hash: Sha256,
}
impl Drop for Transfer {
    fn drop(&mut self) {
        drop(self.file.take());
        if let Some(temp) = self.temp.take() {
            let _ = std::fs::remove_file(temp);
        }
    }
}
pub struct Files {
    root: PathBuf,
    transfers: BTreeMap<String, Transfer>,
}

pub(super) struct Chunk {
    pub bytes: Vec<u8>,
    pub digest: Option<String>,
}

impl Files {
    pub fn new(root: PathBuf) -> Result<Self> {
        if !root.is_absolute() {
            return Err(Error::Invalid("absolute_exchange_directory_required"));
        }
        std::fs::create_dir_all(&root)?;
        if std::fs::symlink_metadata(&root)?.file_type().is_symlink() {
            return Err(Error::Invalid("linked_exchange_directory"));
        }
        Ok(Self {
            root,
            transfers: BTreeMap::new(),
        })
    }
    fn path(&self, name: &str) -> Result<PathBuf> {
        if !valid_name(name) {
            return Err(Error::Invalid("remote_invalid_file_name"));
        }
        let path = self.root.join(name);
        if path
            .symlink_metadata()
            .is_ok_and(|m| m.file_type().is_symlink())
        {
            return Err(Error::Invalid("remote_linked_file"));
        }
        Ok(path)
    }

    fn reserve(&self, token: &str) -> Result<()> {
        if token.len() != 43
            || !token
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
        {
            return Err(Error::Invalid("remote_invalid_file_token"));
        }
        if self.transfers.len() >= 4 || self.transfers.contains_key(token) {
            return Err(Error::Capacity("remote_file_busy"));
        }
        Ok(())
    }

    pub(super) fn write(&mut self, token: &str, offset: u64, data: &[u8]) -> Result<u64> {
        let transfer = self
            .transfers
            .get_mut(token)
            .ok_or(Error::Invalid("remote_invalid_file_token"))?;
        if transfer.temp.is_none()
            || data.is_empty()
            || data.len() > CHUNK
            || offset != transfer.offset
            || transfer.offset + data.len() as u64 > transfer.size
        {
            return Err(Error::Invalid("remote_invalid_file_chunk"));
        }
        transfer
            .file
            .as_mut()
            .ok_or(Error::Invalid("remote_file_closed"))?
            .write_all(data)?;
        transfer.hash.update(data);
        transfer.offset += data.len() as u64;

        Ok(transfer.offset)
    }

    pub(super) fn read(&mut self, token: &str, offset: u64) -> Result<Chunk> {
        let transfer = self
            .transfers
            .get_mut(token)
            .ok_or(Error::Invalid("remote_invalid_file_token"))?;
        if transfer.temp.is_some()
            || offset != transfer.offset
            || transfer
                .file
                .as_ref()
                .ok_or(Error::Invalid("remote_file_closed"))?
                .metadata()?
                .len()
                != transfer.size
        {
            return Err(Error::Invalid("remote_file_changed"));
        }
        let mut data = vec![0; CHUNK.min((transfer.size - transfer.offset) as usize)];
        transfer
            .file
            .as_mut()
            .ok_or(Error::Invalid("remote_file_closed"))?
            .read_exact(&mut data)?;
        transfer.hash.update(&data);
        transfer.offset += data.len() as u64;
        let done = transfer.offset == transfer.size;

        let digest = done.then(|| hex::encode(transfer.hash.clone().finalize()));
        if done {
            self.transfers.remove(token);
        }
        Ok(Chunk {
            bytes: data,
            digest,
        })
    }

    fn list(&self, after: &str) -> Result<Value> {
        const PAGE: usize = 100;
        // Directory order is platform dependent. Keep only the next sorted page and lookahead.
        let mut page = BTreeMap::new();
        for entry in std::fs::read_dir(&self.root)? {
            let entry = entry?;
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            if name.as_str() <= after
                || !valid_name(&name)
                || (page.len() > PAGE && page.last_key_value().is_some_and(|(max, _)| name > *max))
            {
                continue;
            }
            let metadata = match entry.path().symlink_metadata() {
                Ok(metadata) => metadata,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(error) => return Err(error.into()),
            };
            if metadata.is_file() && metadata.len() <= MAX_FILE {
                page.insert(name, metadata.len());
                if page.len() > PAGE + 1 {
                    page.pop_last();
                }
            }
        }
        let more = page.len() > PAGE;
        let files: Vec<_> = page
            .into_iter()
            .take(PAGE)
            .map(|(name, size)| json!({"name":name, "size":size}))
            .collect();
        let next = if more {
            files[PAGE - 1]["name"].as_str().unwrap_or("")
        } else {
            ""
        };
        Ok(json!({"files":files,"next_after":next}))
    }

    pub fn execute(&mut self, request: &Value, allowed: impl Fn() -> bool) -> Result<Value> {
        if !allowed() {
            return Err(Error::Forbidden);
        }
        let action = request["action"]
            .as_str()
            .ok_or(Error::Invalid("remote_invalid_command"))?;
        let text = |key: &str| {
            request[key]
                .as_str()
                .ok_or(Error::Invalid("remote_invalid_command"))
        };
        let integer = |key: &str| {
            request[key]
                .as_u64()
                .ok_or(Error::Invalid("remote_invalid_command"))
        };
        match action {
            "file.cancel" => {
                self.transfers.remove(text("token")?);
                Ok(json!({"done":true}))
            }
            "file.list" => self.list(request["after"].as_str().unwrap_or("")),
            "file.begin" => {
                let token = text("token")?.to_owned();
                self.reserve(&token)?;
                let size = integer("size")?;
                if size > MAX_FILE {
                    return Err(Error::Invalid("remote_file_too_large"));
                }
                let target = self.path(text("name")?)?;
                if target.exists() {
                    return Err(Error::Invalid("remote_file_exists"));
                }

                let temp = self.root.join(format!(".netgo-{}.part", crypto::id()));
                let mut options = OpenOptions::new();
                options.write(true).create_new(true);
                #[cfg(unix)]
                {
                    use std::os::unix::fs::OpenOptionsExt;
                    options.mode(0o600);
                }
                let file = options.open(&temp)?;
                self.transfers.insert(
                    token.clone(),
                    Transfer {
                        file: Some(file),
                        temp: Some(temp),
                        target,
                        size,
                        offset: 0,
                        hash: Sha256::new(),
                    },
                );
                Ok(json!({"token":token,"offset":0}))
            }

            "file.commit" => {
                let token = text("token")?;
                let transfer = self
                    .transfers
                    .get_mut(token)
                    .ok_or(Error::Invalid("remote_invalid_file_token"))?;
                if transfer.temp.is_none()
                    || transfer.offset != transfer.size
                    || hex::encode(transfer.hash.clone().finalize()) != text("sha256")?
                {
                    return Err(Error::Invalid("remote_file_integrity"));
                }
                transfer
                    .file
                    .as_ref()
                    .ok_or(Error::Invalid("remote_file_closed"))?
                    .sync_all()?;
                drop(transfer.file.take());
                if !allowed() {
                    self.transfers.remove(token);
                    return Err(Error::Cancelled);
                }
                let temp = transfer.temp.as_ref().expect("upload");
                // hard_link publishes without replacing another writer's completed file.
                std::fs::hard_link(temp, &transfer.target)?;
                let temp = transfer.temp.take().expect("upload");
                std::fs::remove_file(temp)?;
                self.transfers.remove(token);
                Ok(json!({"done":true}))
            }
            "file.open" => {
                let token = text("token")?.to_owned();
                self.reserve(&token)?;
                let target = self.path(text("name")?)?;
                let file = open_file::download(&target).map_err(|error| {
                    if error.kind() == std::io::ErrorKind::InvalidInput {
                        Error::Invalid("remote_linked_file")
                    } else {
                        error.into()
                    }
                })?;
                let metadata = file.metadata()?;
                if !metadata.is_file() || metadata.len() > MAX_FILE {
                    return Err(Error::Invalid("remote_file_too_large"));
                }

                let size = metadata.len();
                self.transfers.insert(
                    token.clone(),
                    Transfer {
                        file: Some(file),
                        temp: None,
                        target,
                        size,
                        offset: 0,
                        hash: Sha256::new(),
                    },
                );
                Ok(json!({"token":token,"size":size}))
            }

            _ => Err(Error::Invalid("remote_invalid_command")),
        }
    }
}
pub fn command_valid(command: &Value) -> bool {
    let action = command["action"].as_str().unwrap_or("");
    match action {
        "upload" | "download" => {
            command["path"]
                .as_str()
                .is_some_and(|v| Path::new(v).is_absolute())
                && command["name"].as_str().is_some_and(valid_name)
        }
        "clipboard.set" => command["text"]
            .as_str()
            .is_some_and(super::input::valid_text),
        "file.list" => command
            .get("after")
            .is_none_or(|v| v.as_str().is_some_and(|s| s.is_empty() || valid_name(s))),
        "clipboard.get" | "cancel" => true,
        _ => false,
    }
}

#[cfg(test)]
mod command_tests {
    use super::*;

    #[test]
    fn clipboard_requires_nonempty_bounded_utf8() {
        for text in [
            "".to_owned(),
            "a\0b".into(),
            "é".repeat(super::super::input::TEXT_LIMIT / 2 + 1),
        ] {
            assert!(!command_valid(
                &json!({"action":"clipboard.set","text":text})
            ));
        }
        assert!(!command_valid(&json!({"action":"clipboard.set"})));
        assert!(command_valid(
            &json!({"action":"clipboard.set","text":"é".repeat(super::super::input::TEXT_LIMIT / 2)})
        ));
        assert!(command_valid(&json!({"action":"clipboard.get"})));
    }
}
