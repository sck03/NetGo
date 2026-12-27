//! Shared client, network and remote runtime for desktop and native mobile hosts.
pub mod client;
pub mod http;
pub use netgo_network as network;
pub use netgo_platform::vault;
pub mod remote;
pub use netgo_platform::clock;
pub mod rpc;
pub use client::{Client, Status};

pub use netgo_platform::runtime;
