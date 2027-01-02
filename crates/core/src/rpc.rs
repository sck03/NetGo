//! Owner-scoped desktop IPC. The privileged agent exposes only finite client operations.
#[cfg(unix)]
mod local;
#[cfg(windows)]
pub mod system;
#[cfg(test)]
mod tests;
use crate::{
    Client,
    client::{ClientRequest, MAX_ENVELOPE, check_request},
    vault::atomic_write,
};
use netgo_domain::{Error, Result, crypto};
use serde_json::{Value, json};
use std::{path::PathBuf, sync::Arc};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};
pub fn endpoint(root: &std::path::Path) -> String {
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
    pub fn desktop(root: &std::path::Path, _isolated: bool) -> Result<Self> {
        #[cfg(windows)]
        if !_isolated && let Some(service) = system::Installation::discover()? {
            return Ok(service.client());
        }
        Ok(Self {
            endpoint: endpoint(root),
            token_file: root.join("agent.token"),
        })
    }

    pub fn managed(&self) -> bool {
        #[cfg(windows)]
        {
            self.endpoint == system::ENDPOINT
        }
        #[cfg(not(windows))]
        {
            false
        }
    }

    pub async fn execute_request(&self, request: ClientRequest) -> Result<Value> {
        self.execute(serde_json::to_value(request)?).await
    }
    pub async fn execute(&self, request: Value) -> Result<Value> {
        let token = std::fs::read_to_string(&self.token_file)
            .map_err(|_| Error::Unavailable("network_service_unavailable"))?;
        #[cfg(unix)]
        let stream = tokio::net::UnixStream::connect(&self.endpoint).await;
        #[cfg(windows)]
        let stream = system::connect(&self.endpoint).await;
        let stream = stream.map_err(|_| Error::Unavailable("network_service_unavailable"))?;
        #[cfg(windows)]
        if self.managed() {
            system::verify_server(&stream)?;
        }
        exchange(stream, json!({"token":token,"request":request})).await
    }
}
async fn exchange<S: AsyncRead + AsyncWrite + Unpin>(
    mut stream: S,
    request: Value,
) -> Result<Value> {
    let bytes = serde_json::to_vec(&request)?;
    check_request(&request["request"], bytes.len())?;
    let mut line = String::new();
    tokio::time::timeout(std::time::Duration::from_secs(25), async {
        stream.write_all(&bytes).await?;
        stream.write_all(b"\n").await?;
        BufReader::new(stream)
            .take(1_048_577)
            .read_line(&mut line)
            .await
    })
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
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        writer.write_all(&bytes).await?;
        writer.write_all(b"\n").await
    })
    .await
    .map_err(|_| Error::Cancelled)??;
    Ok(())
}
/// A desktop agent serves one local owner. Service and interactive starts use
/// the same shutdown path, including failed readiness and IPC accept errors.
pub struct AgentServer {
    pub endpoint: String,
    pub token_file: PathBuf,
    pub owner_uid: Option<u32>,
    #[cfg(windows)]
    pub owner: Option<system::Owner>,
}

impl AgentServer {
    pub async fn run(
        self,
        client: Arc<Client>,
        shutdown: impl Future<Output = ()>,
        ready: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        #[cfg(windows)]
        let owner_sid = self.owner.as_ref().map(|v| v.sid.as_str());
        #[cfg(windows)]
        let mut server = system::listen(&self.endpoint, owner_sid, true)?;
        #[cfg(unix)]
        let (listener, _socket, owner) = local::listen(&self.endpoint, self.owner_uid).await?;

        let token = Arc::new(crypto::id());
        atomic_write(&self.token_file, token.as_bytes())?;
        let mut requests = tokio::task::JoinSet::new();
        tokio::pin!(shutdown);
        let result: Result<()> = async {
            #[cfg(unix)]
            if let Some(owner) = self.owner_uid {
                local::assign(&self.token_file, owner)?;
            }
            ready()?;
            loop {
                // Keep the next accept pending at the OS when at capacity.
                #[cfg(windows)]
                let accept = server.connect();
                #[cfg(unix)]
                let accept = listener.accept();
                let session_lost = async {
                    #[cfg(windows)]
                    if let Some(owner) = &self.owner {
                        return owner.session.lost().await;
                    }
                    std::future::pending::<()>().await
                };
                tokio::select! {
                    biased;
                    _ = &mut shutdown => return Ok(()),
                    _ = session_lost => {
                        #[cfg(windows)]
                        if let Some(owner) = &self.owner {
                            requests.shutdown().await;
                            client.end_login_session().await?;
                            owner.session.reset();
                        }
                    }
                    _ = requests.join_next(), if !requests.is_empty() => {}
                    incoming = accept, if requests.len() < 32 => {
                        #[cfg(unix)]
                        let connected = {
                            let (stream, _) = incoming?;
                            if stream.peer_cred()?.uid() != owner { continue; }
                            stream
                        };
                        #[cfg(windows)]
                        let connected = {
                            incoming?;
                            let connected = server;
                            server = system::listen(&self.endpoint, owner_sid, false)?;
                            if self.owner.as_ref().is_some_and(|v| !v.accepts(&connected)) { continue; }
                            connected
                        };
                        requests.spawn(serve(connected, client.clone(), token.clone()));
                    }
                }
            }
        }.await;
        client.cancel();
        requests.shutdown().await;
        // The listener drops on return. Do not unlink a successor's token.
        if std::fs::read(&self.token_file).is_ok_and(|value| value == token.as_bytes()) {
            let _ = std::fs::remove_file(&self.token_file);
        }
        client.disconnect().await?;
        result
    }
}
