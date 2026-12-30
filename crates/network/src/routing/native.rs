//! Platform route and DNS changes live on the blocking pool. Retain the device
//! and owned configuration until cleanup succeeds, including partial setup.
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

    async fn configure(&self, settings: &mut TunSettings, device: &AsyncDevice) -> Result<()> {
        let mut pending = settings.clone();
        // Until setup succeeds, requested routes are not owned. Clear them
        // before querying the device so an early error cannot remove them.
        settings.routes.clear();
        settings.dns.clear();
        let name = device.name()?;
        let (result, pending) = tokio::task::spawn_blocking(move || {
            let result = setup(&name, &mut pending);
            (result, pending)
        })
        .await
        .map_err(|error| Error::Platform(error.to_string()))?;
        *settings = pending;
        result
    }

    async fn close(&self, settings: &mut TunSettings, device: &AsyncDevice) -> Result<()> {
        if settings.routes.is_empty() && settings.dns.is_empty() {
            return Ok(());
        }
        let name = device.name()?;
        let mut pending = settings.clone();
        let (result, pending) = tokio::task::spawn_blocking(move || {
            let result = cleanup(&name, &mut pending);
            (result, pending)
        })
        .await
        .map_err(|error| Error::Platform(error.to_string()))?;
        *settings = pending;
        result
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
    Ok(Arc::new(builder.build_async()?))
}

fn setup(name: &str, settings: &mut TunSettings) -> Result<()> {
    setup_with(
        settings,
        |routes| {
            #[cfg(target_os = "linux")]
            if !routes.is_empty() {
                return check_conflicts(name, routes);
            }
            #[cfg(not(target_os = "linux"))]
            let _ = routes;
            Ok(())
        },
        |route| change_route(name, route, true),
        |dns| change_dns(name, dns, true),
    )
}

fn setup_with(
    settings: &mut TunSettings,
    check: impl FnOnce(&[String]) -> Result<()>,
    mut route: impl FnMut(&str) -> Result<()>,
    mut dns: impl FnMut(&[String]) -> Result<()>,
) -> Result<()> {
    let routes = std::mem::take(&mut settings.routes);
    let servers = std::mem::take(&mut settings.dns);
    check(&routes)?;
    for entry in routes {
        route(&entry)?;
        settings.routes.push(entry);
    }
    // DNS commands can change one family/server before a later command fails.
    settings.dns = servers;
    if !settings.dns.is_empty() {
        dns(&settings.dns)?;
    }
    Ok(())
}

fn cleanup(name: &str, settings: &mut TunSettings) -> Result<()> {
    cleanup_with(
        settings,
        |dns| change_dns(name, dns, false),
        |route| change_route(name, route, false),
    )
}

fn cleanup_with(
    settings: &mut TunSettings,
    mut dns: impl FnMut(&[String]) -> Result<()>,
    mut route: impl FnMut(&str) -> Result<()>,
) -> Result<()> {
    let mut failures = Vec::new();
    if !settings.dns.is_empty() {
        match dns(&settings.dns) {
            Ok(()) => settings.dns.clear(),
            Err(error) => failures.push(format!("DNS: {error:?}")),
        }
    }
    for index in (0..settings.routes.len()).rev() {
        match route(&settings.routes[index]) {
            Ok(()) => {
                settings.routes.remove(index);
            }
            Err(error) => failures.push(format!("route {}: {error:?}", settings.routes[index])),
        }
    }
    if failures.is_empty() {
        Ok(())
    } else {
        Err(Error::Platform(format!(
            "network cleanup failed: {}",
            failures.join("; ")
        )))
    }
}

fn run(program: &str, args: &[&str]) -> Result<()> {
    let mut command = Command::new(program);
    command.args(args);
    netgo_platform::process::run(command, None, Duration::from_secs(5))?;
    Ok(())
}

