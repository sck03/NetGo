//! Platform route and DNS changes live on the blocking pool. Only remove
//! routes installed by this invocation when setup fails part-way through.
use super::*;
use std::process::Command;

#[async_trait]
impl TunFactory for NativeTun {
    async fn open(&self, settings: &TunSettings) -> Result<Arc<AsyncDevice>> {
        let settings = settings.clone();
        tokio::task::spawn_blocking(move || open(&settings))
            .await
            .map_err(|error| Error::Platform(error.to_string()))?
    }

    async fn close(&self, settings: &TunSettings, device: &AsyncDevice) -> Result<()> {
        let name = device.name()?;
        let settings = settings.clone();
        tokio::task::spawn_blocking(move || {
            cleanup(&name, &settings.routes, &settings.dns);
        })
        .await
        .map_err(|error| Error::Platform(error.to_string()))
    }
}

fn open(settings: &TunSettings) -> Result<Arc<AsyncDevice>> {
    for route in &settings.routes {
        route
            .parse::<ipnet::Ipv4Net>()
            .map_err(|_| Error::Invalid("invalid_route"))?;
    }
    for server in &settings.dns {
        server
            .parse::<IpAddr>()
            .map_err(|_| Error::Invalid("invalid_dns"))?;
    }
    let builder = tun_rs::DeviceBuilder::new()
        .ipv4(settings.address.as_str(), settings.prefix, None)
        .mtu(1280);
    #[cfg(any(windows, target_os = "linux"))]
    let builder = builder.name(&settings.name);
    let device = Arc::new(builder.build_async()?);
    let name = device.name()?;

    #[cfg(target_os = "linux")]
    if !settings.routes.is_empty() {
        check_conflicts(&name, &settings.routes)?;
    }
    for (index, route) in settings.routes.iter().enumerate() {
        if let Err(error) = change_route(&name, route, true) {
            cleanup(&name, &settings.routes[..index], &[]);
            return Err(error);
        }
    }
    if !settings.dns.is_empty()
        && let Err(error) = change_dns(&name, &settings.dns, true)
    {
        cleanup(&name, &settings.routes, &settings.dns);
        return Err(error);
    }
    Ok(device)
}

fn cleanup(name: &str, routes: &[String], dns: &[String]) {
    if !dns.is_empty() {
        let _ = change_dns(name, dns, false);
    }
    for route in routes.iter().rev() {
        let _ = change_route(name, route, false);
    }
}

fn run(program: &str, args: &[&str]) -> Result<()> {
    let mut command = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let output = command.args(args).output()?;
    if !output.status.success() {
        let detail = if output.stderr.is_empty() {
            output.stdout
        } else {
            output.stderr
        };
        return Err(Error::Platform(
            String::from_utf8_lossy(&detail).into_owned(),
        ));
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn check_conflicts(name: &str, routes: &[String]) -> Result<()> {
    // A single snapshot avoids spawning an extra process for every split prefix.
    let output = Command::new("ip")
        .args(["-j", "-4", "route", "show"])
        .output()?;
    if !output.status.success() {
        return Err(Error::Platform(
            String::from_utf8_lossy(&output.stderr).into_owned(),
        ));
    }
    let rows: Vec<serde_json::Value> = serde_json::from_slice(&output.stdout)?;
    let requested: std::collections::HashSet<_> = routes.iter().map(String::as_str).collect();
    for row in rows {
        if row["dev"].as_str() == Some(name) {
            continue;
        }
        let Some(destination) = row["dst"].as_str() else {
            continue;
        };
        let conflict = match destination {
            "default" => requested.contains("0.0.0.0/0"),
            ip if !ip.contains('/') => requested.contains(format!("{ip}/32").as_str()),
            network => requested.contains(network),
        };
        if conflict {
            return Err(Error::Invalid("route_conflict"));
        }
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn change_route(name: &str, route: &str, add: bool) -> Result<()> {
    let action = if add { "add" } else { "del" };
    run(
        "ip",
        &["route", action, route, "dev", name, "metric", "51820"],
    )
}

#[cfg(target_os = "linux")]
fn change_dns(name: &str, servers: &[String], add: bool) -> Result<()> {
    if !add {
        return run("resolvectl", &["revert", name]);
    }
    let mut args = vec!["dns", name];
    args.extend(servers.iter().map(String::as_str));
    run("resolvectl", &args)?;
    run("resolvectl", &["domain", name, "~."])
}

#[cfg(windows)]
fn change_route(name: &str, route: &str, add: bool) -> Result<()> {
    let action = if add { "add" } else { "delete" };
    let prefix = format!("prefix={route}");
    let interface = format!("interface={name}");
    let mut args = vec![
        "interface",
        "ipv4",
        action,
        "route",
        &prefix,
        &interface,
        "store=active",
    ];
    if add {
        args.push("metric=51820");
    }
    run("netsh", &args)
}

#[cfg(windows)]
fn change_dns(name: &str, servers: &[String], add: bool) -> Result<()> {
    let interface = format!("name={name}");
    for family in ["ipv4", "ipv6"] {
        let mut matching = servers
            .iter()
            .filter(|ip| ip.contains(':') == (family == "ipv6"));
        let Some(first) = matching.next() else {
            continue;
        };
        if !add {
            let _ = run(
                "netsh",
                &[
                    "interface",
                    family,
                    "set",
                    "dnsservers",
                    &interface,
                    "source=dhcp",
                ],
            );
            continue;
        }
        run(
            "netsh",
            &[
                "interface",
                family,
                "set",
                "dnsservers",
                &interface,
                "source=static",
                &format!("address={first}"),
                "validate=no",
            ],
        )?;
        for server in matching {
            run(
                "netsh",
                &[
                    "interface",
                    family,
                    "add",
                    "dnsservers",
                    &interface,
                    &format!("address={server}"),
                    "validate=no",
                ],
            )?;
        }
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn change_route(name: &str, route: &str, add: bool) -> Result<()> {
    let action = if add { "add" } else { "delete" };
    run("route", &["-n", action, "-net", route, "-interface", name])
}

#[cfg(target_os = "macos")]
fn change_dns(name: &str, servers: &[String], add: bool) -> Result<()> {
    use std::{io::Write, process::Stdio};
    let key = format!("State:/Network/Service/{name}/DNS");
    let script = if !add {
        format!("remove {key}\nquit\n")
    } else {
        format!(
            "d.init\nd.add ServerAddresses * {}\nd.add SupplementalMatchDomains *\nset {key}\nquit\n",
            servers.join(" ")
        )
    };
    let mut command = Command::new("scutil").stdin(Stdio::piped()).spawn()?;
    let write = command
        .stdin
        .take()
        .ok_or(Error::Platform("dns input unavailable".into()))?
        .write_all(script.as_bytes());
    let status = command.wait()?;
    write?;
    if !status.success() {
        return Err(Error::Platform("dns configuration failed".into()));
    }
    Ok(())
}
