use clap::{Parser, Subcommand};
#[cfg(feature = "site")]
use netgo_service::operations;
#[cfg(feature = "site")]
#[path = "netgoctl/site.rs"]
mod site;

const VPS: bool = !cfg!(feature = "site");
const DEFAULT_CONFIG: &str = if VPS {
    "/etc/netgo-vps/relay.json"
} else {
    "/etc/netgo/site.json"
};
use std::path::PathBuf;
#[derive(Parser)]
#[command(version, about = "NetGo Rust administration and deployment")]
struct Args {
    #[arg(long, default_value = DEFAULT_CONFIG)]
    config: PathBuf,
    #[command(subcommand)]
    command: Option<Command>,
}
#[derive(Subcommand)]
enum Command {
    Menu,
    #[cfg(feature = "site")]
    #[command(flatten)]
    Site(site::Command),
    Doctor,
    Backup {
        #[arg(long)]
        output: PathBuf,
    },
    Restore {
        #[arg(long)]
        input: PathBuf,
        #[arg(long)]
        root: PathBuf,
    },
    Install {
        #[arg(long)]
        source: PathBuf,
        #[arg(long)]
        vps: bool,
        #[arg(long)]
        plan: bool,
    },
    Uninstall {
        #[arg(long)]
        vps: bool,
        #[arg(long)]
        purge: bool,
        #[arg(long)]
        plan: bool,
    },
    Service {
        action: String,
        #[arg(long)]
        vps: bool,
    },
    ImportVps {
        #[arg(long)]
        input: PathBuf,
        #[arg(long, default_value = "/etc/netgo-vps")]
        root: PathBuf,
    },
}
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args = Args::parse();
    match args.command.unwrap_or(Command::Menu) {
        #[cfg(feature = "site")]
        Command::Site(command) => site::run(command, &args.config)?,
        Command::Menu => menu(&args.config)?,
        Command::Doctor => doctor(&args.config)?,
        Command::Backup { output } => {
            netgo_service::deployment::backup(&args.config, &output)?;
            println!("{}", output.display());
        }
        Command::Restore { input, root } => {
            println!(
                "{}",
                netgo_service::deployment::restore(&input, &root)?.display()
            );
        }
        Command::Install { source, vps, plan } => {
            let vps = vps || VPS;
            println!(
                "{}",
                serde_json::to_string_pretty(&netgo_service::deployment::install(
                    &source, vps, plan
                )?)?
            );
        }
        Command::Uninstall { vps, purge, plan } => {
            let vps = vps || VPS;
            println!(
                "{}",
                serde_json::to_string_pretty(&netgo_service::deployment::uninstall(
                    vps, purge, plan
                )?)?
            );
        }
        Command::Service { action, vps } => {
            netgo_service::deployment::service(&action, vps || VPS)?;
        }
        Command::ImportVps { input, root } => {
            netgo_service::deployment::import_vps(&input, &root)?;
            println!("VPS 配置已导入，请重启中继服务。");
        }
    }
    Ok(())
}
fn line(label: &str) -> Result<String, Box<dyn std::error::Error>> {
    use std::io::Write;
    print!("{label}：");
    std::io::stdout().flush()?;
    let mut value = String::new();
    if std::io::stdin().read_line(&mut value)? == 0 {
        return Err(std::io::Error::from(std::io::ErrorKind::UnexpectedEof).into());
    }
    Ok(value.trim().into())
}
fn menu(config_path: &std::path::Path) -> Result<(), Box<dyn std::error::Error>> {
    let vps = VPS;
    loop {
        if vps {
            println!("\nNetGo 中继管理\n1) 启动服务\n2) 查看运行状态\n3) 导入节点配置");
        } else {
            println!(
                "\nNetGo 站点管理\n1) 首次配置 / 启动服务\n2) 查看运行状态\n3) 配对 VPS\n4) 导出客户端站点\n5) 网络与证书设置"
            );
        }
        println!(
            "6) 诊断\n7) 备份\n8) 重启服务\n9) 卸载（保留数据）\n10) 更新程序\n11) 从备份恢复到新目录\n0) 退出"
        );
        let choice = line("选择")?;
        let operation = (|| -> Result<(), Box<dyn std::error::Error>> {
            match choice.as_str() {
                "0" => return Ok(()),
                "1" => {
                    #[cfg(feature = "site")]
                    if !config_path.exists() {
                        let host = line("LAN 服务端 IP")?;
                        let interface = line("LAN 网卡名称")?;
                        let cidr = line("LAN 网段，例如 192.168.1.0/24")?;
                        let root = config_path.parent().ok_or("无效配置目录")?;
                        let path =
                            operations::initialize(root, &host, 10443, "NetGo", &interface, &cidr)?;
                        let service = operations::service(operations::load(&path)?)?;
                        service.initialize_admin("admin", &site::password()?)?;
                    }
                    netgo_service::deployment::service("start", vps)?;
                }
                "2" => netgo_service::deployment::service("status", vps)?,
                "3" if vps => {
                    netgo_service::deployment::import_vps(
                        &PathBuf::from(line("配对包路径")?),
                        config_path.parent().ok_or("无效配置目录")?,
                    )?;
                    println!("请重启中继服务以应用新配置。");
                }
                #[cfg(feature = "site")]
                "3" => {
                    netgo_service::deployment::pair(
                        config_path,
                        line("VPS 公网 IP")?.parse()?,
                        false,
                        &PathBuf::from(line("输出配对包路径")?),
                    )?;
                    println!("请重启站点服务，再重新导出客户端配置。");
                }
                #[cfg(feature = "site")]
                "4" => {
                    let config = operations::load(config_path)?;
                    operations::private_write(
                        &PathBuf::from(line("输出站点文件路径")?),
                        &serde_json::to_vec_pretty(&config.site)?,
                    )?;
                }
                #[cfg(feature = "site")]
                "5" => println!(
                    "使用 ng bypass、ng candidate 或 ng certificate 设置；详细参数见 --help。"
                ),
                "6" => doctor(config_path)?,
                "7" => netgo_service::deployment::backup(
                    config_path,
                    &PathBuf::from(line("备份输出路径")?),
                )?,
                "8" => netgo_service::deployment::service("restart", vps)?,
                "10" => {
                    let source = PathBuf::from(line("新构建包目录")?);
                    netgo_service::deployment::service("stop", vps)?;
                    netgo_service::deployment::install(&source, vps, false)?;
                    netgo_service::deployment::service("start", vps)?;
                }
                "11" => {
                    let input = PathBuf::from(line("备份文件")?);
                    let root = PathBuf::from(line("新的恢复目录")?);
                    println!(
                        "{}",
                        netgo_service::deployment::restore(&input, &root)?.display()
                    );
                }
                "9" => {
                    netgo_service::deployment::uninstall(vps, false, false)?;
                }
                _ => println!("请选择菜单中的编号"),
            };
            Ok(())
        })();
        if let Err(error) = operation {
            eprintln!("操作失败：{error}");
        }
        if choice == "0" || choice == "9" {
            break;
        }
    }
    Ok(())
}
fn doctor(config: &std::path::Path) -> Result<(), Box<dyn std::error::Error>> {
    #[cfg(feature = "site")]
    let report = operations::doctor(&operations::load(config)?);
    #[cfg(not(feature = "site"))]
    let report = vps_doctor(config);
    println!("{}", serde_json::to_string_pretty(&report)?);
    Ok(())
}
#[cfg(not(feature = "site"))]
fn vps_doctor(config: &std::path::Path) -> serde_json::Value {
    let root = config
        .parent()
        .unwrap_or(std::path::Path::new("/etc/netgo-vps"));
    let checks: Vec<_> = netgo_service::deployment::VPS
        .iter()
        .map(|name| {
            let status = if root.join(name).is_file() {
                "ok"
            } else {
                "missing"
            };
            serde_json::json!({"name":name,"status":status})
        })
        .collect();
    serde_json::json!({"version":netgo_domain::VERSION,"runtime":"rust-vps","checks":checks})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn administration_matches_package_role() {
        let parse = |command| Args::try_parse_from(["netgoctl", command]);
        let doctor = parse("doctor").unwrap();
        assert_eq!(doctor.config, std::path::Path::new(DEFAULT_CONFIG));
        assert_eq!(doctor.config.ends_with("relay.json"), VPS);
        assert_eq!(parse("acme-renew").is_ok(), !VPS);
        assert!(Args::try_parse_from(["netgoctl", "backup", "--output", "backup.zip"]).is_ok());
        assert!(Args::try_parse_from(["netgoctl", "import-vps", "--input", "pair.zip"]).is_ok());
    }
}
