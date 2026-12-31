use super::*;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

async fn reply(wire: Vec<u8>, finish: bool) -> (reqwest::Response, tokio::task::JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut request = [0; 4096];
        assert!(
            stream.read(&mut request).await.unwrap() > 0,
            "client closed before request"
        );
        stream.write_all(&wire).await.unwrap();
        if !finish {
            std::future::pending::<()>().await;
        }
    });
    let response = reqwest::Client::builder()
        .no_proxy()
        .timeout(std::time::Duration::from_secs(5))
        .build()
        .unwrap()
        .get(format!("http://{address}/"))
        .send()
        .await
        .unwrap();
    (response, server)
}

#[tokio::test]
async fn probe_limit_covers_declared_and_chunked_bodies_before_eof() {
    for wire in [
        b"HTTP/1.1 200 OK\r\nContent-Length: 129\r\n\r\n".to_vec(),
        format!(
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n40\r\n{}\r\n41\r\n{}\r\n",
            "x".repeat(64),
            "y".repeat(65)
        )
        .into_bytes(),
    ] {
        let (response, server) = reply(wire, false).await;
        let result = tokio::time::timeout(
            std::time::Duration::from_secs(1),
            read(response, 128, "probe_too_large"),
        )
        .await
        .expect("oversized reply must not wait for EOF");
        server.abort();
        assert!(matches!(result, Err(Error::Invalid("probe_too_large"))));
    }
    let wire = format!(
        "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n40\r\n{}\r\n40\r\n{}\r\n0\r\n\r\n",
        "x".repeat(64),
        "y".repeat(64)
    );
    let (response, server) = reply(wire.into_bytes(), true).await;
    assert_eq!(
        read(response, 128, "probe_too_large").await.unwrap().len(),
        128
    );
    server.await.unwrap();
}

#[tokio::test]
async fn provider_json_has_its_own_budget() {
    let body = serde_json::to_vec(&serde_json::json!({"data": "x".repeat(96 * 1024)})).unwrap();
    let mut wire =
        format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n", body.len()).into_bytes();
    wire.extend_from_slice(&body);
    let (response, server) = reply(wire, true).await;
    assert_eq!(
        json(response, "provider_too_large").await.unwrap()["data"]
            .as_str()
            .unwrap()
            .len(),
        96 * 1024
    );
    server.await.unwrap();

    let wire = format!(
        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n",
        MAX_PROVIDER_BODY_BYTES + 1
    );
    let (response, server) = reply(wire.into_bytes(), false).await;
    let result = json(response, "provider_too_large").await;
    server.abort();
    assert!(matches!(result, Err(Error::Invalid("provider_too_large"))));
}
