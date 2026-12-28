//! Session owners coordinate authorization, media, input and an independent file worker.
use super::{
    callbacks::{ClientOptions, HostOptions, control, cstring},
    device::Identity,
    files::{self, Files},
    input,
    wire::{self, Channels, Message},
};
use ed25519_dalek::VerifyingKey;
use netgo_domain::{crypto, ticket, *};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, VecDeque},
    ffi::c_void,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
    },
    time::Duration,
};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
mod authorization;
mod host;
mod jobs;
mod lifecycle;
mod monitor;
mod packet;
mod playback;
mod transfers;
mod viewer;
use monitor::Monitor;
use transfers::{Rpc, host_commands, viewer_files};

use jobs::{Job, Jobs};
use lifecycle::{ActiveContext, Gate, Reservation, active, deadline, release_input};
use packet::TransferPacket;

#[derive(Clone)]
pub enum ViewerMode {
    Direct {
        identity: Arc<Identity>,
        endpoint: std::net::SocketAddr,
        key: [u8; 32],
    },
    Site {
        site: String,
        host: String,
    },
}
pub type SelectAccess =
    unsafe extern "C" fn(*mut c_void, *const std::ffi::c_char, u32, *mut i64) -> u32;
#[derive(Clone)]
pub enum HostMode {
    Direct {
        identity: Arc<Identity>,
        endpoint: std::net::SocketAddr,
        select: Option<SelectAccess>,
    },
    Site {
        site: String,
        name: String,
        platform: String,
        select: Option<SelectAccess>,
    },
}
pub struct Viewer {
    pub options: Arc<ClientOptions>,
    pub mode: ViewerMode,
    pub stop: CancellationToken,
    pub running: AtomicBool,
    jobs: Arc<Jobs>,
    gate: Arc<Gate>,
}
pub struct Host {
    pub options: Arc<HostOptions>,
    pub mode: HostMode,
    pub stop: CancellationToken,
    pub running: AtomicBool,
    directory: String,
}

fn capabilities(value: &Value) -> Result<u32> {
    value["capabilities"]
        .as_u64()
        .and_then(|v| u32::try_from(v).ok())
        .filter(|&v| capabilities_valid(v))
        .ok_or(Error::Protocol)
}

fn check_format(width: u32, height: u32, fps: u32) -> Result<()> {
    if !(1..=16384).contains(&width) || !(1..=16384).contains(&height) || !(1..=120).contains(&fps)
    {
        return Err(Error::Invalid("remote_invalid_format"));
    }
    Ok(())
}

fn video_dimensions(value: &Value) -> Result<(u32, u32, u32)> {
    let number = |key: &str| {
        value[key]
            .as_u64()
            .and_then(|v| u32::try_from(v).ok())
            .ok_or(Error::Protocol)
    };
    let (width, height, fps) = (number("width")?, number("height")?, number("fps")?);
    check_format(width, height, fps)?;
    Ok((width, height, fps))
}

fn request_capability(action: &str) -> u32 {
    match action {
        "upload" | "file.begin" | "file.write" | "file.commit" => CAP_UPLOAD,
        "download" | "file.list" | "file.open" | "file.read" => CAP_DOWNLOAD,
        "cancel" | "file.cancel" => CAP_VIEW,
        _ => CAP_CLIPBOARD,
    }
}

fn message_allowed(gate: &Gate, message: &Message) -> bool {
    let cap = match message.kind {
        wire::CLOSE => return true,
        wire::AUDIO => CAP_AUDIO,
        wire::INPUT => CAP_INPUT,
        wire::FILE_WRITE => CAP_UPLOAD,
        wire::FILE_DATA => CAP_DOWNLOAD,
        wire::COMMAND => {
            let Ok(value) = message.value() else {
                return false;
            };
            request_capability(value["action"].as_str().unwrap_or(""))
        }
        wire::RESPONSE => message
            .value()
            .ok()
            .and_then(|v| v["_required_cap"].as_u64())
            .unwrap_or(CAP_VIEW as u64) as u32,
        _ => CAP_VIEW,
    };
    gate.allows(cap)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lease_cannot_restore_a_declined_capability() {
        let gate = Gate::new(CancellationToken::new());
        gate.set(CAP_VIEW, u64::MAX);
        assert!(!gate.renew(CAP_VIEW | CAP_INPUT, u64::MAX).unwrap());
        assert!(!gate.allows(CAP_INPUT));
        gate.set(CAP_VIEW | CAP_AUDIO, u64::MAX);
        assert!(gate.renew(CAP_VIEW, u64::MAX).unwrap());
        assert!(!gate.renew(CAP_VIEW | CAP_AUDIO, u64::MAX).unwrap());
        assert!(gate.renew(0, u64::MAX).is_err());
    }
}
