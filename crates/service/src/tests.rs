use crate::{
    Principal, Service,
    auth::{Begin, Complete, Exchange},
};
use ed25519_dalek::SigningKey;
use netgo_domain::{crypto, *};
use netgo_store::{Kind, Sqlite, list, transaction};
use serde_json::{Value, json};
use std::{path::PathBuf, sync::Arc};
struct Gate;
impl crate::gateway::Gateway for Gate {
    fn apply(&self, _: &crate::gateway::Delivery) -> Result<()> {
        Ok(())
    }
    fn fail_closed(&self) -> Result<()> {
        Ok(())
    }
}
fn empty_site() -> Service {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../.cache/tests/rust-rewrite/service")
        .join(crypto::id());
    std::fs::create_dir_all(&root).unwrap();
    let config = ServerConfig {
        site: Profile {
            protocol: PROTOCOL,
            config_revision: 1,
            id: "test".into(),
            name: "test".into(),
            origin: "https://localhost:10443".into(),
            candidates: vec![Candidate {
                id: "lan".into(),
                address: "127.0.0.1:10443".into(),
                kind: "direct".into(),
                stun_port: GATEWAY_PORT,
            }],
            ca: String::new(),
            gateway_ip: "100.96.0.1".into(),
            gateway_peer_id: "gateway".into(),
            gateway_key: netgo_network::public_key([3; 32]),
            gateway_candidates: vec!["127.0.0.1:18500".into()],
            relays: vec![],
            internet_dns: vec![],
        },
        listen: "127.0.0.1:10443".parse().unwrap(),
        database: root.join("database.sqlite"),
        tls_certificate: root.join("tls.crt"),
        tls_key: root.join("tls.key"),
        signing_key: root.join("remote.seed"),
        helper_socket: root.join("helper.sock"),
        interface: "ng0".into(),
        lan_interface: "eth0".into(),
        overlay_cidr: "100.96.0.0/16".parse().unwrap(),
        local_cidrs: vec!["192.168.1.0/24".parse().unwrap()],
        lease_seconds: 30,
        bypass: Bypass::default(),
    };
    Service {
        repository: Arc::new(Sqlite::open(&config.database).unwrap()),
        config: Arc::new(config),
        signing_key: Arc::new(SigningKey::from_bytes(&[4; 32])),
        gate: Arc::new(Gate),
        started: std::time::Instant::now(),
        metrics: Arc::new(crate::metrics::Metrics::default()),
    }
}
pub(crate) fn setup() -> Service {
    let service = empty_site();
    service
        .initialize_admin("admin", "test-password-strong")
        .unwrap();
    service
}
#[test]
fn interrupted_admin_setup_can_resume_without_resetting_an_account() {
    let service = empty_site();
    assert!(service.initialize_admin("admin", "short").is_err());
    assert!(service.needs_initial_admin().unwrap());
    let reopened = crate::operations::service((*service.config).clone()).unwrap();
    reopened
        .initialize_admin("admin", "test-password-strong")
        .unwrap();
    assert!(!service.needs_initial_admin().unwrap());
    assert!(matches!(
        service.initialize_admin("admin", "replacement-password"),
        Err(Error::Invalid("administrator_already_initialized"))
    ));
    login(&service, &SigningKey::from_bytes(&[7; 32]));
}
fn login(service: &Service, key: &SigningKey) -> Value {
    login_type(service, key, "admin")
}
pub(crate) fn login_type(service: &Service, key: &SigningKey, client_type: &str) -> Value {
    let verifier = crypto::id();
    let auth = service
        .begin(Begin {
            client_type: client_type.into(),
            site_id: "test".into(),
            public_key: crypto::encode(key.verifying_key().as_bytes()),
            wireguard_key: netgo_network::public_key(crypto::random_bytes()),
            challenge: crypto::challenge(&verifier),
        })
        .unwrap();
    let id = auth["id"].as_str().unwrap();
    let proof = format!(
        "netgo-native-v1\ntest\n{id}\n{}",
        auth["nonce"].as_str().unwrap()
    );
    service
        .complete(
            id,
            Complete {
                alias: "admin".into(),
                password: "test-password-strong".into(),
                signature: crypto::sign(key, proof.as_bytes()),
            },
        )
        .unwrap();
    service
        .exchange(
            id,
            Exchange {
                verifier: verifier.clone(),
                signature: crypto::sign(key, format!("{proof}\nexchange\n{verifier}").as_bytes()),
            },
        )
        .unwrap()
}
pub(crate) fn principal(service: &Service, auth: &Value) -> Principal {
    transaction(service.repository.as_ref(), false, |unit| {
        Service::principal(unit, &crypto::hash(auth["token"].as_str().unwrap()), true)
    })
    .unwrap()
}
#[test]
fn gateway_groups_rules_and_renews_only_the_timeout_set() {
    let service = setup();
    let make = |ip: &str| Lease {
        id: ip.to_owned(),
        user_id: "owner".into(),
        device_id: ip.to_owned(),
        peer_id: ip.to_owned(),
        ip: ip.into(),
        generation: 1,
        expires_at: now() + chrono::Duration::seconds(30),
        resources: vec![Resource {
            id: "intranet".into(),
            name: "LAN".into(),
            enabled: true,
            cidr: "192.168.1.0/24".into(),
            protocol: "tcp".into(),
            ports: vec![443],
            ..Default::default()
        }],
    };
    let leases = || vec![make("100.96.0.2"), make("100.96.0.3")];
    let installed = NetworkPolicy::build(1, leases(), vec![], vec![]);
    assert_eq!(installed.rules.len(), 1);
    let update =
        |p: &NetworkPolicy| crate::gateway::nft::update(&service.config, p, Some(&installed));
    let full = crate::gateway::nft::update(&service.config, &installed, None)
        .unwrap()
        .unwrap();
    assert!(full.contains("ip saddr { 100.96.0.2, 100.96.0.3 } ip daddr 192.168.1.0/24"));
    assert!(update(&installed).unwrap().is_none());
    let mut next = NetworkPolicy::build(2, leases(), vec![], vec![]);
    next.leases[0].expires_at += chrono::Duration::seconds(5);
    let delta = update(&next).unwrap().unwrap();
    assert!(delta.starts_with("flush set inet netgo leased4\nadd element"));
    assert!(!delta.contains("delete table"));
    next.leases[0].rules.clear();
    assert!(update(&next).unwrap().unwrap().contains("delete table"));
    next.leases[0].rules.push(999);
    assert!(update(&next).is_err());
}