#[cfg(target_os = "linux")]
fn check_conflicts(name: &str, routes: &[String]) -> Result<()> {
    // A single snapshot avoids spawning an extra process for every split prefix.
    let mut command = Command::new("ip");
    command.args(["-j", "-4", "route", "show"]);
    let output = netgo_platform::process::run(command, None, Duration::from_secs(5))?;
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
    let mut failures = Vec::new();
    for family in ["ipv4", "ipv6"] {
        let mut matching = servers
            .iter()
            .filter(|ip| ip.contains(':') == (family == "ipv6"));
        let Some(first) = matching.next() else {
            continue;
        };
        if !add {
            if let Err(error) = run(
                "netsh",
                &[
                    "interface",
                    family,
                    "set",
                    "dnsservers",
                    &interface,
                    "source=dhcp",
                ],
            ) {
                failures.push(format!("{family}: {error:?}"));
            }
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
    if failures.is_empty() {
        Ok(())
    } else {
        Err(Error::Platform(failures.join("; ")))
    }
}

#[cfg(target_os = "macos")]
fn change_route(name: &str, route: &str, add: bool) -> Result<()> {
    let action = if add { "add" } else { "delete" };
    run("route", &["-n", action, "-net", route, "-interface", name])
}

#[cfg(target_os = "macos")]
fn change_dns(name: &str, servers: &[String], add: bool) -> Result<()> {
    let key = format!("State:/Network/Service/{name}/DNS");
    let script = if !add {
        format!("remove {key}\nquit\n")
    } else {
        format!(
            "d.init\nd.add ServerAddresses * {}\nd.add SupplementalMatchDomains *\nset {key}\nquit\n",
            servers.join(" ")
        )
    };
    netgo_platform::process::run(
        Command::new("scutil"),
        Some(script.as_bytes()),
        Duration::from_secs(5),
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleanup_reports_all_failures_and_retries_only_pending_operations() {
        let mut settings = TunSettings {
            address: "100.96.0.2".into(),
            prefix: 16,
            routes: vec!["10.0.0.0/8".into(), "172.16.0.0/12".into()],
            dns: vec!["100.96.0.1".into()],
            name: "NetGo".into(),
        };
        let mut routes = Vec::new();
        let error = cleanup_with(
            &mut settings,
            |_| Err(Error::Platform("dns unavailable".into())),
            |route| {
                routes.push(route.to_owned());
                if route == "10.0.0.0/8" {
                    Err(Error::Platform("route unavailable".into()))
                } else {
                    Ok(())
                }
            },
        )
        .unwrap_err();
        let Error::Platform(error) = error else {
            panic!("cleanup must report platform failures")
        };
        assert!(error.contains("dns unavailable"));
        assert!(error.contains("route unavailable"));
        assert_eq!(routes, ["172.16.0.0/12", "10.0.0.0/8"]);
        assert_eq!(settings.routes, ["10.0.0.0/8"]);
        assert_eq!(settings.dns, ["100.96.0.1"]);
        cleanup_with(
            &mut settings,
            |dns| {
                assert_eq!(dns, ["100.96.0.1"]);
                Ok(())
            },
            |route| {
                assert_eq!(route, "10.0.0.0/8");
                Ok(())
            },
        )
        .unwrap();
        cleanup_with(
            &mut settings,
            |_| panic!("DNS was already removed"),
            |_| panic!("routes were already removed"),
        )
        .unwrap();
    }

    #[test]
    fn setup_failure_keeps_only_installed_routes_for_retry() {
        let mut settings = requested_settings();
        let error = setup_with(
            &mut settings,
            |_| Ok(()),
            |route| {
                if route == "172.16.0.0/12" {
                    Err(Error::Platform("route setup failed".into()))
                } else {
                    Ok(())
                }
            },
            |_| panic!("DNS must not be attempted after a route failure"),
        )
        .unwrap_err();
        assert!(matches!(error, Error::Platform(message) if message == "route setup failed"));
        assert_eq!(settings.routes, ["10.0.0.0/8"]);
        assert!(settings.dns.is_empty());
        cleanup_with(
            &mut settings,
            |_| panic!("DNS was not installed"),
            |route| {
                assert_eq!(route, "10.0.0.0/8");
                Err(Error::Platform("route cleanup failed".into()))
            },
        )
        .unwrap_err();
        assert_eq!(settings.routes, ["10.0.0.0/8"]);
        cleanup_with(
            &mut settings,
            |_| panic!("DNS was not installed"),
            |route| {
                assert_eq!(route, "10.0.0.0/8");
                Ok(())
            },
        )
        .unwrap();
        assert!(settings.routes.is_empty());
    }

    #[test]
    fn dns_setup_failure_retains_partially_applied_configuration() {
        let desired = requested_settings();
        let mut settings = desired.clone();
        setup_with(
            &mut settings,
            |_| Ok(()),
            |_| Ok(()),
            |dns| {
                assert_eq!(dns, desired.dns);
                Err(Error::Platform("DNS setup partially failed".into()))
            },
        )
        .unwrap_err();
        assert_eq!(settings, desired);
    }

    #[test]
    fn early_setup_failure_does_not_own_requested_configuration() {
        let mut settings = requested_settings();
        let error = setup_with(
            &mut settings,
            |_| Err(Error::Invalid("route_conflict")),
            |_| panic!("route setup must not run after a conflict"),
            |_| panic!("DNS setup must not run after a conflict"),
        )
        .unwrap_err();
        assert!(matches!(error, Error::Invalid("route_conflict")));
        cleanup_with(
            &mut settings,
            |_| panic!("DNS was not installed"),
            |_| panic!("routes were not installed"),
        )
        .unwrap();
        assert!(settings.routes.is_empty());
        assert!(settings.dns.is_empty());
    }

    fn requested_settings() -> TunSettings {
        TunSettings {
            address: "100.96.0.2".into(),
            prefix: 16,
            routes: vec![
                "10.0.0.0/8".into(),
                "172.16.0.0/12".into(),
                "192.168.0.0/16".into(),
            ],
            dns: vec!["100.96.0.1".into(), "fd00::1".into()],
            name: "NetGo".into(),
        }
    }
}
