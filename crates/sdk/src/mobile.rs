//! Shared command execution for C and JNI callers.
use netgo_core::{Client, client::ClientRequest};
use netgo_domain::{Error, Result, crypto};
use std::sync::Arc;

// iOS permits the containing app to forget a saved login while the tunnel is stopped.
// Only login items live in the shared access group. Device keys stay provider-private.
pub(super) fn storage_account(scope: &str) -> std::ffi::CString {
    #[cfg(target_os = "ios")]
    if let Some(site) = scope.strip_prefix("remember:") {
        return crate::remote::callbacks::cstring(&format!("login_{site}"));
    }
    std::ffi::CString::new(format!("key_{}", crypto::challenge(scope)))
        .expect("encoded key identifier")
}

/// The caller keeps any native activity reference alive for this synchronous operation.
pub(super) fn execute(
    client: &Arc<Client>,
    input: &[u8],
    active: Option<&dyn Fn() -> bool>,
) -> Result<serde_json::Value> {
    if input.len() > netgo_core::client::MAX_ENVELOPE {
        return Err(Error::Invalid("request_too_large"));
    }
    let request = serde_json::from_slice(input)?;
    netgo_core::client::check_request(&request, input.len())?;
    let request = ClientRequest::parse(request)?;
    let Some(active) = active else {
        return netgo_core::runtime().block_on(client.execute_request(request));
    };
    if !active() {
        return Err(Error::Cancelled);
    }
    netgo_core::runtime().block_on(async {
        let future = client.execute_request(request);
        tokio::pin!(future);
        let mut ticker = tokio::time::interval(std::time::Duration::from_millis(20));
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        ticker.tick().await;
        loop {
            tokio::select! {
                result = &mut future => return result,
                _ = ticker.tick() => {
                    if !active() { return Err(Error::Cancelled); }
                }
            }
        }
    })
}

pub(super) fn response(result: Result<serde_json::Value>) -> serde_json::Value {
    result.unwrap_or_else(|error| serde_json::json!({"error":error.to_string()}))
}
