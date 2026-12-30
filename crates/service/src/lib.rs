//! Control-plane application and HTTP adapters.
pub mod certificates;
pub mod ddns;
pub mod deployment;
pub mod gateway;
mod http_body;
pub mod operations;
pub mod relay;

#[cfg(feature = "site")]
pub mod accounts;
#[cfg(feature = "site")]
pub mod auth;
#[cfg(feature = "site")]
pub mod http;
#[cfg(feature = "site")]
pub mod metrics;
#[cfg(feature = "site")]
mod plan;
#[cfg(feature = "site")]
pub mod remote;
#[cfg(feature = "site")]
pub mod sessions;
#[cfg(feature = "site")]
mod site;
#[cfg(all(test, feature = "site"))]
mod tests;
#[cfg(feature = "site")]
mod views;

#[cfg(feature = "site")]
pub use site::{Principal, Service};
