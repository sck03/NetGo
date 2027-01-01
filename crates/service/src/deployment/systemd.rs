//! Keep autostart independent of the running services. Only undo changes made
//! by this invocation, including when a helper was already running.
use netgo_domain::{Error, Result};

#[cfg(any(target_os = "linux", test))]
fn units(vps: bool, ddns: bool) -> &'static [&'static str] {
    if vps {
        &["netgo-relay"]
    } else if ddns {
        &["netgo-helper", "netgo-server", "netgo-ddns"]
    } else {
        &["netgo-helper", "netgo-server"]
    }
}

#[cfg(any(target_os = "linux", test))]
fn apply(
    action: &str,
    units: &[&str],
    was_set: impl Fn(&str) -> Result<bool>,
    mut execute: impl FnMut(&str, &str) -> Result<()>,
) -> Result<()> {
    if matches!(action, "stop" | "disable") {
        let mut result = Ok(());
        for unit in units.iter().rev() {
            result = result.and(execute(action, unit));
        }
        return result;
    }
    let previous = units
        .iter()
        .map(|unit| was_set(unit))
        .collect::<Result<Vec<_>>>()?;
    let mut changed = Vec::new();
    for (&unit, existing) in units.iter().zip(previous) {
        if existing && action != "restart" {
            continue;
        }
        // A failed start can leave Restart=on-failure queued. Include the
        // attempted unit, but never stop a unit already active at entry.
        if !existing {
            changed.push(unit);
        }
        if let Err(error) = execute(action, unit) {
            let undo = if action == "enable" {
                "disable"
            } else {
                "stop"
            };
            for unit in changed.into_iter().rev() {
                if let Err(rollback) = execute(undo, unit) {
                    eprintln!("回滚 {unit} 失败，{rollback}");
                }
            }
            return Err(error);
        }
    }
    Ok(())
}

pub fn service(action: &str, vps: bool) -> Result<()> {
    if !matches!(
        action,
        "start" | "stop" | "restart" | "enable" | "disable" | "status"
    ) {
        return Err(Error::Invalid("invalid_service_action"));
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = vps;
        Err(Error::Invalid("linux_installation_required"))
    }
    #[cfg(target_os = "linux")]
    {
        use super::{Command, Path, checked};
        let ddns =
            Path::new("/etc/netgo/ddns.json").is_file() || matches!(action, "stop" | "disable");
        let selected = units(vps, ddns);
        if action == "status" {
            if !vps {
                let forwarding = std::fs::read_to_string("/proc/sys/net/ipv4/ip_forward");
                println!(
                    "IPv4 转发 {}",
                    match forwarding.as_deref().map(str::trim) {
                        Ok("1") => "已开启",
                        Ok("0") => "未开启",
                        _ => "无法读取",
                    }
                );
            }
            return checked(
                "systemctl",
                &[
                    &[
                        "show",
                        "--no-pager",
                        "--property=Id,ActiveState,SubState,UnitFileState,StatusText",
                    ][..],
                    selected,
                ]
                .concat(),
            );
        }
        if matches!(action, "start" | "restart" | "enable") {
            super::prepare_service(vps)?;
        }
        apply(
            action,
            selected,
            |unit| {
                let property = if action == "enable" {
                    "UnitFileState"
                } else {
                    "ActiveState"
                };
                let response = Command::new("systemctl")
                    .args(["show", "--value", "--property", property, unit])
                    .output()?;
                let state = String::from_utf8_lossy(&response.stdout);
                match (response.status.success(), state.trim()) {
                    (true, "active" | "enabled") => Ok(true),
                    (true, "inactive" | "failed" | "disabled") => Ok(false),
                    _ => Err(Error::Platform(format!(
                        "无法安全变更 {unit}，{property}={}",
                        state.trim()
                    ))),
                }
            },
            |op, unit| checked("systemctl", &[op, unit]),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn service_actions_isolate_roles_and_rollback_only_new_units() {
        assert_eq!(units(true, true), &["netgo-relay"]);
        let site = units(false, true);
        for (op, undo) in [("start", "stop"), ("enable", "disable")] {
            let mut calls = Vec::new();
            let result = apply(
                op,
                site,
                |unit| Ok(unit == "netgo-helper"),
                |op, unit| {
                    calls.push(format!("{op} {unit}"));
                    if unit == "netgo-ddns" && op != undo {
                        Err(Error::Cancelled)
                    } else {
                        Ok(())
                    }
                },
            );
            assert!(result.is_err());
            assert_eq!(
                calls,
                [
                    format!("{op} netgo-server"),
                    format!("{op} netgo-ddns"),
                    format!("{undo} netgo-ddns"),
                    format!("{undo} netgo-server")
                ]
            );
        }
        let mut stopped = Vec::new();
        assert!(
            apply(
                "stop",
                units(false, false),
                |_| unreachable!(),
                |_, unit| {
                    stopped.push(unit.to_owned());
                    Err(Error::Cancelled)
                }
            )
            .is_err()
        );
        assert_eq!(stopped, ["netgo-server", "netgo-helper"]);
    }

    #[test]
    fn failed_restart_preserves_preexisting_units() {
        let mut calls = Vec::new();
        let result = apply(
            "restart",
            units(false, false),
            |_| Ok(true),
            |action, unit| {
                calls.push(format!("{action} {unit}"));
                if unit == "netgo-server" {
                    Err(Error::Cancelled)
                } else {
                    Ok(())
                }
            },
        );
        assert!(result.is_err());
        assert_eq!(calls, ["restart netgo-helper", "restart netgo-server"]);
    }
}
