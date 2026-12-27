use clap::Parser;
#[derive(Parser)]
struct Args {
    action: String,
    name: String,
    value: String,
    #[arg(long, default_value = "/etc/netgo/ddns.json")]
    config: std::path::PathBuf,
}
#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args = Args::parse();
    let config = serde_json::from_slice(&std::fs::read(args.config)?)?;
    netgo_service::certificates::dns_challenge(&config, &args.action, &args.name, &args.value)
        .await?;
    Ok(())
}
