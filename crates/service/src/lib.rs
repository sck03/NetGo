//! Control-plane application and HTTP adapters.
pub mod accounts;
pub mod auth;
pub mod certificates;
pub mod ddns;
pub mod deployment;
pub mod gateway;
pub mod http;
mod http_body;
pub mod metrics;
pub mod operations;
mod plan;
pub mod relay;
pub mod remote;
pub mod sessions;
#[cfg(test)]
mod tests;
mod views;

use ed25519_dalek::SigningKey;
use netgo_domain::{Credential, Device, Error, Result, ServerConfig, User, now};
use netgo_store::{Kind, Repository, UnitOfWork, get};
use std::sync::Arc;

#[derive(Clone)]
pub struct Service {
    pub repository: Arc<dyn Repository>,
    pub config: Arc<ServerConfig>,
    pub signing_key: Arc<SigningKey>,
    pub gate: Arc<dyn gateway::Gateway>,
    pub started: std::time::Instant,
    pub metrics: Arc<metrics::Metrics>,
}
#[derive(Clone)]
pub struct Principal {
    pub token_hash: String,
    pub credential: Credential,
    pub user: User,
    pub device: Device,
}
impl Service {
    pub fn principal(unit: &dyn UnitOfWork, token_hash: &str, admin: bool) -> Result<Principal> {
        let credential: Credential =
            get(unit, Kind::Credential, token_hash).map_err(|_| Error::Unauthorized)?;
        let user: User =
            get(unit, Kind::User, &credential.user_id).map_err(|_| Error::Unauthorized)?;
        let device: Device =
            get(unit, Kind::Device, &credential.device_id).map_err(|_| Error::Unauthorized)?;
        if credential.expires_at <= now()
            || !user.active(now())
            || user.auth_revision != credential.auth_revision
            || device.user_id != user.id
        {
            return Err(Error::Unauthorized);
        }
        if admin && user.role != "admin" {
            return Err(Error::Forbidden);
        }
        Ok(Principal {
            token_hash: token_hash.into(),
            credential,
            user,
            device,
        })
    }
    pub fn audit(unit: &mut dyn UnitOfWork, actor: &str, action: &str, object: &str) -> Result<()> {
        unit.audit(actor, action, object, &now().to_rfc3339())
    }
}
