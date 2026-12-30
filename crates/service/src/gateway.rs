//! Privilege boundary. HTTP/application code cannot execute arbitrary system commands.
use netgo_domain::{Error, NetworkPolicy, Result};
pub mod lifecycle;
pub mod nft;

pub const MAX_POLICY_BYTES: usize = 4 * 1024 * 1024;

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(tag = "operation", rename_all = "snake_case", deny_unknown_fields)]
pub enum HelperRequest {
    Apply { policy: Box<NetworkPolicy> },
    Clear,
    Status,
}

/// Serialize exactly once before commit. The newline belongs to the IPC budget.
pub struct Delivery {
    pub revision: u64,
    body: Vec<u8>,
}

impl Delivery {
    pub fn prepare(policy: NetworkPolicy) -> Result<Self> {
        policy.validate_capacity()?;
        let revision = policy.revision;
        let body = serde_json::to_vec(&HelperRequest::Apply {
            policy: Box::new(policy),
        })?;
        if body.len() >= MAX_POLICY_BYTES {
            return Err(Error::Capacity("gateway_capacity_exceeded"));
        }
        Ok(Self { revision, body })
    }
}

pub trait Gateway: Send + Sync {
    fn apply(&self, policy: &Delivery) -> Result<()>;
    fn fail_closed(&self) -> Result<()>;
    fn status(&self) -> Result<serde_json::Value> {
        Err(Error::Unavailable("gateway_status_unavailable"))
    }
}
pub struct HelperClient {
    pub socket: std::path::PathBuf,
}
impl HelperClient {
    fn request(&self, bytes: &[u8]) -> Result<serde_json::Value> {
        #[cfg(unix)]
        {
            use std::io::{BufRead, BufReader, Read, Write};
            let mut stream = std::os::unix::net::UnixStream::connect(&self.socket)
                .map_err(|e| Error::Platform(e.to_string()))?;
            stream.set_read_timeout(Some(std::time::Duration::from_secs(3)))?;
            stream.set_write_timeout(Some(std::time::Duration::from_secs(3)))?;
            stream.write_all(bytes)?;
            stream.write_all(b"\n")?;
            let mut reply = String::new();
            BufReader::new(stream).take(4096).read_line(&mut reply)?;
            let reply: serde_json::Value = serde_json::from_str(&reply)?;
            if reply["ok"] != true {
                return Err(Error::Unavailable("gateway_apply_failed"));
            }
            Ok(reply)
        }
        #[cfg(not(unix))]
        {
            let _ = bytes;
            Err(Error::Unavailable("linux_gateway_required"))
        }
    }
}
impl Gateway for HelperClient {
    fn apply(&self, policy: &Delivery) -> Result<()> {
        let reply = self.request(&policy.body)?;
        verify_applied(&reply, policy.revision)
    }
    fn fail_closed(&self) -> Result<()> {
        self.request(&serde_json::to_vec(&HelperRequest::Clear)?)
            .map(|_| ())
    }
    fn status(&self) -> Result<serde_json::Value> {
        self.request(&serde_json::to_vec(&HelperRequest::Status)?)
    }
}

pub(crate) fn verify_applied(reply: &serde_json::Value, revision: u64) -> Result<()> {
    if reply["running"] == true
        && reply["applied"] == true
        && reply["recovering"] != true
        && reply["revision"].as_u64() == Some(revision)
    {
        Ok(())
    } else {
        Err(Error::Unavailable("gateway_apply_failed"))
    }
}

#[test]
fn delivery_requires_live_matching_revision() {
    use serde_json::json;
    let mut status = json!({"ok":true,"running":true,"applied":true,"revision":9});
    assert!(verify_applied(&status, 9).is_ok());
    assert!(verify_applied(&status, 8).is_err());
    status["running"] = false.into();
    assert!(verify_applied(&status, 9).is_err());
    status["running"] = true.into();
    status["applied"] = false.into();
    assert!(verify_applied(&status, 9).is_err());
}
