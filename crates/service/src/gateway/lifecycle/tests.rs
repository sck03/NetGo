use super::*;
use serde_json::json;

fn config() -> ServerConfig {
    let profile: netgo_domain::Profile =
        serde_json::from_str(include_str!("../../../../../tests/contracts/profiles.json")).unwrap();
    ServerConfig {
        site: netgo_domain::Profile {
            internet_dns: vec!["1.1.1.1".into()],
            ..profile
        },
        listen: "127.0.0.1:10443".parse().unwrap(),
        database: "unused".into(),
        tls_certificate: "unused".into(),
        tls_key: "unused".into(),
        signing_key: "unused".into(),
        helper_socket: "unused".into(),
        interface: "ng0".into(),
        lan_interface: "eth0".into(),
        overlay_cidr: "100.96.0.0/16".parse().unwrap(),
        local_cidrs: vec!["192.168.1.0/24".parse().unwrap()],
        lease_seconds: 30,
        bypass: netgo_domain::Bypass {
            enabled: true,
            gateway: "192.168.1.1".into(),
            dns: vec!["1.1.1.1".into()],
            fake_ip_cidr: None,
        },
    }
}

struct Fake {
    forwarding: bool,
    owner: Option<String>,
    routes: Vec<Value>,
    rules: Vec<Value>,
    mutations: Vec<String>,
    fail_after: Option<String>,
}
impl Default for Fake {
    fn default() -> Self {
        Self {
            forwarding: true,
            owner: None,
            routes: vec![],
            rules: vec![],
            mutations: vec![],
            fail_after: None,
        }
    }
}
impl Commands for Fake {
    fn forwarding_enabled(&self) -> Result<bool> {
        Ok(self.forwarding)
    }
    fn run(&mut self, program: &str, args: &[&str], input: Option<&[u8]>) -> Result<Vec<u8>> {
        let command = format!("{program} {}", args.join(" "));
        let response = match (program, args) {
            ("nft", ["-j", "list", "tables"]) => {
                let tables = self
                    .owner
                    .as_ref()
                    .map(|_| json!({"table":{"family":"inet","name":"netgo"}}));
                json!({"nftables":tables.into_iter().collect::<Vec<_>>()})
            }
            ("nft", ["-j", "list", "chain", "inet", "netgo", "ownership"]) => {
                json!({"nftables":[{"chain":{"family":"inet","table":"netgo","name":"ownership","comment":self.owner}}]})
            }
            ("ip", ["-j", "-N", "-4", "route", "show", "table", "all"]) => json!(self.routes),
            ("ip", ["-j", "-N", "-4", "rule", "show"]) => json!(self.rules),
            ("nft", ["-f", "-"]) => {
                let batch = std::str::from_utf8(input.unwrap()).unwrap();
                let owner = batch
                    .split("comment \"")
                    .nth(1)
                    .unwrap()
                    .split('"')
                    .next()
                    .unwrap();
                assert!(batch.contains("ip saddr != @leased4 drop"));
                self.owner = Some(owner.into());
                self.mutations.push(command.clone());
                Value::Null
            }
            ("nft", ["delete", "table", "inet", "netgo"]) => {
                self.owner = None;
                self.mutations.push(command.clone());
                Value::Null
            }
            ("ip", ["-4", "route", "flush", "table", "51820", "protocol", "248"]) => {
                self.routes.retain(|r| {
                    number(&r["table"]) != Some(TABLE) || number(&r["protocol"]) != Some(PROTOCOL)
                });
                self.mutations.push(command.clone());
                Value::Null
            }
            ("ip", ["-4", "route", "add", tail @ ..]) => {
                assert!(!tail.is_empty());
                self.routes
                    .push(json!({"dst":tail[0],"table":TABLE,"protocol":PROTOCOL}));
                self.mutations.push(command.clone());
                Value::Null
            }
            ("ip", ["-4", "rule", "add", ..]) => {
                self.rules.push(json!({"priority":PRIORITY,"table":TABLE,"protocol":PROTOCOL,"fwmark":"0xca6c"}));
                self.mutations.push(command.clone());
                Value::Null
            }
            ("ip", ["-4", "rule", "del", ..]) => {
                let index = self.rules.iter().position(owned_rule).unwrap();
                self.rules.remove(index);
                self.mutations.push(command.clone());
                Value::Null
            }
            _ => panic!("unexpected command: {command}"),
        };
        if self
            .fail_after
            .as_ref()
            .is_some_and(|failure| command.contains(failure))
        {
            self.fail_after = None;
            // Model a timeout after the kernel accepted the command, so the
            // caller cannot assume an error means no side effects occurred.
            return Err(Error::Platform("injected command failure".into()));
        }
        Ok(serde_json::to_vec(&response).unwrap())
    }
}

#[test]
fn forwarding_is_an_explicit_prerequisite() {
    let mut system = Fake {
        forwarding: false,
        ..Fake::default()
    };
    let error = prepare_with(&config(), &mut system).unwrap_err();
    assert!(
        matches!(error, Error::Platform(message) if message.contains("sysctl -w net.ipv4.ip_forward=1"))
    );
    assert!(system.mutations.is_empty());
}

