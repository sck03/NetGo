use clap::Parser;
#[derive(Parser)]
#[command(version)]
struct Args {
    #[arg(long)]
    config: std::path::PathBuf,
}
#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let config = serde_json::from_slice(&std::fs::read(Args::parse().config)?)?;
    netgo_service::relay::run(config).await?;
    Ok(())
}
