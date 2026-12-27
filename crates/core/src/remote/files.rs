//! Ordered, hash-checked file exchange. Cancellation removes only owned staging files.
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
pub const CHUNK: usize = 32768;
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
        if let Some(temp) = self.temp.take() {
            let _ = std::fs::remove_file(temp);
        }
    }
}
pub struct Files {
    root: PathBuf,
    transfers: BTreeMap<String, Transfer>,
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
    pub fn cancel(&mut self) {
        self.transfers.clear();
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
                self.cancel();
                Ok(json!({"done":true}))
            }
            "file.list" => {
                let mut rows = Vec::new();
                for entry in std::fs::read_dir(&self.root)? {
                    let entry = entry?;
                    let name = entry.file_name().to_string_lossy().into_owned();
                    let metadata = entry.path().symlink_metadata()?;
                    if valid_name(&name) && metadata.is_file() && metadata.len() <= MAX_FILE {
                        rows.push(json!({"name":name,"size":metadata.len()}));
                    }
                    if rows.len() >= 256 {
                        break;
                    }
                }
                rows.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
                Ok(json!({"files":rows}))
            }
            "file.begin" => {
                if self.transfers.len() >= 4 {
                    return Err(Error::Capacity("remote_file_busy"));
                }
                let size = integer("size")?;
                if size > MAX_FILE {
                    return Err(Error::Invalid("remote_file_too_large"));
                }
                let target = self.path(text("name")?)?;
                if target.exists() {
                    return Err(Error::Invalid("remote_file_exists"));
                }
                let token = crypto::id();
                let temp = self.root.join(format!(".netgo-{token}.part"));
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
            "file.write" => {
                let data = crypto::decode(text("data")?)?;
                let transfer = self
                    .transfers
                    .get_mut(text("token")?)
                    .ok_or(Error::Invalid("remote_invalid_file_token"))?;
                if transfer.temp.is_none()
                    || data.is_empty()
                    || data.len() > CHUNK
                    || integer("offset")? != transfer.offset
                    || transfer.offset + data.len() as u64 > transfer.size
                {
                    return Err(Error::Invalid("remote_invalid_file_chunk"));
                }
                transfer
                    .file
                    .as_mut()
                    .ok_or(Error::Invalid("remote_file_closed"))?
                    .write_all(&data)?;
                transfer.hash.update(&data);
                transfer.offset += data.len() as u64;
                if !allowed() {
                    self.cancel();
                    return Err(Error::Cancelled);
                }
                Ok(json!({"offset":transfer.offset}))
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
                    self.cancel();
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
                if self.transfers.len() >= 4 {
                    return Err(Error::Capacity("remote_file_busy"));
                }
                let target = self.path(text("name")?)?;
                let file = File::open(&target)?;
                let metadata = file.metadata()?;
                if !metadata.is_file() || metadata.len() > MAX_FILE {
                    return Err(Error::Invalid("remote_file_too_large"));
                }
                let token = crypto::id();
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
            "file.read" => {
                let token = text("token")?;
                let transfer = self
                    .transfers
                    .get_mut(token)
                    .ok_or(Error::Invalid("remote_invalid_file_token"))?;
                if transfer.temp.is_some()
                    || integer("offset")? != transfer.offset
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
                let offset = transfer.offset;
                let mut data = vec![0; CHUNK.min((transfer.size - transfer.offset) as usize)];
                transfer
                    .file
                    .as_mut()
                    .ok_or(Error::Invalid("remote_file_closed"))?
                    .read_exact(&mut data)?;
                transfer.hash.update(&data);
                transfer.offset += data.len() as u64;
                let done = transfer.offset == transfer.size;
                let mut result = json!({"offset":offset,"data":crypto::encode(&data),"done":done});
                if done {
                    result["sha256"] = hex::encode(transfer.hash.clone().finalize()).into();
                    self.transfers.remove(token);
                }
                if !allowed() {
                    return Err(Error::Cancelled);
                }
                Ok(result)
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
            .is_some_and(|v| v.len() <= 8192 && !v.contains('\0')),
        "clipboard.get" | "file.list" | "cancel" => true,
        _ => false,
    }
}
