//! Session owners coordinate authorization, media, input and an independent file worker.
use super::{
    device::{DirectApproval, Identity},
    files::{self, Files},
    input,
    ports::{Allowed, Controller, Endpoint, Sharer},
    wire::{self, Channels, Message},
};
use ed25519_dalek::VerifyingKey;
use netgo_domain::{
    crypto,
    media::{Capture, Codec, MAX_PCM, PictureConfig, PictureSettings},
    ticket, *,
};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, VecDeque},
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
mod command;
pub use command::ViewerCommand;
mod host;
mod host_input;
mod jobs;
mod lifecycle;
mod monitor;
mod packet;
mod picture;
mod playback;
mod transfers;
mod viewer;
use monitor::Monitor;
use transfers::{Rpc, host_commands, viewer_files};

use jobs::{Job, Jobs};
use lifecycle::{Gate, Reservation, deadline};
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
impl ViewerMode {
    pub fn direct(identity: Arc<Identity>, invitation: &str) -> Result<Self> {
        let (endpoint, key) = identity.destination(invitation)?;
        Ok(Self::Direct {
            identity,
            endpoint,
            key,
        })
    }
}
#[derive(Clone)]
pub enum HostMode {
    Direct {
        identity: Arc<Identity>,
        endpoint: std::net::SocketAddr,
    },
    Site {
        site: String,
        name: String,
        platform: String,
    },
}
pub struct Viewer {
    options: Arc<dyn Controller>,
    access: Mutex<Option<zeroize::Zeroizing<Vec<u8>>>>,
    feedback: Mutex<input::InputFeedback>,
    pub mode: ViewerMode,
    pub stop: CancellationToken,
    pub running: AtomicBool,
    jobs: Arc<Jobs>,
    configure: Mutex<Option<PictureConfig>>,
    commands: tokio::sync::Notify,
    gate: Arc<Gate>,
}
pub struct Host {
    options: Arc<dyn Sharer>,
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
    if !media::valid_format(width, height, fps) {
        return Err(Error::Invalid("remote_invalid_format"));
    }
    Ok(())
}

#[derive(Clone, Copy)]
struct VideoFormat {
    width: u32,
    height: u32,
    fps: u32,
    codec: Codec,
}

impl VideoFormat {
    fn new(width: u32, height: u32, fps: u32, codec: Codec) -> Result<Self> {
        check_format(width, height, fps)?;
        Ok(Self {
            width,
            height,
            fps,
            codec,
        })
    }

    fn from_message(value: &Value) -> Result<Self> {
        let (width, height, fps) = video_dimensions(value)?;
        let codec = serde_json::from_value(value["codec"].clone()).map_err(|_| Error::Protocol)?;
        Ok(Self {
            width,
            height,
            fps,
            codec,
        })
    }

    fn accepts(self, bytes: &[u8], needs_keyframe: bool) -> Result<bool> {
        match self.codec {
            Codec::H264 => Ok(!needs_keyframe || media::random_access(bytes)),
            Codec::Av1 => media::av1::inspect(bytes, self.width, self.height)
                .map(|keyframe| !needs_keyframe || keyframe)
                .ok_or(Error::Invalid("remote_invalid_format")),
        }
    }
}

/// Validate a native or wire format update before accepting its dimensions.
pub fn video_dimensions(value: &Value) -> Result<(u32, u32, u32)> {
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

fn request_capability(action: &str) -> Result<u32> {
    Ok(match action {
        "file.begin" | "file.write" | "file.commit" => CAP_UPLOAD,
        "file.list" | "file.open" | "file.read" => CAP_DOWNLOAD,
        "file.cancel" => CAP_VIEW,
        "clipboard.get" | "clipboard.set" => CAP_CLIPBOARD,
        _ => return Err(Error::Invalid("remote_invalid_command")),
    })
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
            let Ok(required) = request_capability(value["action"].as_str().unwrap_or("")) else {
                return false;
            };
            required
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
    fn unknown_commands_never_inherit_clipboard_access() {
        assert!(request_capability("clipboard.delete").is_err());
        assert!(request_capability("").is_err());
        assert_eq!(request_capability("clipboard.get").unwrap(), CAP_CLIPBOARD);
        assert_eq!(request_capability("file.write").unwrap(), CAP_UPLOAD);
        assert_eq!(request_capability("file.read").unwrap(), CAP_DOWNLOAD);
    }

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
        gate.set(CAP_VIEW, 0);
        assert!(gate.renew(CAP_VIEW, u64::MAX).is_err());
        assert!(!gate.allows(CAP_VIEW));
        gate.set(CAP_VIEW | CAP_AUDIO, u64::MAX);
        assert!(gate.renew(CAP_VIEW, 0).is_err());
        gate.stop.cancel();
        assert!(gate.renew(CAP_VIEW, u64::MAX).is_err());
    }
}
