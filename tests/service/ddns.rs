use super::*;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

fn config(record_type: &str) -> Config {
    Config {
        zone_id: "zone".into(),
        record_id: "record".into(),
        name: "remote.example".into(),
        record_type: record_type.into(),
        token_file: "token".into(),
        interface: String::new(),
        address_file: PathBuf::new(),
        address_file_max_age_seconds: 120,
        probe_url: String::new(),
        interval_seconds: 60,
    }
}

#[test]
fn only_global_wan_addresses_are_publishable() {
    for address in [
        "1.1.1.1",
        "8.8.8.8",
        "100.63.255.255",
        "100.128.0.0",
        "192.0.0.9",
        "192.0.0.10",
        "198.17.255.255",
        "198.20.0.0",
        "2001:4860:4860::8888",
        "2606:4700:4700::1111",
        "2a00:1450::1",
    ] {
        assert!(public(address.parse().unwrap()), "{address}");
    }
    for address in [
        "0.1.2.3",
        "10.0.0.1",
        "100.64.0.0",
        "100.127.255.255",
        "127.0.0.1",
        "169.254.1.1",
        "172.16.0.1",
        "192.0.0.8",
        "192.0.0.11",
        "192.0.2.1",
        "192.88.99.1",
        "192.168.1.1",
        "198.18.0.0",
        "198.19.255.255",
        "198.51.100.1",
        "203.0.113.1",
        "224.0.0.1",
        "240.0.0.1",
        "255.255.255.255",
        "::",
        "::1",
        "::ffff:1.1.1.1",
        "::ffff:192.168.1.1",
        "64:ff9b::808:808",
        "100::1",
        "2001::1",
        "2001:2::1",
        "2001:db8::1",
        "2002:808:808::1",
        "3ffe::1",
        "3fff::1",
        "3fff:fff:ffff::1",
        "fc00::1",
        "fe80::1",
        "ff02::1",
    ] {
        assert!(!public(address.parse().unwrap()), "{address}");
    }
}

async fn endpoint(address: &str) -> (String, tokio::task::JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind(address).await.unwrap();
    let url = format!("http://{}/", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        loop {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut request = [0; 4096];
            if stream.read(&mut request).await.unwrap() == 0 {
                continue;
            }
            stream
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok")
                .await
                .unwrap();
        }
    });
    (url, server)
}

#[tokio::test]
async fn probe_connections_use_only_the_record_address_family() {
    let (v4, server4) = endpoint("127.0.0.1:0").await;
    let (v6, server6) = endpoint("[::1]:0").await;
    for (record_type, matching, other) in [("A", &v4, &v6), ("AAAA", &v6, &v4)] {
        let client = probe_client(&config(record_type)).unwrap();
        assert_eq!(
            client
                .get(matching)
                .send()
                .await
                .unwrap()
                .text()
                .await
                .unwrap(),
            "ok"
        );
        let result = tokio::time::timeout(Duration::from_secs(1), client.get(other).send())
            .await
            .expect("a mismatched family must fail without opening a connection");
        assert!(
            result.is_err(),
            "{record_type} used the wrong address family"
        );
    }
    server4.abort();
    server6.abort();
}

#[tokio::test]
async fn address_files_are_bounded_and_match_the_record_family() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../.cache/tests/service-maintenance");
    std::fs::create_dir_all(&root).unwrap();
    let directory = tempfile::tempdir_in(root).unwrap();
    let mut config = config("A");
    config.address_file = directory.path().join("wan-address");
    std::fs::write(&config.address_file, b"1.1.1.1\n").unwrap();
    assert_eq!(
        address(&config).await.unwrap(),
        "1.1.1.1".parse::<IpAddr>().unwrap()
    );
    for invalid in ["100.64.1.2", "240.0.0.1"] {
        std::fs::write(&config.address_file, invalid).unwrap();
        assert!(matches!(
            address(&config).await,
            Err(Error::Invalid("invalid_public_address"))
        ));
    }
    std::fs::write(&config.address_file, b"1.1.1.1\n").unwrap();
    config.record_type = "AAAA".into();
    assert!(matches!(
        address(&config).await,
        Err(Error::Invalid("invalid_public_address"))
    ));

    std::fs::write(&config.address_file, b"2606:4700:4700::1111\n").unwrap();
    assert_eq!(
        address(&config).await.unwrap(),
        "2606:4700:4700::1111".parse::<IpAddr>().unwrap()
    );
    config.record_type = "A".into();
    assert!(matches!(
        address(&config).await,
        Err(Error::Invalid("invalid_public_address"))
    ));

    std::fs::write(&config.address_file, vec![b' '; MAX_ADDRESS_BYTES + 1]).unwrap();
    assert!(matches!(
        address(&config).await,
        Err(Error::Invalid("invalid_wan_address_file"))
    ));
}
