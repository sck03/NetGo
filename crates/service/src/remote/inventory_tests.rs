use chrono::{DateTime, Utc};
use netgo_domain::{Host, HostStatus, HostSummary, RemoteGrant, RemoteHostPage};
use serde_json::{Value, json};
#[test]
fn inventory_wire_fields_match_the_mobile_and_web_fixture() {
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../../tests/contracts/remote-inventory.json"
    ))
    .unwrap();
    let page: RemoteHostPage = serde_json::from_value(fixture.clone()).unwrap();
    assert!(page.valid_after("a"));
    assert!(!page.valid_after("f"));
    let at = DateTime::<Utc>::from_timestamp(1_800_000_000, 0).unwrap();
    for (id, name, consent, capabilities, active, age, lease, busy) in [
        ("b", "工作站", true, 1, 0, 0, true, false),
        ("c", "Studio", false, 3, 0, 0, true, true),
        ("d", "Office", true, 1, 1, 0, true, false),
        ("e", "Offline", true, 0, 0, 16, false, false),
        ("f", "VPN", true, 1, 0, 0, false, false),
    ] {
        let host = Host {
            id: id.into(),
            name: name.into(),
            platform: "linux".into(),
            boot: String::new(),
            transport_key: String::new(),
            enabled: true,
            capabilities: 3,
            require_consent: consent,
            port: 29991,
            revision: 1,
            last_seen: at - chrono::Duration::seconds(age),
        };
        let status = HostStatus::at(&host, at, lease, busy);
        let grant = RemoteGrant {
            id: String::new(),
            user_id: "viewer".into(),
            host_id: id.into(),
            edit_token: String::new(),
            capabilities,
            revision: 1,
            expires_at: if id == "c" {
                "2027-02-10T09:00:00Z".parse().unwrap()
            } else {
                netgo_domain::zero_time()
            },
        };
        let row = json!(HostSummary::new(
            host.clone(),
            status,
            Some(grant),
            "controller",
            1,
            active
        ));
        let expected = fixture["hosts"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["id"] == id)
            .unwrap();
        assert_eq!(&row, expected, "{id}");
        let admin = json!(HostSummary::new(host, status, None, "controller", 0, 0));
        assert_eq!(admin["capabilities"], 3);
        assert!(admin.get("connect_error").is_none());
    }
}