#[test]
fn delivery_failure_releases_only_the_new_lease() {
    struct Offline;
    impl crate::gateway::Gateway for Offline {
        fn apply(&self, _: &crate::gateway::Delivery) -> Result<()> {
            Err(Error::Unavailable("test_offline"))
        }
        fn fail_closed(&self) -> Result<()> {
            Ok(())
        }
    }
    let mut service = setup();
    let auth = login_type(&service, &SigningKey::from_bytes(&[7; 32]), "");
    let client = principal(&service, &auth);
    let peer = service.register_peer(&client, vec![]).unwrap();
    service.gate = Arc::new(Offline);
    assert!(matches!(
        service.acquire_lease(&client, &peer.id, 1, false, &crypto::id()),
        Err(Error::Unavailable("gateway_apply_failed"))
    ));
    assert!(matches!(
        service.network_peers(&client),
        Err(Error::Forbidden)
    ));
    service.gate = Arc::new(Gate);
    let lease = service
        .acquire_lease(&client, &peer.id, 2, false, &crypto::id())
        .unwrap();
    service.gate = Arc::new(Offline);
    let receipt = service.revoke_lease(&client, &lease.id, true).unwrap();
    assert_eq!(receipt["result"]["revoked"], true);
    let committed = transaction(service.repository.as_ref(), false, |unit| {
        unit.revision(false)
    })
    .unwrap();
    assert_eq!(receipt["pending_revision"], committed);
    assert!(matches!(
        service.network_peers(&client),
        Err(Error::Forbidden)
    ));
    assert!(matches!(
        service.policy_change(|_| Err(Error::EditConflict)),
        Err(Error::EditConflict)
    ));
}
#[test]
fn lease_renewals_coalesce_and_revocation_is_terminal() {
    let service = setup();
    let auth = login_type(&service, &SigningKey::from_bytes(&[7; 32]), "");
    let client = principal(&service, &auth);
    let peer = service
        .register_peer(&client, vec!["127.0.0.1:1234".into()])
        .unwrap();
    let lease = service
        .acquire_lease(&client, &peer.id, 1, false, &crypto::id())
        .unwrap();
    assert_eq!(service.network_peers(&client).unwrap().lease.id, lease.id);
    let revision = || {
        transaction(service.repository.as_ref(), false, |unit| {
            unit.revision(false)
        })
        .unwrap()
    };
    let first = revision();
    let initial = service.network_peers(&client).unwrap();
    assert!(initial.topology.is_some());
    let renewal = || LeaseRenewal {
        generation: 1,
        endpoints: None,
        topology_id: initial.topology_id.clone(),
        renew_relay: false,
    };
    for _ in 0..2 {
        let next = service.renew_lease(&client, &lease.id, renewal()).unwrap();
        assert!(next.topology.is_none());
        assert_eq!(next.lease.id, lease.id);
    }
    assert_eq!(revision(), first);
    service.sweep().unwrap();
    assert_eq!(revision(), first + 1);
    service.revoke_lease(&client, &lease.id, true).unwrap();
    assert!(matches!(
        service.renew_lease(&client, &lease.id, renewal()),
        Err(Error::NotFound)
    ));
    assert!(matches!(
        service.network_peers(&client),
        Err(Error::Forbidden)
    ));
}

