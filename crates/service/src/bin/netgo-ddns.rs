use clap::Parser;
#[derive(Parser)]
#[command(version)]
struct Args {
    #[arg(long)]
    config: std::path::PathBuf,
    #[arg(long)]
    once: bool,
}
#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args = Args::parse();
    let config = serde_json::from_slice(&std::fs::read(args.config)?)?;
    if args.once {
        netgo_service::ddns::update(&config).await?;
    } else {
        netgo_service::ddns::run(config).await?;
    }
    Ok(())
}
