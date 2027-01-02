//! One typed command contract for native SDK, desktop IPC and Rust frontends.
use super::{MAX_PROFILE, Profile};
use netgo_domain::{Error, Result};
use serde::{Deserialize, Deserializer, Serialize, de::Error as _};
use serde_json::Value;
use zeroize::Zeroize;

#[derive(Serialize, Deserialize)]
#[serde(tag = "operation", rename_all = "snake_case")]
pub enum ClientRequest {
    Status,
    Profiles,
    Import {
        profile: ProfileInput,
        #[serde(default)]
        trusted: bool,
    },
    Connect {
        site: String,
        #[serde(flatten)]
        options: ConnectOptions,
    },
    Restore {
        site: String,
    },
    /// Automatic host recovery must never displace an interactive connection.
    RestoreSharing {
        site: String,
        binding: String,
    },
    Disconnect,
    Forget {
        site: String,
    },
    RemoteInventory {
        site: String,
        lease: String,
        after: String,
        search: String,
    },
    RemoteContext {
        site: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        generation: Option<u64>,
    },
    RemoteCommand {
        site: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        generation: Option<u64>,
        method: String,
        path: String,
        #[serde(default, deserialize_with = "control_body")]
        body: Option<Value>,
        #[serde(default)]
        idempotency: String,
    },
    SignPossession {
        site: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        generation: Option<u64>,
        message: String,
    },
    NetworkChanged {
        available: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        generation: Option<u64>,
    },
}

/// Credentials are never included in Debug output and are cleared on drop.
#[derive(Default, Serialize, Deserialize)]
pub struct ConnectOptions {
    pub alias: String,
    pub password: String,
    #[serde(default)]
    pub internet: bool,
    #[serde(default)]
    pub replace: bool,
    #[serde(default)]
    pub remember: bool,
}
impl Drop for ConnectOptions {
    fn drop(&mut self) {
        self.password.zeroize();
    }
}

/// Native bridges may supply UTF-8 profile text; Rust callers can pass the DTO.
#[derive(Serialize, Deserialize)]
#[serde(untagged)]
pub enum ProfileInput {
    Profile(Box<Profile>),
    Text(String),
}
impl ProfileInput {
    pub(super) fn into_profile(self) -> Result<Profile> {
        match self {
            Self::Profile(profile) => Ok(*profile),
            Self::Text(raw) if raw.len() <= MAX_PROFILE => Ok(serde_json::from_str(&raw)?),
            Self::Text(_) => Err(Error::Invalid("profile_too_large")),
        }
    }
}

impl ClientRequest {
    pub fn parse(value: Value) -> Result<Self> {
        if !matches!(
            value["operation"].as_str(),
            Some(
                "status"
                    | "profiles"
                    | "import"
                    | "connect"
                    | "restore"
                    | "restore_sharing"
                    | "disconnect"
                    | "forget"
                    | "remote_context"
                    | "remote_inventory"
                    | "remote_command"
                    | "sign_possession"
                    | "network_changed"
            )
        ) {
            return Err(Error::Invalid("invalid_client_operation"));
        }
        serde_json::from_value(value).map_err(|_| Error::Invalid("invalid_client_request"))
    }
    pub fn connect(
        site: impl Into<String>,
        alias: impl Into<String>,
        password: impl Into<String>,
        internet: bool,
        replace: bool,
        remember: bool,
    ) -> Self {
        Self::Connect {
            site: site.into(),
            options: ConnectOptions {
                alias: alias.into(),
                password: password.into(),
                internet,
                replace,
                remember,
            },
        }
    }
    pub fn import(profile: Profile, trusted: bool) -> Self {
        Self::Import {
            profile: ProfileInput::Profile(Box::new(profile)),
            trusted,
        }
    }
}

fn control_body<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<Option<Value>, D::Error> {
    match Value::deserialize(deserializer)? {
        Value::Null => Ok(None),
        Value::String(text) if text.is_empty() => Ok(None),
        Value::String(text) => serde_json::from_str(&text)
            .map(Some)
            .map_err(D::Error::custom),
        value => Ok(Some(value)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn native_control_text_and_rust_objects_share_one_command() {
        for body in [json!("{\"caps\":3}"), json!({"caps":3})] {
            let request = ClientRequest::parse(json!({
                "operation":"remote_command", "site":"s", "method":"POST",
                "path":"/netgo/v5/remote/sessions", "body":body
            }))
            .unwrap();
            assert_eq!(
                serde_json::to_value(request).unwrap()["body"],
                json!({"caps":3})
            );
        }
        for body in [Value::Null, json!("")] {
            assert!(matches!(ClientRequest::parse(json!({
                "operation":"remote_command", "site":"s", "method":"GET", "path":"/", "body":body
            })).unwrap(), ClientRequest::RemoteCommand { body: None, .. }));
        }
    }

    #[test]
    fn malformed_commands_fail_before_client_state_changes() {
        for value in [
            json!({"operation":"connect", "site":"s", "alias":"a"}),
            json!({"operation":"restore"}),
            json!({"operation":"network_changed", "available":"false"}),
            json!({"operation":"remote_command", "site":"s", "method":"POST", "path":"/", "body":"{"}),
        ] {
            assert!(matches!(
                ClientRequest::parse(value),
                Err(Error::Invalid("invalid_client_request"))
            ));
        }
        assert!(matches!(
            ClientRequest::parse(json!({"operation":"typo"})),
            Err(Error::Invalid("invalid_client_operation"))
        ));
    }

    #[test]
    fn connect_flags_survive_transport() {
        let value =
            serde_json::to_value(ClientRequest::connect("s", "a", "secret", true, true, true))
                .unwrap();
        let ClientRequest::Connect { site, options } = ClientRequest::parse(value).unwrap() else {
            panic!("connect required")
        };
        assert_eq!(site, "s");
        assert!(options.internet && options.replace && options.remember);
        assert_eq!(options.password, "secret");
    }
}
