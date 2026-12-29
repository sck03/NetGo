use clap::{Parser, Subcommand};
use netgo_service::operations;
use std::path::PathBuf;
#[derive(Parser)]
#[command(version, about = "NetGo Rust administration and deployment")]
struct Args {
    #[arg(long, default_value = "/etc/netgo/site.json")]
    config: PathBuf,
    #[command(subcommand)]
    command: Option<Command>,
}
#[derive(Subcommand)]
enum Command {
    Menu,
    Init {
        #[arg(long, default_value = "/etc/netgo")]
        root: PathBuf,
        #[arg(long)]
        host: String,
        #[arg(long, default_value_t = 10443)]
        port: u16,
        #[arg(long, default_value = "NetGo")]
        name: String,
        #[arg(long)]
        lan_interface: String,
        #[arg(long)]
        lan_cidr: String,
    },
    Admin {
        #[arg(long, default_value = "admin")]
        alias: String,
    },
    Export {
        #[arg(long)]
        output: PathBuf,
    },
    Password {
        #[arg(long)]
        user_id: String,
    },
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
    Pair {
        #[arg(long)]
        host: std::net::IpAddr,
        #[arg(long)]
        shared443: bool,
        #[arg(long)]
        output: PathBuf,
    },
    ImportVps {
        #[arg(long)]
        input: PathBuf,
        #[arg(long, default_value = "/etc/netgo-vps")]
        root: PathBuf,
    },
    Bypass {
        #[arg(long)]
        gateway: std::net::Ipv4Addr,
        #[arg(long,num_args=1..)]
        dns: Vec<std::net::IpAddr>,
        #[arg(long)]
        fake_ip: Option<String>,
        #[arg(long)]
        disable: bool,
    },
    Candidate {
        #[arg(long)]
        id: String,
        #[arg(long)]
        address: String,
        #[arg(long)]
        remove: bool,
    },
    Certificate {
        #[arg(long)]
        certificate: PathBuf,
        #[arg(long)]
        key: PathBuf,
    },
    Acme {
        #[arg(long)]
        domain: String,
        #[arg(long)]
        email: String,
        #[arg(long, default_value = "/opt/netgo/netgo-dns-hook")]
        dns_hook: PathBuf,
        #[arg(long)]
        staging: bool,
        #[arg(long)]
        agree_terms: bool,
    },
    AcmeRenew,
}
fn password() -> Result<String, Box<dyn std::error::Error>> {
    if let Ok(password) = std::env::var("NETGO_PASSWORD") {
        return Ok(password);
    }
    Ok(rpassword::prompt_password("密码（至少 12 个字符）：")?)
}
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = Args::parse();
    if is_vps() && args.config == std::path::Path::new("/etc/netgo/site.json") {
        args.config = PathBuf::from("/etc/netgo-vps/relay.json");
    }
    match args.command.unwrap_or(Command::Menu) {
        Command::AcmeRenew => {
            netgo_platform::runtime().block_on(netgo_service::certificates::renew(&args.config))?;
        }
        Command::Menu => menu(&args.config)?,
        Command::Acme {
            domain,
            email,
            dns_hook,
            staging,
            agree_terms,
        } => {
            netgo_platform::runtime().block_on(netgo_service::certificates::provision(
                &args.config,
                &domain,
                &email,
                &dns_hook,
                staging,
                agree_terms,
            ))?;
            println!("证书已保存，请重启服务并导出更新后的站点配置");
        }
        Command::Init {
            root,
            host,
            port,
            name,
            lan_interface,
            lan_cidr,
        } => {
            let path =
                operations::initialize(&root, &host, port, &name, &lan_interface, &lan_cidr)?;
            println!("{}", path.display());
        }
        Command::Admin { alias } => {
            let service = operations::service(operations::load(&args.config)?)?;
            service.initialize_admin(&alias, &password()?)?;
            println!("管理员已创建");
        }
        Command::Export { output } => {
            let config = operations::load(&args.config)?;
            operations::private_write(&output, &serde_json::to_vec_pretty(&config.site)?)?;
            println!("{}", output.display());
        }
        Command::Password { user_id } => {
            let service = operations::service(operations::load(&args.config)?)?;
            service.reset_password(&user_id, &password()?)?;
            println!("密码已更新，旧凭据已撤销");
        }
        Command::Doctor => {
            if is_vps() {
                println!("{}", vps_doctor(&args.config));
                return Ok(());
            }
            println!(
                "{}",
                serde_json::to_string_pretty(&operations::doctor(&operations::load(
                    &args.config
                )?))?
            );
        }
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
            let vps = vps || is_vps();
            println!(
                "{}",
                serde_json::to_string_pretty(&netgo_service::deployment::install(
                    &source, vps, plan
                )?)?
            );
        }
        Command::Uninstall { vps, purge, plan } => {
            let vps = vps || is_vps();
            println!(
                "{}",
                serde_json::to_string_pretty(&netgo_service::deployment::uninstall(
                    vps, purge, plan
                )?)?
            );
        }
        Command::Service { action, vps } => {
            netgo_service::deployment::service(&action, vps || is_vps())?;
        }
        Command::Pair {
            host,
            shared443,
            output,
        } => {
            netgo_service::deployment::pair(&args.config, host, shared443, &output)?;
            println!(
                "已生成 VPS 配对包 {}。请重启站点服务，再重新导出客户端配置。",
                output.display()
            );
        }
        Command::ImportVps { input, root } => {
            netgo_service::deployment::import_vps(&input, &root)?;
            println!("VPS 配置已导入，请重启中继服务。");
        }
        Command::Bypass {
            gateway,
            dns,
            fake_ip,
            disable,
        } => {
            let mut config = operations::load(&args.config)?;
            config.bypass = netgo_domain::Bypass {
                enabled: !disable,
                gateway: gateway.to_string(),
                dns: dns.iter().map(ToString::to_string).collect(),
                fake_ip_cidr: fake_ip,
            };
            config.site.internet_dns = if disable {
                vec![]
            } else {
                config.bypass.dns.clone()
            };
            config.site.config_revision += 1;
            netgo_service::deployment::write_config(&args.config, &config)?;
            println!("旁路由配置已更新，请重启服务并重新导出站点");
        }
        Command::Candidate {
            id,
            address,
            remove,
        } => {
            let mut config = operations::load(&args.config)?;
            config
                .site
                .candidates
                .retain(|candidate| candidate.id != id);
            if !remove {
                config.site.candidates.push(netgo_domain::Candidate {
                    id,
                    address,
                    kind: "direct".into(),
                });
            }
            config.site.config_revision += 1;
            netgo_service::deployment::write_config(&args.config, &config)?;
        }
        Command::Certificate { certificate, key } => {
            let mut config = operations::load(&args.config)?;
            let pem = std::fs::read_to_string(&certificate)?;
            config.tls_certificate = certificate;
            config.tls_key = key;
            config.site.ca = pem;
            config.site.config_revision += 1;
            netgo_service::deployment::write_config(&args.config, &config)?;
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
    let vps = is_vps();
    loop {
        println!(
            "\nNetGo 管理\n1) 首次配置 / 启动服务\n2) 查看运行状态\n3) 配对 VPS / 导入节点配置\n4) 导出客户端站点\n5) 网络与证书设置\n6) 诊断\n7) 备份\n8) 重启服务\n9) 卸载（保留数据）\n10) 更新程序\n11) 从备份恢复到新目录\n0) 退出"
        );
        let choice = line("选择")?;
        let operation = (|| -> Result<(), Box<dyn std::error::Error>> {
            match choice.as_str() {
                "0" => return Ok(()),
                "1" => {
                    if !vps && !config_path.exists() {
                        let host = line("LAN 服务端 IP")?;
                        let interface = line("LAN 网卡名称")?;
                        let cidr = line("LAN 网段，例如 192.168.1.0/24")?;
                        let root = config_path.parent().ok_or("无效配置目录")?;
                        let path =
                            operations::initialize(root, &host, 10443, "NetGo", &interface, &cidr)?;
                        let service = operations::service(operations::load(&path)?)?;
                        service.initialize_admin("admin", &password()?)?;
                    }
                    netgo_service::deployment::service("start", vps)?;
                }
                "2" => netgo_service::deployment::service("status", vps)?,
                "3" => {
                    if vps {
                        netgo_service::deployment::import_vps(
                            &PathBuf::from(line("配对包路径")?),
                            &PathBuf::from("/etc/netgo-vps"),
                        )?;
                        println!("请重启中继服务以应用新配置。");
                    } else {
                        netgo_service::deployment::pair(
                            config_path,
                            line("VPS 公网 IP")?.parse()?,
                            false,
                            &PathBuf::from(line("输出配对包路径")?),
                        )?;
                        println!("请重启站点服务，再重新导出客户端配置。");
                    }
                }
                "4" => {
                    if vps {
                        println!("客户端站点由 LAN 服务端导出。");
                        return Ok(());
                    }
                    let config = operations::load(config_path)?;
                    operations::private_write(
                        &PathBuf::from(line("输出站点文件路径")?),
                        &serde_json::to_vec_pretty(&config.site)?,
                    )?;
                }
                "5" => println!(
                    "使用 ng bypass、ng candidate 或 ng certificate 设置；详细参数见 --help。"
                ),
                "6" if vps => println!("{}", vps_doctor(config_path)),
                "6" => println!(
                    "{}",
                    serde_json::to_string_pretty(&operations::doctor(&operations::load(
                        config_path
                    )?))?
                ),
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
fn is_vps() -> bool {
    std::env::args().next().is_some_and(|name| {
        std::path::Path::new(&name)
            .file_name()
            .is_some_and(|name| name == "ngv")
    })
}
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
