//! Privilege boundary. HTTP/application code cannot execute arbitrary system commands.
use netgo_domain::{Error, NetworkPolicy, Result};

pub trait Gateway: Send + Sync {
    fn apply(&self, policy: &NetworkPolicy) -> Result<()>;
    fn fail_closed(&self) -> Result<()>;
    fn status(&self) -> Result<serde_json::Value> {
        Err(Error::Unavailable("gateway_status_unavailable"))
    }
}
pub struct HelperClient {
    pub socket: std::path::PathBuf,
}
impl HelperClient {
    fn request(&self, value: &serde_json::Value) -> Result<serde_json::Value> {
        #[cfg(unix)]
        {
            use std::io::{BufRead, BufReader, Read, Write};
            let mut stream = std::os::unix::net::UnixStream::connect(&self.socket)
                .map_err(|e| Error::Platform(e.to_string()))?;
            stream.set_read_timeout(Some(std::time::Duration::from_secs(3)))?;
            stream.set_write_timeout(Some(std::time::Duration::from_secs(3)))?;
            let bytes = serde_json::to_vec(value)?;
            if bytes.len() >= 1_048_576 {
                return Err(Error::Capacity("gateway_capacity_exceeded"));
            }
            stream.write_all(&bytes)?;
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
            let _ = value;
            Err(Error::Unavailable("linux_gateway_required"))
        }
    }
}
impl Gateway for HelperClient {
    fn apply(&self, policy: &NetworkPolicy) -> Result<()> {
        let reply = self.request(&serde_json::json!({"operation":"apply","policy":policy}))?;
        verify_applied(&reply, policy.revision)
    }
    fn fail_closed(&self) -> Result<()> {
        self.request(&serde_json::json!({"operation":"clear"}))
            .map(|_| ())
    }
    fn status(&self) -> Result<serde_json::Value> {
        self.request(&serde_json::json!({"operation":"status"}))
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
