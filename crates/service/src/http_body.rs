//! Limits for small control replies from external maintenance providers.
use netgo_domain::{Error, Result};

const MAX_PROVIDER_BODY_BYTES: usize = 1024 * 1024;

pub(crate) async fn read(
    mut response: reqwest::Response,
    limit: usize,
    invalid: &'static str,
) -> Result<Vec<u8>> {
    if response
        .content_length()
        .is_some_and(|size| size > limit as u64)
    {
        return Err(Error::Invalid(invalid));
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|error| Error::Transport(error.to_string()))?
    {
        if chunk.len() > limit - bytes.len() {
            return Err(Error::Invalid(invalid));
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

pub(crate) async fn json(
    response: reqwest::Response,
    invalid: &'static str,
) -> Result<serde_json::Value> {
    let bytes = read(response, MAX_PROVIDER_BODY_BYTES, invalid).await?;
    serde_json::from_slice(&bytes).map_err(|_| Error::Invalid(invalid))
}

#[cfg(test)]
#[path = "../../../tests/service/http_body.rs"]
mod tests;
