//! Owner-scoped desktop IPC. The privileged agent exposes only finite client operations.
use crate::{
    Client,
    client::{ClientRequest, MAX_ENVELOPE, check_request},
    vault::atomic_write,
};
use netgo_domain::{Error, Result, crypto};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};
pub fn endpoint(root: &Path) -> String {
    #[cfg(windows)]
    {
        format!(
            "\\\\.\\pipe\\NetGo-Rust-{}",
            &crypto::hash(root.to_string_lossy().as_bytes())[..24]
        )
    }
    #[cfg(not(windows))]
    {
        root.join("client.sock").to_string_lossy().into_owned()
    }
}
#[derive(Clone)]
pub struct AgentClient {
    pub endpoint: String,
    pub token_file: PathBuf,
}
impl AgentClient {
    pub async fn execute_request(&self, request: ClientRequest) -> Result<Value> {
        self.execute(serde_json::to_value(request)?).await
    }
    pub async fn execute(&self, request: Value) -> Result<Value> {
        let token = std::fs::read_to_string(&self.token_file)
            .map_err(|_| Error::Unavailable("network_service_unavailable"))?;
        #[cfg(unix)]
        let stream = tokio::net::UnixStream::connect(&self.endpoint).await;
        #[cfg(windows)]
        let stream = tokio::net::windows::named_pipe::ClientOptions::new().open(&self.endpoint);
        let stream = stream.map_err(|_| Error::Unavailable("network_service_unavailable"))?;
        exchange(stream, json!({"token":token,"request":request})).await
    }
}
async fn exchange<S: AsyncRead + AsyncWrite + Unpin>(
    mut stream: S,
    request: Value,
) -> Result<Value> {
    let bytes = serde_json::to_vec(&request)?;
    check_request(&request["request"], bytes.len())?;
    stream.write_all(&bytes).await?;
    stream.write_all(b"\n").await?;
    let mut line = String::new();
    tokio::time::timeout(
        std::time::Duration::from_secs(25),
        BufReader::new(stream).take(1_048_577).read_line(&mut line),
    )
    .await
    .map_err(|_| Error::Unavailable("network_service_timeout"))??;
    if line.len() > 1_048_577 || !line.ends_with('\n') {
        return Err(Error::Invalid("invalid_ipc_response"));
    }
    let value: Value = serde_json::from_str(&line)?;
    if value["error"].is_string() && !value["error"].as_str().unwrap_or("").is_empty() {
        return Err(Error::remote(
            value["error"].as_str().unwrap_or("network_service_failed"),
        ));
    }
    Ok(value["value"].clone())
}
async fn serve<S: AsyncRead + AsyncWrite + Unpin>(
    stream: S,
    client: Arc<Client>,
    token: Arc<String>,
) -> Result<()> {
    let (reader, mut writer) = tokio::io::split(stream);
    let mut line = String::new();
    tokio::time::timeout(
        std::time::Duration::from_secs(5),
        BufReader::new(reader)
            .take((MAX_ENVELOPE + 1) as u64)
            .read_line(&mut line),
    )
    .await
    .map_err(|_| Error::Cancelled)??;
    if line.len() > MAX_ENVELOPE + 1 || !line.ends_with('\n') {
        return Err(Error::Invalid("request_too_large"));
    }
    let mut envelope: Value = serde_json::from_str(&line)?;
    if envelope["token"].as_str() != Some(token.as_str()) {
        return Err(Error::Forbidden);
    }
    check_request(&envelope["request"], line.len() - 1)?;
    let result = client.execute(envelope["request"].take()).await;
    let response = match result {
        Ok(value) => json!({"value":value}),
        Err(error) => json!({"error":error.to_string()}),
    };
    let bytes = serde_json::to_vec(&response)?;
    if bytes.len() > 1_048_576 {
        return Err(Error::Invalid("response_too_large"));
    }
    writer.write_all(&bytes).await?;
    writer.write_all(b"\n").await?;
    Ok(())
}
pub async fn run(
    client: Arc<Client>,
    endpoint: &str,
    token_file: &Path,
    owner_uid: Option<u32>,
) -> Result<()> {
    #[cfg(windows)]
    let mut server = tokio::net::windows::named_pipe::ServerOptions::new()
        .first_pipe_instance(true)
        .reject_remote_clients(true)
        .create(endpoint)?;
    #[cfg(unix)]
    {
        if Path::new(endpoint).exists() {
            if tokio::net::UnixStream::connect(endpoint).await.is_ok() {
                return Err(Error::Invalid("network_service_already_running"));
            }
            std::fs::remove_file(endpoint)?;
        }
    }
    let token = Arc::new(crypto::id());
    atomic_write(token_file, token.as_bytes())?;
    let mut requests = tokio::task::JoinSet::new();
    let shutdown = tokio::signal::ctrl_c();
    tokio::pin!(shutdown);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Some(owner) = owner_uid {
            use std::os::unix::ffi::OsStrExt;
            let path = std::ffi::CString::new(token_file.as_os_str().as_bytes())
                .map_err(|_| Error::Invalid("invalid_token_path"))?;
            // SAFETY: a valid NUL-terminated path is passed to chown.
            if unsafe { libc::chown(path.as_ptr(), owner, !0) } != 0 {
                return Err(std::io::Error::last_os_error().into());
            }
        }
        let socket = PathBuf::from(endpoint);
        let listener = tokio::net::UnixListener::bind(&socket)?;
        std::fs::set_permissions(&socket, std::fs::Permissions::from_mode(0o600))?;
        if let Some(owner) = owner_uid {
            use std::os::unix::ffi::OsStrExt;
            let path = std::ffi::CString::new(socket.as_os_str().as_bytes())
                .map_err(|_| Error::Invalid("invalid_socket_path"))?;
            if unsafe { libc::chown(path.as_ptr(), owner, !0) } != 0 {
                return Err(std::io::Error::last_os_error().into());
            }
        }
        // SAFETY: getuid takes no arguments and returns the current process UID.
        let owner = owner_uid.unwrap_or_else(|| unsafe { libc::getuid() });
        loop {
            tokio::select! {
                _ = &mut shutdown => break,
                _ = requests.join_next(), if !requests.is_empty() => {}
                incoming = listener.accept() => {
                    let (stream, _) = incoming?;
                    if stream.peer_cred()?.uid() == owner {
                        requests.spawn(serve(stream, client.clone(), token.clone()));
                    }
                }
            }
        }
        requests.shutdown().await;
        client.disconnect().await?;
        std::fs::remove_file(socket)?;
        Ok(())
    }
    #[cfg(windows)]
    {
        let _ = owner_uid;
        loop {
            tokio::select! {
                _ = &mut shutdown => break,
                _ = requests.join_next(), if !requests.is_empty() => {}
                result = server.connect() => {
                    result?;
                    let connected = server;
                    server = tokio::net::windows::named_pipe::ServerOptions::new()
                        .reject_remote_clients(true)
                        .create(endpoint)?;
                    requests.spawn(serve(connected, client.clone(), token.clone()));
                }
            }
        }
        requests.shutdown().await;
        client.disconnect().await
    }
}
