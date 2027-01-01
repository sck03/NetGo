//! Native callers deserialize once. In-process callers pass the same command
//! by value. Local paths belong to this process and are never sent to a peer.
use super::*;
use serde::Deserialize;

#[derive(Debug, Deserialize)]
#[serde(tag = "action", deny_unknown_fields)]
pub enum ViewerCommand {
    #[serde(rename = "session.configure")]
    Configure(PictureConfig),
    #[serde(rename = "upload")]
    Upload { path: PathBuf, name: String },
    #[serde(rename = "download")]
    Download { path: PathBuf, name: String },
    #[serde(rename = "file.list")]
    List {
        #[serde(default)]
        after: String,
    },
    #[serde(rename = "clipboard.get")]
    GetClipboard {},
    #[serde(rename = "clipboard.set")]
    SetClipboard { text: String },
    #[serde(rename = "cancel")]
    Cancel {
        // Omission requests all transfers. Explicit null must not do so.
        #[serde(default, deserialize_with = "transfer_id")]
        transfer_id: Option<u64>,
    },
}

fn transfer_id<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> std::result::Result<Option<u64>, D::Error> {
    u64::deserialize(d).map(Some)
}

impl ViewerCommand {
    pub(super) fn validate(&self) -> Result<()> {
        let valid = match self {
            Self::Configure(config) => return config.validate(),
            Self::Upload { path, name } | Self::Download { path, name } => {
                path.is_absolute() && path.to_str().is_some() && files::valid_name(name)
            }
            Self::List { after } => after.is_empty() || files::valid_name(after),
            Self::SetClipboard { text } => input::valid_text(text),
            Self::Cancel { transfer_id } => *transfer_id != Some(0),
            Self::GetClipboard {} => true,
        };
        valid
            .then_some(())
            .ok_or(Error::Invalid("remote_invalid_command"))
    }

    pub(super) fn required(&self) -> u32 {
        match self {
            Self::Configure(config) => picture::required(*config),
            Self::Upload { .. } => CAP_UPLOAD,
            Self::Download { .. } | Self::List { .. } => CAP_DOWNLOAD,
            Self::GetClipboard {} | Self::SetClipboard { .. } => CAP_CLIPBOARD,
            Self::Cancel { .. } => CAP_VIEW,
        }
    }

    pub(super) fn action(&self) -> &'static str {
        match self {
            Self::Configure(_) => "session.configure",
            Self::Upload { .. } => "upload",
            Self::Download { .. } => "download",
            Self::List { .. } => "file.list",
            Self::GetClipboard {} => "clipboard.get",
            Self::SetClipboard { .. } => "clipboard.set",
            Self::Cancel { .. } => "cancel",
        }
    }

    pub(super) fn transfer(&self) -> Option<(&std::path::Path, &str)> {
        match self {
            Self::Upload { path, name } | Self::Download { path, name } => Some((path, name)),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn valid(value: Value) -> bool {
        serde_json::from_value::<ViewerCommand>(value).is_ok_and(|c| c.validate().is_ok())
    }

    #[test]
    fn viewer_commands_reject_invalid_and_ambiguous_fields() {
        for command in [
            json!({"action":"clipboard.set"}),
            json!({"action":"clipboard.get","text":"unexpected"}),
            json!({"action":"file.list","after":"../file"}),
            json!({"action":"upload","path":"relative","name":"file"}),
            json!({"action":"cancel","transfer_id":null}),
            json!({"action":"cancel","transfer_id":0}),
            json!({"action":"cancel","id":7}),
            json!({"action":"session.configure","other":2}),
            json!({"action":"unknown"}),
        ] {
            assert!(!valid(command));
        }
        for text in [
            String::new(),
            "a\0b".into(),
            "é".repeat(input::TEXT_LIMIT / 2 + 1),
        ] {
            assert!(!valid(json!({"action":"clipboard.set","text":text})));
        }
        assert!(valid(
            json!({"action":"clipboard.set","text":"é".repeat(input::TEXT_LIMIT / 2)})
        ));
        for command in [
            json!({"action":"clipboard.get"}),
            json!({"action":"file.list"}),
            json!({"action":"cancel"}),
            json!({"action":"cancel","transfer_id":3}),
            json!({"action":"session.configure","quality":0}),
        ] {
            assert!(valid(command));
        }
    }
}
