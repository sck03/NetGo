#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]
#[cfg(all(target_os = "macos", not(target_arch = "aarch64")))]
compile_error!("NetGo macOS agent supports only Apple Silicon (arm64)");

use clap::Parser;
use netgo_core::{Client, network::NativeTun, rpc, vault::NativeVault};
use std::{path::PathBuf, sync::Arc};
#[derive(Parser)]
#[command(version, about = "NetGo Rust desktop network service")]
struct Args {
    #[arg(long)]
    root: PathBuf,
    #[arg(long)]
    endpoint: Option<String>,
    #[arg(long)]
    token_file: Option<PathBuf>,
    #[arg(long)]
    owner_uid: Option<u32>,
}
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args = Args::parse();
    let endpoint = args.endpoint.unwrap_or_else(|| rpc::endpoint(&args.root));
    let token = args
        .token_file
        .unwrap_or_else(|| args.root.join("agent.token"));
    let client = Client::new(
        args.root.clone(),
        Arc::new(NativeVault::new(args.root.join("vault"))),
        Arc::new(NativeTun),
    )?;
    netgo_core::runtime().block_on(rpc::run(client, &endpoint, &token, args.owner_uid))?;
    Ok(())
}