#[test]
fn stop_sharing_releases_reservations_and_preserves_the_next_boot() {
    use crate::remote::{GrantInput, RemoteRequest};
    let service = setup();
    let connect = |seed| {
        let auth = login_type(&service, &SigningKey::from_bytes(&[seed; 32]), "");
        let client = principal(&service, &auth);
        let peer = service.register_peer(&client, vec![]).unwrap();
        service
            .acquire_lease(&client, &peer.id, 1, false, &crypto::id())
            .unwrap();
        principal(&service, &auth)
    };
    let host = connect(7);
    let viewer = connect(8);
    let id = &host.device.id;
    let register = |boot: &str| {
        service
            .register_host(
                &host,
                Host {
                    id: id.clone(),
                    name: "Studio".into(),
                    platform: "linux".into(),
                    boot: boot.into(),
                    transport_key: crypto::encode(&[3; 32]),
                    enabled: true,
                    capabilities: CAP_VIEW,
                    require_consent: true,
                    port: 29990,
                    revision: 0,
                    last_seen: zero_time(),
                },
            )
            .unwrap()
    };
    let old = crypto::encode(&[1; 16]);
    let new = crypto::encode(&[2; 16]);
    assert_eq!(register(&old)["revision"], 1);
    service
        .save_grant(
            &host,
            GrantInput {
                user_id: viewer.user.id.clone(),
                host_id: id.clone(),
                capabilities: CAP_VIEW,
                edit_token: String::new(),
                expires_at: zero_time(),
            },
        )
        .unwrap();
    let inventory = || {
        service
            .inventory_search(&viewer, "", None, false, "STUDIO")
            .unwrap()
    };
    assert_eq!(
        service
            .inventory_search(&viewer, "", None, false, "other")
            .unwrap()["hosts"],
        json!([])
    );
    let reserve = |key: &str| {
        service.acquire_remote(
            &viewer,
            RemoteRequest {
                host_id: id.clone(),
                capabilities: CAP_VIEW,
            },
            key,
        )
    };
    let key = crypto::id();
    let pending = reserve(&key).unwrap();
    assert_eq!(pending.session.generation, 1);
    let mut verifying = pending.session.clone();
    verifying.state = RemotePhase::Confirming;
    let activation = |approval| RemoteActivation {
        approval,
        sequence: pending.session.sequence,
        boot: pending.session.host_boot.clone(),
        capabilities: CAP_VIEW,
    };
    verifying.require_consent = true;
    assert!(
        verifying
            .activate(activation(RemoteApproval::Automatic), now())
            .is_err()
    );
    assert_eq!(verifying.approval, None);
    verifying
        .activate(activation(RemoteApproval::Manual), now())
        .unwrap();
    verifying.close(now(), "controller_closed");
    assert_eq!(verifying.approval, Some(RemoteApproval::Manual));
    let mut unattended = pending.session.clone();
    unattended.state = RemotePhase::Confirming;
    unattended.require_consent = false;
    unattended
        .activate(activation(RemoteApproval::Automatic), now())
        .unwrap();
    assert_eq!(unattended.approval, Some(RemoteApproval::Automatic));
    assert_eq!(reserve(&key).unwrap().session.id, pending.session.id);
    assert!(matches!(
        reserve(&crypto::id()),
        Err(Error::Unavailable("remote_host_busy"))
    ));
    assert_eq!(inventory()["hosts"][0]["status"], "busy");
    assert!(service.disable_host(&viewer, id, &old).is_err());
    for _ in 0..2 {
        service.disable_host(&host, id, &old).unwrap();
        let page = inventory();
        assert_eq!(page["hosts"][0]["status"], "disabled");
        assert_eq!(page["hosts"][0]["revision"], 2);
        assert_eq!(page.as_object().unwrap().len(), 2);
    }
    assert!(service.heartbeat_host(&host, id, &old).is_err());
    assert!(matches!(reserve(&crypto::id()), Err(Error::Forbidden)));
    let closed: RemoteSession = transaction(service.repository.as_ref(), false, |unit| {
        netgo_store::get(unit, Kind::Remote, &pending.session.id)
    })
    .unwrap();
    assert_eq!(closed.state, RemotePhase::Closed);
    assert_eq!(closed.close_reason, "host_changed");
    assert_eq!(register(&new)["revision"], 3);
    assert!(service.disable_host(&host, id, &old).is_err());
    assert!(service.heartbeat_host(&host, id, &old).is_err());
    service.heartbeat_host(&host, id, &new).unwrap();
    assert_eq!(inventory()["hosts"][0]["status"], "ready");
    let next = reserve(&crypto::id()).unwrap().session;
    assert_eq!(next.generation, 2);
    assert_eq!(next.host_boot, new);
}

