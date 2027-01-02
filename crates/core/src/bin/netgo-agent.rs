#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]
#[cfg(all(target_os = "macos", not(target_arch = "aarch64")))]
compile_error!("NetGo macOS agent supports only Apple Silicon (arm64)");

#[cfg(windows)]
#[path = "agent/service.rs"]
mod service;

use clap::Parser;
use netgo_core::{Client, network::NativeTun, rpc, vault::NativeVault};
use std::{path::PathBuf, sync::Arc};
#[derive(Parser)]
#[command(version, about = "NetGo Rust desktop network service")]
struct Args {
    #[arg(long)]
    #[cfg_attr(windows, arg(required_unless_present = "windows_service"))]
    #[cfg_attr(not(windows), arg(required = true))]
    root: Option<PathBuf>,
    #[cfg(windows)]
    #[arg(long, conflicts_with_all = ["root", "endpoint", "token_file", "owner_uid"])]
    windows_service: bool,
    #[arg(long)]
    endpoint: Option<String>,
    #[arg(long)]
    token_file: Option<PathBuf>,
    #[arg(long)]
    owner_uid: Option<u32>,
}
fn create_client(root: PathBuf) -> netgo_domain::Result<Arc<Client>> {
    let vault = Arc::new(NativeVault::new(root.join("vault")));
    Client::new(root, vault, Arc::new(NativeTun))
}

async fn shutdown() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        if let Ok(mut term) = signal(SignalKind::terminate()) {
            tokio::select! {
                _ = term.recv() => {}
                _ = tokio::signal::ctrl_c() => {}
            }
            return;
        }
    }
    let _ = tokio::signal::ctrl_c().await;
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args = Args::parse();
    #[cfg(windows)]
    if args.windows_service {
        return Ok(service::dispatch()?);
    }
    let root = args.root.ok_or("missing --root")?;
    let server = rpc::AgentServer {
        endpoint: args.endpoint.unwrap_or_else(|| rpc::endpoint(&root)),
        token_file: args.token_file.unwrap_or_else(|| root.join("agent.token")),
        owner_uid: args.owner_uid,
        #[cfg(windows)]
        owner: None,
    };
    netgo_core::runtime().block_on(server.run(create_client(root)?, shutdown(), || Ok(())))?;
    Ok(())
}

#[cfg(all(test, windows))]
#[test]
fn service_has_no_caller_provided_paths() {
    assert!(Args::try_parse_from(["agent"]).is_err());
    assert!(Args::try_parse_from(["agent", "--root", "test"]).is_ok());
    assert!(Args::try_parse_from(["agent", "--windows-service"]).is_ok());
    for param in ["--root", "--token-file", "--endpoint", "--owner-uid"] {
        assert!(Args::try_parse_from(["agent", "--windows-service", param, "1"]).is_err());
    }
}
