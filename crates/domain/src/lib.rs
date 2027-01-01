//! Product rules and wire contracts. No UI, database, network engine or OS imports.
pub mod config;
pub mod contracts;
pub mod crypto;
pub mod error;
pub mod input;
pub mod inventory;
pub use input::{InputOutcome, RemoteInput};
pub mod media;
pub mod model;
pub mod policy;
pub mod ticket;

pub use config::*;
pub use contracts::*;
pub use error::{Error, Result};
pub use inventory::*;
pub use model::*;
pub use policy::*;

pub const PROTOCOL: u32 = 4;
pub const SCHEMA: u32 = 13;
pub const REMOTE_WIRE_VERSION: u32 = 11;
pub const VERSION: &str = match option_env!("NETGO_BUILD_VERSION") {
    Some(version) => version,
    None => env!("CARGO_PKG_VERSION"),
};
/// One JSON control body, excluding the transport envelope.
pub const MAX_CONTROL_BODY_BYTES: usize = 64 * 1024;
pub const CAP_VIEW: u32 = 1;
pub const CAP_INPUT: u32 = 2;
pub const CAP_AUDIO: u32 = 4;
pub const CAP_CLIPBOARD: u32 = 8;
pub const CAP_UPLOAD: u32 = 16;
pub const CAP_DOWNLOAD: u32 = 32;
pub const CAP_ALL: u32 = 63;
/// New viewers request only the picture and interactive control. Additional
/// devices and data channels require explicit selection in the client.
pub const DEFAULT_REMOTE_CAPS: u32 = CAP_VIEW | CAP_INPUT;

pub fn capabilities_valid(value: u32) -> bool {
    value & CAP_VIEW != 0 && value & !CAP_ALL == 0
}