#[test]
fn live_sessions_filter_before_paging_and_match_the_overview() {
    let service = setup();
    let auth = login(&service, &SigningKey::from_bytes(&[9; 32]));
    let admin = principal(&service, &auth);
    let at = now();
    transaction(service.repository.as_ref(), true, |unit| {
        for index in 0..53 {
            let host = format!("host-{index:02}");
            let id = format!("session-{index:02}");
            let (state, activated_at) = match index {
                0 => (RemotePhase::Issued, zero_time()),
                1 => (RemotePhase::Confirming, zero_time()),
                _ => (RemotePhase::Active, at),
            };
            unit.put(Kind::Device, &host, &json!({"user_id":admin.user.id}))?;
            unit.put(Kind::Host, &host, &json!({"name":format!("PC {index}")}))?;
            unit.put(Kind::Remote, &id, &json!({
                "id":id, "host_id":host, "user_id":admin.user.id, "controller_id":admin.device.id,
                "state":state, "generation":1, "policy_revision":1, "sequence":1,
                "host_boot":"boot", "grant_id":"grant", "binding":"binding",
                "requested_capabilities":3, "policy_capabilities":3, "capabilities":1,
                "require_consent":true, "created_at":at, "activated_at":activated_at, "issued_at":at,
                "approval":(state == RemotePhase::Active).then_some(RemoteApproval::Manual),
                "expires_at":at + chrono::Duration::minutes(5), "closed_at":zero_time(),
                "close_reason":"", "controller_lease":"c", "host_lease":"h"
            }))?;
        }
        assert_eq!(unit.counts()?["remote_sessions"], 51);
        Ok(())
    })
    .unwrap();

    let first = service.live_sessions(&admin, "", "active").unwrap();
    assert_eq!(first["sessions"].as_array().unwrap().len(), 50);
    assert_eq!(first["next_after"], "host-51");
    assert!(first["hosts"].get("host-52").is_none());
    let last = service
        .live_sessions(&admin, first["next_after"].as_str().unwrap(), "active")
        .unwrap();
    assert_eq!(last["sessions"].as_array().unwrap().len(), 1);
    assert_eq!(last["sessions"][0]["id"], "session-52");
    assert_eq!(last["sessions"][0]["capabilities"], CAP_VIEW);
    assert_eq!(last["sessions"][0]["approval"], "manual");
    assert_eq!(last["hosts"]["host-52"], "PC 52");
    assert_eq!(last["users"][&admin.user.id], "admin");
    assert_eq!(last["next_after"], "");

    let pending = service.live_sessions(&admin, "", "pending").unwrap();
    assert_eq!(pending["sessions"].as_array().unwrap().len(), 2);
    assert_eq!(pending["sessions"][0]["capabilities"], 0);
    assert!(pending["sessions"][1]["activated_at"].is_null());
    assert!(pending["sessions"][1]["approval"].is_null());
    assert!(service.live_sessions(&admin, "", "unknown").is_err());
}

