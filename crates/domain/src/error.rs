use thiserror::Error;

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Error)]
pub enum Error {
    #[error("unauthorized")]
    Unauthorized,
    #[error("forbidden")]
    Forbidden,
    #[error("not_found")]
    NotFound,
    #[error("edit_conflict")]
    EditConflict,
    #[error("session_conflict")]
    Conflict,
    #[error("account_conflict")]
    AccountConflict,
    #[error("protocol_incompatible")]
    Protocol,
    #[error("database_schema_incompatible")]
    Schema,
    #[error("control_cancelled")]
    Cancelled,
    #[error("{0}")]
    Invalid(&'static str),
    #[error("{0}")]
    Capacity(&'static str),
    #[error("{0}")]
    Unavailable(&'static str),
    #[error("storage_failure")]
    Storage(String),
    #[error("platform_failure")]
    Platform(String),
    #[error("transport_failure")]
    Transport(String),
    #[error("{0}")]
    Remote(String),
}

impl Error {
    pub fn status(&self) -> u16 {
        match self {
            Self::Invalid(code) => crate::control_status(code).unwrap_or(400),
            Self::Remote(code) => crate::control_status(code).unwrap_or(400),
            Self::Capacity(code) | Self::Unavailable(code) => {
                crate::control_status(code).unwrap_or(503)
            }
            Self::Unauthorized => 401,
            Self::Forbidden => 403,
            Self::NotFound => 404,
            Self::EditConflict | Self::Conflict | Self::AccountConflict => 409,
            Self::Protocol => 426,
            Self::Cancelled => 408,
            Self::Storage(_) | Self::Platform(_) => 500,
            Self::Transport(_) => 502,
            Self::Schema => 400,
        }
    }
    pub fn remote(code: &str) -> Self {
        match code {
            "unauthorized" => Self::Unauthorized,
            "forbidden" => Self::Forbidden,
            "not_found" => Self::NotFound,
            "session_conflict" => Self::Conflict,
            "edit_conflict" => Self::EditConflict,
            "protocol_incompatible" => Self::Protocol,
            code if !code.is_empty()
                && code.len() <= 80
                && code
                    .bytes()
                    .all(|v| v.is_ascii_lowercase() || v.is_ascii_digit() || v == b'_') =>
            {
                Self::Remote(code.into())
            }
            _ => Self::Invalid("operation_failed"),
        }
    }
}

impl From<std::io::Error> for Error {
    fn from(value: std::io::Error) -> Self {
        Self::Platform(value.to_string())
    }
}
impl From<serde_json::Error> for Error {
    fn from(_: serde_json::Error) -> Self {
        Self::Invalid("invalid_request")
    }
}
