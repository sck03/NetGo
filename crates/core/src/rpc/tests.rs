use super::*;
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;

fn fixture() -> (Arc<Client>, AgentClient) {
    // Keep the socket path below the Unix sockaddr_un limit even on CI.
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../.cache/tests/ipc")
        .join(&crypto::id()[..12]);
    std::fs::create_dir_all(&root).unwrap();
    let root = root.canonicalize().unwrap();
    let client = Client::new(
        root.clone(),
        Arc::new(crate::vault::NativeVault::new(root.join("vault"))),
        Arc::new(crate::network::NativeTun),
    )
    .unwrap();
    (client, AgentClient::desktop(&root, true).unwrap())
}

fn server(ipc: &AgentClient) -> AgentServer {
    AgentServer {
        endpoint: ipc.endpoint.clone(),
        token_file: ipc.token_file.clone(),
        owner_uid: None,
        #[cfg(windows)]
        owner: None,
    }
}

#[tokio::test]
async fn agent_has_a_single_listener_and_cleans_up_on_stop() {
    let (client, ipc) = fixture();
    let (send, ready) = oneshot::channel();
    let stop = CancellationToken::new();
    let task =
        tokio::spawn(
            server(&ipc).run(client.clone(), stop.clone().cancelled_owned(), move || {
                send.send(()).unwrap();
                Ok(())
            }),
        );
    ready.await.unwrap();
    let token = std::fs::read(&ipc.token_file).unwrap();
    assert!(
        server(&ipc)
            .run(client.clone(), std::future::ready(()), || Ok(()))
            .await
            .is_err()
    );
    assert_eq!(std::fs::read(&ipc.token_file).unwrap(), token);
    let (status, profiles) = tokio::join!(
        ipc.execute_request(ClientRequest::Status),
        ipc.execute_request(ClientRequest::Profiles)
    );
    assert_eq!(status.unwrap()["state"], "disconnected");
    assert_eq!(profiles.unwrap(), json!([]));
    stop.cancel();
    task.await.unwrap().unwrap();
    assert!(!ipc.token_file.exists());
    assert!(ipc.execute_request(ClientRequest::Status).await.is_err());
    #[cfg(unix)]
    assert!(!std::path::Path::new(&ipc.endpoint).exists());
}

#[tokio::test]
async fn failed_readiness_releases_listener_and_preserves_replacement_file() {
    let (client, ipc) = fixture();
    let result = server(&ipc)
        .run(client.clone(), std::future::pending(), || {
            Err(Error::Cancelled)
        })
        .await;
    assert!(matches!(result, Err(Error::Cancelled)));
    assert!(!ipc.token_file.exists());
    server(&ipc)
        .run(client, std::future::ready(()), || {
            atomic_write(&ipc.token_file, b"next owner")
        })
        .await
        .unwrap();
    assert_eq!(std::fs::read(&ipc.token_file).unwrap(), b"next owner");
    std::fs::remove_file(&ipc.token_file).unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn ordinary_files_are_not_stale_sockets() {
    let (client, ipc) = fixture();
    std::fs::write(&ipc.endpoint, b"keep").unwrap();
    let result = server(&ipc)
        .run(client, std::future::ready(()), || Ok(()))
        .await;
    assert!(matches!(result, Err(Error::Invalid("invalid_socket_path"))));
    assert_eq!(std::fs::read(&ipc.endpoint).unwrap(), b"keep");
    std::fs::remove_file(&ipc.endpoint).unwrap();
}
