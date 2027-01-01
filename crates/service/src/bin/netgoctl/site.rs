//! Site administration commands omitted from the standalone relay package.
use netgo_service::operations;
use std::path::{Path, PathBuf};

#[derive(clap::Subcommand)]
pub(super) enum Command {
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
    Pair {
        #[arg(long)]
        host: std::net::IpAddr,
        #[arg(long)]
        shared443: bool,
        #[arg(long)]
        output: PathBuf,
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
        #[arg(long, required_unless_present = "remove", conflicts_with = "remove")]
        address: Option<String>,
        /// UDP discovery port on this entry. Defaults to the site gateway port.
        #[arg(long, conflicts_with = "remove")]
        stun_port: Option<u16>,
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

pub(super) fn configure(path: &Path) -> Result<(), Box<dyn std::error::Error>> {
    if !path.try_exists()? {
        let root = path.parent().ok_or("无效配置目录")?;
        if path != root.join("site.json") {
            return Err("首次配置请指定名为 site.json 的文件".into());
        }
        let host = super::line("本站可绑定的 IP")?;
        let interface = super::line("LAN 网卡名称")?;
        let cidr = super::line("LAN 网段，例如 192.168.1.0/24")?;
        operations::initialize(root, &host, 10443, "NetGo", &interface, &cidr)?;
    }
    let service = operations::service(operations::load(path)?)?;
    if service.needs_initial_admin()? {
        println!("站点已配置，尚无账号。请为首位管理员 admin 设置密码，未完成可再次选择 1 继续。");
        service.initialize_admin("admin", &password()?)?;
        println!("已创建管理员 admin。");
    }
    Ok(())
}

fn password() -> Result<String, Box<dyn std::error::Error>> {
    if let Ok(password) = std::env::var("NETGO_PASSWORD") {
        return Ok(password);
    }
    Ok(rpassword::prompt_password(
        "密码（UTF-8 编码后 12 至 1024 字节）：",
    )?)
}

pub(super) fn run(command: Command, config_path: &Path) -> Result<(), Box<dyn std::error::Error>> {
    match command {
        Command::AcmeRenew => {
            netgo_platform::runtime().block_on(netgo_service::certificates::renew(config_path))?;
        }
        Command::Acme {
            domain,
            email,
            dns_hook,
            staging,
            agree_terms,
        } => {
            netgo_platform::runtime().block_on(netgo_service::certificates::provision(
                config_path,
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
            let service = operations::service(operations::load(config_path)?)?;
            service.initialize_admin(&alias, &password()?)?;
            println!("管理员已创建");
        }
        Command::Export { output } => {
            let config = operations::load(config_path)?;
            operations::private_write(&output, &serde_json::to_vec_pretty(&config.site)?)?;
            println!("{}", output.display());
        }
        Command::Password { user_id } => {
            let service = operations::service(operations::load(config_path)?)?;
            service.reset_password(&user_id, &password()?)?;
            println!("密码已更新，旧凭据已撤销");
        }
        Command::Pair {
            host,
            shared443,
            output,
        } => {
            netgo_service::deployment::pair(config_path, host, shared443, &output)?;
            println!(
                "已生成 VPS 配对包 {}。请重启站点服务，再重新导出客户端配置。",
                output.display()
            );
        }
        Command::Bypass {
            gateway,
            dns,
            fake_ip,
            disable,
        } => {
            let mut config = operations::load(config_path)?;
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
            config.site.bump_revision()?;
            netgo_service::deployment::write_config(config_path, &config)?;
            println!("旁路由配置已更新，请重启服务并重新导出站点");
        }
        Command::Candidate {
            id,
            address,
            stun_port,
            remove,
        } => {
            let mut config = operations::load(config_path)?;
            let endpoint = if remove {
                None
            } else {
                Some((
                    address.ok_or("请指定控制入口地址")?,
                    stun_port.unwrap_or_else(|| config.gateway_port()),
                ))
            };
            config.site.edit_direct(id, endpoint)?;
            netgo_service::deployment::write_config(config_path, &config)?;
            println!("已保存直连入口，请重新导出客户端站点配置。");
        }
        Command::Certificate { certificate, key } => {
            let mut config = operations::load(config_path)?;
            let pem = std::fs::read_to_string(&certificate)?;
            config.tls_certificate = certificate;
            config.tls_key = key;
            config.site.ca = pem;
            config.site.bump_revision()?;
            netgo_service::deployment::write_config(config_path, &config)?;
        }
    }
    Ok(())
}
