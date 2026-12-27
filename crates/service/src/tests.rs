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
    fn apply(&self, _: &NetworkPolicy) -> Result<()> {
        Ok(())
    }
    fn fail_closed(&self) -> Result<()> {
        Ok(())
    }
}
fn setup() -> Service {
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
            }],
            ca: String::new(),
            gateway_ip: "100.96.0.1".into(),
            gateway_peer_id: "gateway".into(),
            gateway_key: netgo_network::public_key([3; 32]),
            gateway_candidates: vec!["127.0.0.1:18500".into()],
            relays: vec![],
            local_relay: String::new(),
            auxiliary_relay: String::new(),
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
        auxiliaries: vec![],
    };
    let service = Service {
        repository: Arc::new(Sqlite::open(&config.database).unwrap()),
        config: Arc::new(config),
        signing_key: Arc::new(SigningKey::from_bytes(&[4; 32])),
        gate: Arc::new(Gate),
        started: std::time::Instant::now(),
        metrics: Arc::new(crate::metrics::Metrics::default()),
    };
    service
        .initialize_admin("admin", "test-password-strong")
        .unwrap();
    service
}
fn login(service: &Service, key: &SigningKey) -> Value {
    let verifier = crypto::id();
    let auth = service
        .begin(Begin {
            client_type: "admin".into(),
            site_id: "test".into(),
            public_key: crypto::encode(key.verifying_key().as_bytes()),
            wireguard_key: netgo_network::public_key([5; 32]),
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
fn principal(service: &Service, auth: &Value) -> Principal {
    transaction(service.repository.as_ref(), false, |unit| {
        Service::principal(unit, &crypto::hash(auth["token"].as_str().unwrap()), true)
    })
    .unwrap()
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
        crypto::request_message("GET", "/netgo/v3/admin/summary", &stamp, &nonce, &[], token);
    let signature = crypto::sign(&key, message.as_bytes());
    let first = service
        .authenticate(
            "GET",
            "/netgo/v3/admin/summary",
            token,
            &stamp,
            &nonce,
            &signature,
            &[],
            true,
        )
        .unwrap();
    assert!(
        service
            .authenticate(
                "GET",
                "/netgo/v3/admin/summary",
                token,
                &stamp,
                &nonce,
                &signature,
                &[],
                true
            )
            .is_err()
    );
    let refresh = auth["refresh_token"].as_str().unwrap();
    let fresh = service.refresh(&first, refresh).unwrap();
    let nonce = crypto::id();
    let body = serde_json::to_vec(&json!({"refresh_token":refresh})).unwrap();
    let message = crypto::request_message(
        "POST",
        "/netgo/v3/auth/refresh",
        &stamp,
        &nonce,
        &body,
        token,
    );
    let recovered = service
        .authenticate(
            "POST",
            "/netgo/v3/auth/refresh",
            token,
            &stamp,
            &nonce,
            &crypto::sign(&key, message.as_bytes()),
            &body,
            false,
        )
        .unwrap();
    assert_eq!(service.refresh(&recovered, refresh).unwrap(), fresh);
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