#[test]
fn failed_preparation_rolls_back_an_uncertain_nft_commit() {
    let mut system = Fake {
        fail_after: Some("nft -f -".into()),
        ..Fake::default()
    };
    assert!(prepare_with(&config(), &mut system).is_err());
    assert!(system.owner.is_none());
    assert!(system.routes.is_empty());
    assert!(system.rules.is_empty());
}

#[test]
fn disabled_forwarding_does_not_leave_a_crashed_helpers_state() {
    let config = config();
    let mut system = Fake::default();
    prepare_with(&config, &mut system).unwrap();
    setup_routes_with(&config, &mut system).unwrap();
    system.forwarding = false;
    assert!(prepare_with(&config, &mut system).is_err());
    assert!(system.owner.is_none());
    assert!(system.routes.is_empty());
    assert!(system.rules.is_empty());
}

#[test]
fn refuses_unmarked_foreign_or_occupied_objects_without_mutating_them() {
    let config = config();
    let cases = [
        Fake {
            owner: Some(String::new()),
            ..Fake::default()
        },
        Fake {
            owner: Some("netgo:other-site".into()),
            ..Fake::default()
        },
        Fake {
            routes: vec![json!({"table":TABLE,"protocol":4})],
            ..Fake::default()
        },
        Fake {
            rules: vec![json!({"priority":PRIORITY,"table":123})],
            ..Fake::default()
        },
        Fake {
            rules: vec![json!({"priority":999,"table":TABLE})],
            ..Fake::default()
        },
    ];
    for mut system in cases {
        assert!(
            matches!(prepare_with(&config, &mut system), Err(Error::Platform(message)) if message.contains("ownership conflict"))
        );
        assert!(system.mutations.is_empty());
    }
}

#[test]
fn policy_updates_cannot_reclaim_a_replaced_or_missing_table() {
    let config = config();
    for owner in [None, Some(""), Some("netgo:other-site")] {
        let mut system = Fake::default();
        prepare_with(&config, &mut system).unwrap();
        system.owner = owner.map(Into::into);
        let mutations = system.mutations.len();
        // Both Clear and a full Apply pass through this same guarded boundary.
        assert!(apply_with(&config, &NetworkPolicy::default(), None, &mut system).is_err());
        assert!(teardown_with(&config, &mut system).is_err() || owner.is_none());
        assert_eq!(system.mutations.len(), mutations);
        assert_eq!(system.owner.as_deref(), owner);
    }
}

#[test]
fn teardown_is_idempotent_and_preserves_unrelated_routes_and_rules() {
    let config = config();
    let mut system = Fake::default();
    prepare_with(&config, &mut system).unwrap();
    setup_routes_with(&config, &mut system).unwrap();
    assert_eq!(system.routes.len(), 3);
    assert_eq!(system.rules.len(), 1);
    let foreign_route = json!({"table":TABLE,"protocol":4,"dst":"10.0.0.0/8"});
    let main_route = json!({"table":254,"protocol":PROTOCOL,"dst":"default"});
    let foreign_rule = json!({"priority":100,"table":TABLE,"protocol":4});
    system
        .routes
        .extend([foreign_route.clone(), main_route.clone()]);
    system.rules.push(foreign_rule.clone());
    teardown_with(&config, &mut system).unwrap();
    assert_eq!(system.routes, vec![foreign_route, main_route]);
    assert_eq!(system.rules, vec![foreign_rule]);
    assert!(system.owner.is_none());
    let mutations = system.mutations.len();
    teardown_with(&config, &mut system).unwrap();
    assert_eq!(system.mutations.len(), mutations);
}

#[test]
fn partial_route_setup_rolls_back_even_if_a_failed_command_took_effect() {
    let config = config();
    for point in [
        "add default",
        "add 192.168.1.0/24",
        "add 100.96.0.0/16",
        "rule add",
    ] {
        let mut system = Fake::default();
        prepare_with(&config, &mut system).unwrap();
        system.fail_after = Some(point.into());
        assert!(setup_routes_with(&config, &mut system).is_err());
        assert!(system.routes.is_empty());
        assert!(system.rules.is_empty());
        // Keep the empty drop policy until TUN shutdown/final teardown.
        assert_eq!(system.owner, Some(format!("netgo:{}", config.site.id)));
        teardown_with(&config, &mut system).unwrap();
        assert!(system.owner.is_none());
    }
}

#[test]
fn restart_reclaims_a_crashed_helpers_owned_state() {
    let config = config();
    let mut system = Fake::default();
    prepare_with(&config, &mut system).unwrap();
    setup_routes_with(&config, &mut system).unwrap();
    prepare_with(&config, &mut system).unwrap();
    assert!(system.routes.is_empty());
    assert!(system.rules.is_empty());
    assert_eq!(system.owner, Some(format!("netgo:{}", config.site.id)));
}

#[test]
fn failed_cleanup_retains_the_marker_for_a_safe_retry() {
    let config = config();
    for point in ["rule del", "route flush"] {
        let mut system = Fake::default();
        prepare_with(&config, &mut system).unwrap();
        setup_routes_with(&config, &mut system).unwrap();
        system.fail_after = Some(point.into());
        assert!(teardown_with(&config, &mut system).is_err());
        // Continue cleanup after one command fails, but keep the proof of
        // ownership until all command results are known to be successful.
        assert!(system.routes.is_empty() && system.rules.is_empty());
        assert!(system.owner.is_some());
        teardown_with(&config, &mut system).unwrap();
        assert!(system.owner.is_none());
    }
}