#[test]
fn browser_logins_do_not_count_as_devices_and_are_collected() {
    use netgo_store::Selection;
    let service = setup();
    let auth = login(&service, &SigningKey::from_bytes(&[8; 32]));
    let admin = principal(&service, &auth);
    transaction(service.repository.as_ref(), true, |unit| {
        assert_eq!(unit.counts()?["devices"], 0);
        assert!(
            unit.select(Selection::AdminDevices { after: "" })?
                .is_empty()
        );
        assert_eq!(
            unit.select(Selection::DeviceCount {
                owner: &admin.user.id
            })?[0],
            0
        );
        let mut expired = admin.credential.clone();
        expired.expires_at = now() - chrono::Duration::seconds(1);
        netgo_store::put(unit, Kind::Credential, &admin.token_hash, &expired)
    })
    .unwrap();
    service.sweep().unwrap();
    transaction(service.repository.as_ref(), false, |unit| {
        assert!(unit.get(Kind::Device, &admin.device.id)?.is_none());
        assert!(
            unit.secret(&format!("refresh:{}", admin.device.id))?
                .is_none()
        );
        Ok(())
    })
    .unwrap();
}

#[test]
fn signed_authentication_replay_and_refresh_response_recovery() {
    let service = setup();
    let key = SigningKey::from_bytes(&[6; 32]);
    let auth = login(&service, &key);
    let token = auth["token"].as_str().unwrap();
    let stamp = now().timestamp().to_string();
    let nonce = crypto::id();
    let message =
        crypto::request_message("GET", "/netgo/v5/admin/summary", &stamp, &nonce, &[], token);
    let signature = crypto::sign(&key, message.as_bytes());
    let request = crate::auth::SignedRequest {
        method: "GET",
        uri: "/netgo/v5/admin/summary",
        token,
        stamp: &stamp,
        nonce: &nonce,
        signature: &signature,
        bytes: &[],
    };
    let first = service.authenticate(request, true).unwrap();
    assert!(service.authenticate(request, true).is_err());
    let refresh = auth["refresh_token"].as_str().unwrap();
    let fresh = service.refresh(&first, refresh).unwrap();
    let nonce = crypto::id();
    let body = serde_json::to_vec(&json!({"refresh_token":refresh})).unwrap();
    let message = crypto::request_message(
        "POST",
        "/netgo/v5/auth/refresh",
        &stamp,
        &nonce,
        &body,
        token,
    );
    let request = crate::auth::SignedRequest {
        method: "POST",
        uri: "/netgo/v5/auth/refresh",
        token,
        stamp: &stamp,
        nonce: &nonce,
        signature: &crypto::sign(&key, message.as_bytes()),
        bytes: &body,
    };
    let recovered = service.authenticate(request, false).unwrap();
    assert_eq!(service.refresh(&recovered, refresh).unwrap(), fresh);
}

