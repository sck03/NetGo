//! A single remote action after validating its wire representation.
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// Wire keys using the extended scan-code prefix. Keypad Enter is encoded separately.
pub const EXTENDED_KEYS: &[u32] = &[
    33, 34, 35, 36, 37, 38, 39, 40, 45, 46, 91, 92, 93, 111, 144, 163, 165,
];
pub const MAC_UNSUPPORTED_KEYS: &[u32] = &[93, 108, 132, 133, 134, 135];

#[derive(Debug, PartialEq, Clone, Deserialize, Serialize)]
#[serde(tag = "type", rename_all = "lowercase", deny_unknown_fields)]
pub enum RemoteInput {
    Move {
        x: u16,
        y: u16,
    },
    Wheel {
        delta: i32,
        #[serde(default)]
        horizontal: bool,
    },
    Button {
        button: u8,
        down: bool,
    },
    Key {
        code: u8,
        #[serde(default)]
        extended: bool,
        down: bool,
    },
    Text {
        text: Arc<str>,
        #[serde(
            default,
            deserialize_with = "present_id",
            skip_serializing_if = "Option::is_none"
        )]
        id: Option<u64>,
    },
    Release,
}

// An omitted id is allowed for direct typing. An explicit null is not a receipt id.
fn present_id<'de, D: serde::Deserializer<'de>>(de: D) -> Result<Option<u64>, D::Error> {
    u64::deserialize(de).map(Some)
}

impl RemoteInput {
    pub fn is_up(&self) -> bool {
        matches!(
            self,
            Self::Button { down: false, .. } | Self::Key { down: false, .. }
        )
    }

    pub fn kind(&self) -> &'static str {
        match self {
            Self::Move { .. } => "move",
            Self::Wheel { .. } => "wheel",
            Self::Button { .. } => "button",
            Self::Key { .. } => "key",
            Self::Text { .. } => "text",
            Self::Release => "release",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum InputOutcome {
    Applied,
    /// Unmatched up. Do not inject it or use it as evidence of recovery.
    Ignored,
    /// More text remains. The owner checks the grant before every subsequent slice.
    Pending,
}