#[test]
fn concurrent_signed_requests_consume_a_nonce_only_once() {
    let service = setup();
    let key = SigningKey::from_bytes(&[31; 32]);
    let auth = login(&service, &key);
    let token = auth["token"].as_str().unwrap();
    let stamp = now().timestamp().to_string();
    let nonce = crypto::id();
    let message =
        crypto::request_message("GET", "/netgo/v5/admin/summary", &stamp, &nonce, &[], token);
    let signature = crypto::sign(&key, message.as_bytes());
    let request = crate::auth::SignedRequest {
        method: "GET",
        uri: "/netgo/v5/admin/summary",
        token,
        stamp: &stamp,
        nonce: &nonce,
        signature: &signature,
        bytes: &[],
    };
    // An invalid signature must not consume the legitimate request's nonce.
    let invalid = crypto::sign(&SigningKey::from_bytes(&[32; 32]), message.as_bytes());
    assert!(matches!(
        service.authenticate(
            crate::auth::SignedRequest {
                signature: &invalid,
                ..request
            },
            true
        ),
        Err(Error::Unauthorized)
    ));
    let successes = std::thread::scope(|scope| {
        let workers: Vec<_> = (0..8)
            .map(|_| scope.spawn(|| service.authenticate(request, true)))
            .collect();
        workers
            .into_iter()
            .map(|worker| worker.join().unwrap().is_ok())
            .filter(|ok| *ok)
            .count()
    });
    assert_eq!(successes, 1);
}

#[test]
fn signed_authentication_revalidates_revoked_credentials_before_writing() {
    struct RevokeBeforeWrite {
        inner: Arc<dyn netgo_store::Repository>,
        hash: String,
        pending: std::sync::atomic::AtomicBool,
    }
    impl netgo_store::Repository for RevokeBeforeWrite {
        fn run(
            &self,
            write: bool,
            action: &mut dyn FnMut(&mut dyn netgo_store::UnitOfWork) -> Result<()>,
        ) -> Result<()> {
            if write
                && self
                    .pending
                    .swap(false, std::sync::atomic::Ordering::SeqCst)
            {
                transaction(self.inner.as_ref(), true, |unit| {
                    unit.delete(Kind::Credential, &self.hash)
                })?;
            }
            self.inner.run(write, action)
        }
    }
    let mut service = setup();
    let key = SigningKey::from_bytes(&[33; 32]);
    let auth = login(&service, &key);
    let token = auth["token"].as_str().unwrap();
    let stamp = now().timestamp().to_string();
    let nonce = crypto::id();
    let message =
        crypto::request_message("GET", "/netgo/v5/admin/summary", &stamp, &nonce, &[], token);
    service.repository = Arc::new(RevokeBeforeWrite {
        inner: service.repository.clone(),
        hash: crypto::hash(token),
        pending: std::sync::atomic::AtomicBool::new(true),
    });
    assert!(matches!(
        service.authenticate(
            crate::auth::SignedRequest {
                method: "GET",
                uri: "/netgo/v5/admin/summary",
                token,
                stamp: &stamp,
                nonce: &nonce,
                signature: &crypto::sign(&key, message.as_bytes()),
                bytes: &[],
            },
            true
        ),
        Err(Error::Unauthorized)
    ));
}
#[test]
fn local_account_creation_is_atomic_and_retry_recovers_initial_password() {
    let service = setup();
    let key = SigningKey::from_bytes(&[7; 32]);
    let auth = login(&service, &key);
    let actor = principal(&service, &auth);
    let operation = crypto::id();
    let request = || {
        serde_json::from_value::<crate::accounts::NewUser>(json!({"Alias":"reader","Name":"Reader","Email":"reader@example.test","operation_key":operation})).unwrap()
    };
    let first = service.create_user(&actor, request()).unwrap();
    let retry = service.create_user(&actor, request()).unwrap();
    assert_eq!(first, retry);
    let users: Vec<User> = transaction(service.repository.as_ref(), false, |unit| {
        list(unit, Kind::User, None, "", 100)
    })
    .unwrap();
    assert_eq!(users.len(), 2);
    assert!(!first["initial_password"].as_str().unwrap().is_empty());
}

#[test]
fn failed_login_commits_its_budget_and_success_removes_the_bucket() {
    let service = setup();
    let key = SigningKey::from_bytes(&[23; 32]);
    let auth = service
        .begin(Begin {
            client_type: "admin".into(),
            site_id: "test".into(),
            public_key: crypto::encode(key.verifying_key().as_bytes()),
            wireguard_key: netgo_network::public_key(crypto::random_bytes()),
            challenge: crypto::challenge(&crypto::id()),
        })
        .unwrap();
    let id = auth["id"].as_str().unwrap();
    let proof = format!(
        "netgo-native-v1\ntest\n{id}\n{}",
        auth["nonce"].as_str().unwrap()
    );
    for _ in 0..2 {
        assert!(matches!(
            service.complete(
                id,
                Complete {
                    alias: " ADMIN ".into(),
                    password: "wrong-password".into(),
                    signature: crypto::sign(&key, proof.as_bytes()),
                }
            ),
            Err(Error::Unauthorized)
        ));
    }
    transaction(service.repository.as_ref(), false, |unit| {
        let saved = unit.get(Kind::Operation, "login-limit:admin")?.unwrap();
        assert_eq!(saved["attempts"].as_array().unwrap().len(), 1);
        assert!(unit.secret("login-limit:admin")?.is_none());
        Ok(())
    })
    .unwrap();
    login(&service, &key);
    transaction(service.repository.as_ref(), false, |unit| {
        assert!(unit.get(Kind::Operation, "login-limit:admin")?.is_none());
        Ok(())
    })
    .unwrap();
}

#[test]
fn remote_sweep_preserves_renewed_candidates_and_matches_transition_checks() {
    use crate::remote::{GrantInput, RemoteRequest};
    use netgo_store::{get, put};
    let service = setup();
    let connect = |seed| {
        let auth = login_type(&service, &SigningKey::from_bytes(&[seed; 32]), "");
        let client = principal(&service, &auth);
        let peer = service.register_peer(&client, vec![]).unwrap();
        service
            .acquire_lease(&client, &peer.id, 1, false, &crypto::id())
            .unwrap();
        principal(&service, &auth)
    };
    let host = connect(21);
    let viewer = connect(22);
    let boot = crypto::encode(&[1; 16]);
    service
        .register_host(
            &host,
            Host {
                id: host.device.id.clone(),
                name: "Workstation".into(),
                platform: "linux".into(),
                boot: boot.clone(),
                transport_key: crypto::encode(&[3; 32]),
                enabled: true,
                capabilities: CAP_VIEW,
                require_consent: false,
                port: 29990,
                revision: 0,
                last_seen: zero_time(),
            },
        )
        .unwrap();
    service
        .save_grant(
            &host,
            GrantInput {
                user_id: viewer.user.id.clone(),
                host_id: host.device.id.clone(),
                capabilities: CAP_VIEW,
                edit_token: String::new(),
                expires_at: zero_time(),
            },
        )
        .unwrap();
    let issued = service
        .acquire_remote(
            &viewer,
            RemoteRequest {
                host_id: host.device.id.clone(),
                capabilities: CAP_VIEW,
            },
            &crypto::id(),
        )
        .unwrap();
    let remote: RemoteSession = transaction(service.repository.as_ref(), false, |unit| {
        get(unit, Kind::Remote, &issued.session.id)
    })
    .unwrap();
    assert!(service.invalid_remote_sessions().unwrap().is_empty());
    service.sweep().unwrap();
    transaction(service.repository.as_ref(), true, |unit| {
        assert!(service.remote_valid(unit, &remote)?);
        let mut stale: Host = get(unit, Kind::Host, &host.device.id)?;
        stale.last_seen = now() - chrono::Duration::seconds(16);
        put(unit, Kind::Host, &stale.id, &stale)
    })
    .unwrap();
    let candidates = service.invalid_remote_sessions().unwrap();
    assert_eq!(candidates, std::slice::from_ref(&remote.id));
    service
        .heartbeat_host(&host, &host.device.id, &boot)
        .unwrap();
    transaction(service.repository.as_ref(), true, |unit| {
        assert!(!service.expire_remote_sessions(unit, &candidates)?);
        assert!(service.remote_valid(unit, &remote)?);
        Ok(())
    })
    .unwrap();

    // Mutate one dependency at a time to keep both authorization paths aligned.
    for (kind, id, field, value) in [
        (
            Kind::Credential,
            remote.controller_auth.clone(),
            "auth_revision",
            json!(u64::MAX),
        ),
        (
            Kind::Credential,
            remote.controller_auth.clone(),
            "expires_at",
            json!(now() - chrono::Duration::seconds(1)),
        ),
        (Kind::User, viewer.user.id.clone(), "disabled", json!(true)),
        (Kind::Host, host.device.id.clone(), "enabled", json!(false)),
        (
            Kind::Host,
            host.device.id.clone(),
            "boot",
            json!("different-boot"),
        ),
        (
            Kind::Grant,
            remote.grant_id.clone(),
            "revision",
            json!(u64::MAX),
        ),
        (
            Kind::Grant,
            remote.grant_id.clone(),
            "capabilities",
            json!(0),
        ),
        (
            Kind::Grant,
            remote.grant_id.clone(),
            "expires_at",
            json!(now() - chrono::Duration::seconds(1)),
        ),
        (
            Kind::Lease,
            remote.controller_lease.clone(),
            "peer_id",
            json!("different-peer"),
        ),
        (
            Kind::Lease,
            remote.host_lease.clone(),
            "ip",
            json!("100.96.255.254"),
        ),
        (
            Kind::Lease,
            remote.host_lease.clone(),
            "expires_at",
            json!(now() - chrono::Duration::seconds(1)),
        ),
    ] {
        let original = transaction(service.repository.as_ref(), true, |unit| {
            let original = unit.get(kind, &id)?.unwrap();
            let mut changed = original.clone();
            changed[field] = value;
            unit.put(kind, &id, &changed)?;
            assert!(!service.remote_valid(unit, &remote)?, "{kind:?}.{field}");
            Ok(original)
        })
        .unwrap();
        assert_eq!(
            service.invalid_remote_sessions().unwrap(),
            std::slice::from_ref(&remote.id),
            "{kind:?}.{field}"
        );
        transaction(service.repository.as_ref(), true, |unit| {
            unit.put(kind, &id, &original)
        })
        .unwrap();
    }

    transaction(service.repository.as_ref(), true, |unit| {
        unit.delete(Kind::Grant, &remote.grant_id)
    })
    .unwrap();
    assert_eq!(
        service.invalid_remote_sessions().unwrap(),
        std::slice::from_ref(&remote.id)
    );
    service.sweep().unwrap();
    let closed: RemoteSession = transaction(service.repository.as_ref(), false, |unit| {
        get(unit, Kind::Remote, &remote.id)
    })
    .unwrap();
    assert_eq!(closed.state, RemotePhase::Closed);
    assert_eq!(closed.close_reason, "authorization_expired");
    assert!(service.invalid_remote_sessions().unwrap().is_empty());
}
