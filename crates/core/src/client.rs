//! One connection owner and generation fence shared by all platform frontends.
mod bootstrap;
mod maintenance;
use crate::{
    http::Transport,
    network::{Network, TunFactory},
    vault::{Vault, atomic_write, seed},
};
use bootstrap::Login;
use ed25519_dalek::SigningKey;
use maintenance::Session;
use netgo_domain::{crypto, *};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{path::PathBuf, sync::Arc, time::Duration};
use tokio::{
    sync::{Mutex, watch},
    task::JoinHandle,
};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct ProfileSummary {
    #[serde(rename = "ID")]
    pub id: String,
    pub name: String,
    pub origin: String,
    pub ca_digest: String,
}

pub const MAX_PROFILE: usize = 1024 * 1024;

/// Validate before saving a profile in either native storage or the client store.
pub fn encode_profile(profile: &Profile) -> Result<Vec<u8>> {
    profile.validate()?;
    let encoded = serde_json::to_vec(profile)?;
    if encoded.len() > MAX_PROFILE {
        return Err(Error::Invalid("profile_too_large"));
    }
    Ok(encoded)
}

// Allow for JSON string escaping, RPC authentication and operation metadata.
const fn envelope_size(payload: usize) -> usize {
    2 * payload + 4096
}
pub const MAX_ENVELOPE: usize = envelope_size(MAX_PROFILE);
pub fn check_request(request: &Value, length: usize) -> Result<()> {
    let max = match request["operation"].as_str() {
        Some("import") => MAX_ENVELOPE,
        Some("remote_command") => envelope_size(MAX_CONTROL_BODY_BYTES),
        _ => MAX_CONTROL_BODY_BYTES,
    };
    if length > max {
        return Err(Error::Invalid("request_too_large"));
    }
    Ok(())
}

#[test]
fn control_and_import_budgets_are_independent() {
    let import = json!({"operation":"import"});
    let command = json!({"operation":"remote_command"});
    assert!(check_request(&import, MAX_ENVELOPE).is_ok());
    assert!(check_request(&import, MAX_ENVELOPE + 1).is_err());
    assert!(check_request(&command, 2 * MAX_CONTROL_BODY_BYTES + 128).is_ok());
    assert!(check_request(&command, MAX_PROFILE).is_err());
    assert!(check_request(&json!({"operation":"connect"}), MAX_CONTROL_BODY_BYTES + 1).is_err());
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Status {
    pub generation: u64,
    pub state: String,
    pub site_id: String,
    pub error: String,
    pub internet: bool,
    pub lease: Option<Lease>,
    pub path: String,
    pub user_name: String,
    pub control: String,
    pub control_candidate: String,
    pub data: DataStatus,
    pub remote_ready: bool,
    pub remote_active: bool,
    pub profiles_revision: u64,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct DataStatus {
    pub state: String,
    pub path: String,
    pub ip: String,
    pub peers: Vec<crate::network::PeerHealth>,
    pub rx: u64,
    pub tx: u64,
    pub total_rx: u64,
    pub total_tx: u64,
    pub stats_stale: bool,
}
impl Default for Status {
    fn default() -> Self {
        Self {
            generation: 0,
            state: "disconnected".into(),
            site_id: String::new(),
            error: String::new(),
            internet: false,
            lease: None,
            path: String::new(),
            user_name: String::new(),
            control: String::new(),
            control_candidate: String::new(),
            data: DataStatus::default(),
            remote_ready: false,
            remote_active: false,
            profiles_revision: 0,
        }
    }
}
impl Status {
    fn clear_session(&mut self) {
        self.lease = None;
        self.path.clear();
        self.control.clear();
        self.control_candidate.clear();
        self.data = DataStatus::default();
        self.remote_active = false;
        self.remote_ready = false;
    }
    fn remote_access(&self) -> RemoteAccess {
        if self
            .lease
            .as_ref()
            .is_some_and(|lease| !lease.id.is_empty())
        {
            connection_access(&self.state)
        } else {
            RemoteAccess::Idle
        }
    }
    fn remote_flags(&mut self) {
        let access = self.remote_access();
        self.remote_active = access != RemoteAccess::Idle;
        self.remote_ready = access == RemoteAccess::Ready;
    }
}
struct Connection {
    generation: u64,
    site: String,
    user: String,
    device: String,
    key: Arc<SigningKey>,
    transport: Arc<Transport>,
    stop: watch::Receiver<bool>,
}
struct Owner {
    stop: watch::Sender<bool>,
    task: JoinHandle<()>,
}
pub struct Client {
    root: PathBuf,
    vault: Arc<dyn Vault>,
    factory: Arc<dyn TunFactory>,
    operation: Mutex<()>,
    owner: Mutex<Option<Owner>>,
    connection: Mutex<Option<Arc<Connection>>>,
    status: watch::Sender<Status>,
    path_changes: watch::Sender<bool>,
    cancellations: std::sync::atomic::AtomicU64,
}
impl Client {
    pub fn new(
        root: PathBuf,
        vault: Arc<dyn Vault>,
        factory: Arc<dyn TunFactory>,
    ) -> Result<Arc<Self>> {
        if !root.is_absolute() {
            return Err(Error::Invalid("absolute_client_root_required"));
        }
        std::fs::create_dir_all(root.join("profiles"))?;
        let generation = match std::fs::read(root.join("generation")) {
            Ok(bytes) => serde_json::from_slice(&bytes)?,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => 0,
            Err(error) => return Err(error.into()),
        };
        let (status, _) = watch::channel(Status {
            generation,
            ..Default::default()
        });
        Ok(Arc::new(Self {
            root,
            vault,
            factory,
            operation: Mutex::new(()),
            owner: Mutex::new(None),
            connection: Mutex::new(None),
            status,
            path_changes: watch::channel(true).0,
            cancellations: std::sync::atomic::AtomicU64::new(0),
        }))
    }
    pub fn status(&self) -> Status {
        let mut status = self.status.borrow().clone();
        status.remote_flags();
        status
    }
    pub fn profiles(&self) -> Result<Vec<ProfileSummary>> {
        let mut profiles = Vec::new();
        for file in std::fs::read_dir(self.root.join("profiles"))? {
            let file = file?;
            if file.path().extension().is_some_and(|v| v == "json") {
                let profile: Profile = serde_json::from_slice(&std::fs::read(file.path())?)?;
                profile.validate()?;
                profiles.push(ProfileSummary {
                    id: profile.id,
                    name: profile.name,
                    origin: profile.origin,
                    ca_digest: crypto::hash(profile.ca),
                });
            }
        }
        profiles.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(profiles)
    }
    pub async fn import(&self, profile: Profile, trusted: bool) -> Result<()> {
        let _operation = self.operation.lock().await;
        let encoded = encode_profile(&profile)?;
        if !["disconnected", "failed"].contains(&self.status().state.as_str()) {
            return Err(Error::Invalid("disconnect_before_import"));
        }
        let file = self
            .root
            .join("profiles")
            .join(format!("{}.json", profile.id));
        if file.exists() {
            let previous: Profile = serde_json::from_slice(&std::fs::read(&file)?)?;
            profile.validate_update(&previous, trusted)?;
        }
        atomic_write(&file, &encoded)?;
        self.status
            .send_modify(|status| status.profiles_revision += 1);
        Ok(())
    }
    async fn stop_owner(&self) -> Result<()> {
        let mut slot = self.owner.lock().await;
        let Some(owner) = slot.as_mut() else {
            return Ok(());
        };
        owner.stop.send_replace(true);
        // An SDK request can be abandoned. Keep the handle in the slot until
        // joining completes, including across timeouts and cancelled waits.
        let joined = tokio::time::timeout(Duration::from_secs(25), &mut owner.task)
            .await
            .map_err(|_| Error::Unavailable("engine_cleanup_failed"))?;
        slot.take();
        joined.map_err(|_| Error::Unavailable("engine_cleanup_failed"))
    }
    pub async fn disconnect(&self) -> Result<()> {
        let _operation = self.operation.lock().await;
        let generation = self
            .status
            .borrow()
            .generation
            .checked_add(1)
            .ok_or(Error::Conflict)?;
        self.mark_stopping();
        let result = self.stop_owner().await;
        self.status.send_modify(|status| {
            if result.is_ok() {
                status.generation = generation;
            }
            status.state = if result.is_ok() {
                "disconnected"
            } else {
                "failed"
            }
            .into();
            status.error = result
                .as_ref()
                .err()
                .map(ToString::to_string)
                .unwrap_or_default();
            status.clear_session();
        });
        result
    }
    async fn connect(self: &Arc<Self>, site: &str, login: Option<Login>) -> Result<()> {
        let cancellation = self
            .cancellations
            .load(std::sync::atomic::Ordering::Acquire);
        let _operation = self.operation.lock().await;
        if !valid_id(site) {
            return Err(Error::Invalid("invalid_profile"));
        }
        let profile: Profile = serde_json::from_slice(&std::fs::read(
            self.root.join("profiles").join(format!("{site}.json")),
        )?)?;
        profile.validate()?;
        if profile.id != site {
            return Err(Error::Invalid("invalid_profile"));
        }
        let login = match login {
            Some(login) => login,
            None => Login::restore(self.vault.as_ref(), &profile)?,
        };
        self.stop_owner().await?;
        let mut slot = self.owner.lock().await;
        if self
            .cancellations
            .load(std::sync::atomic::Ordering::Acquire)
            != cancellation
        {
            return Err(Error::Cancelled);
        }
        let previous = self.status();
        let generation = previous.generation.checked_add(1).ok_or(Error::Conflict)?;
        atomic_write(
            &self.root.join("generation"),
            &serde_json::to_vec(&generation)?,
        )?;
        let (stop, stopped) = watch::channel(false);
        let this = self.clone();
        self.status.send_replace(Status {
            generation,
            profiles_revision: previous.profiles_revision,
            site_id: site.into(),
            state: "probing".into(),
            internet: login.internet,
            ..Default::default()
        });
        let cancelled = stopped.clone();
        // Subscribe before probing so a mobile path change during login is retained.
        let changes = self.path_changes.subscribe();
        let task = crate::runtime().spawn(async move {
            let result = login
                .run(&this, generation, profile, stopped, changes)
                .await;
            this.status.send_modify(|status| {
                if status.generation != generation {
                    return;
                }
                let failed = result.is_err() && !*cancelled.borrow();
                status.state = if failed { "failed" } else { "disconnected" }.into();
                status.error = result
                    .err()
                    .filter(|_| failed)
                    .map(|e| e.to_string())
                    .unwrap_or_default();
                status.clear_session();
            });
        });
        *slot = Some(Owner {
            stop: stop.clone(),
            task,
        });
        drop(slot);
        // cancel() can race the short interval while this slot is locked.
        if self
            .cancellations
            .load(std::sync::atomic::Ordering::Acquire)
            != cancellation
        {
            stop.send_replace(true);
            self.mark_stopping();
        }
        Ok(())
    }
    fn update(&self, generation: u64, state: &str, error: &str) {
        self.status.send_modify(|status| {
            if status.generation != generation || status.state == "disconnecting" {
                return;
            }
            status.state = state.into();
            status.error = error.into();
            status.path.clear();
            status.data.path.clear();
            status.data.peers.clear();
            status.data.state = state.into();
            status.data.stats_stale = true;
            status.data.tx = 0;
            status.data.rx = 0;
        });
    }

    async fn remote_snapshot<T>(
        &self,
        site: &str,
        starting: bool,
        snapshot: impl FnOnce(&Lease) -> T,
    ) -> Result<(Arc<Connection>, T)> {
        let connection = self
            .connection
            .lock()
            .await
            .clone()
            .ok_or(Error::Unavailable("remote_site_disconnected"))?;
        let status = self.status.borrow();
        let access = status.remote_access();
        if connection.site != site
            || status.site_id != site
            || status.generation != connection.generation
            || *connection.stop.borrow()
            || access == RemoteAccess::Idle
            || (starting && access != RemoteAccess::Ready)
        {
            return Err(Error::Unavailable("remote_site_disconnected"));
        }
        let lease = status
            .lease
            .as_ref()
            .filter(|lease| {
                lease.generation == connection.generation
                    && lease.expires_at > connection.transport.server_now()
            })
            .ok_or(Error::Unavailable("session_ended"))?;
        Ok((connection, snapshot(lease)))
    }
    pub async fn remote_context(&self, site: &str) -> Result<Value> {
        let (connection, lease) = self.remote_snapshot(site, false, Lease::clone).await?;
        Ok(json!({
            "site_id":site,"user_id":connection.user,"device_id":connection.device,
            "public_key":crypto::encode(connection.key.verifying_key().as_bytes()),
            "generation":connection.generation,"lease":lease
        }))
    }
    pub async fn remote_command(
        &self,
        site: &str,
        method: &str,
        path: &str,
        body: Option<Value>,
        idempotency: &str,
    ) -> Result<Value> {
        if !remote_allowed(method, path) {
            return Err(Error::Invalid("remote_invalid_operation"));
        }
        let starting = matches!(
            (method, path),
            ("POST", "/netgo/v4/remote/sessions") | ("PUT", "/netgo/v4/remote/host")
        );
        let (connection, _) = self.remote_snapshot(site, starting, |_| ()).await?;
        let mut stop = connection.stop.clone();
        tokio::select! {_=stop.changed()=>Err(Error::Cancelled),result=connection.transport.call(method,path,body,idempotency)=>result}
    }
    pub async fn sign_possession(&self, site: &str, message: &[u8]) -> Result<Vec<u8>> {
        if message.len() != 123 || !message.starts_with(b"NetGo remote possession v1\0") {
            return Err(Error::Invalid("remote_invalid_proof"));
        }
        let (connection, _) = self.remote_snapshot(site, false, |_| ()).await?;
        crypto::decode(&crypto::sign(&connection.key, message))
    }
    pub fn cancel(&self) {
        self.cancellations
            .fetch_add(1, std::sync::atomic::Ordering::AcqRel);
        if let Ok(owner) = self.owner.try_lock()
            && let Some(owner) = owner.as_ref()
        {
            let _ = owner.stop.send(true);
        }
        self.mark_stopping();
    }
    fn mark_stopping(&self) {
        self.status.send_modify(|status| {
            if matches!(status.state.as_str(), "disconnected" | "failed") {
                return;
            }
            status.state = "disconnecting".into();
            status.remote_ready = false;
            status.remote_active = false;
        });
    }
    pub async fn network_changed(&self, available: bool) {
        let connection = self.connection.lock().await.clone();
        if let Some(connection) = connection {
            if *connection.stop.borrow() {
                return;
            }
            self.update(
                connection.generation,
                "recovering",
                if available { "" } else { "network_unavailable" },
            );
            connection.transport.reset().await;
        }
        let _ = self.path_changes.send(available);
    }
    pub async fn execute(self: &Arc<Self>, request: Value) -> Result<Value> {
        let operation = request["operation"]
            .as_str()
            .ok_or(Error::Invalid("invalid_client_operation"))?;
        let text = |key: &str| request[key].as_str().unwrap_or("");
        match operation {
            "status" => Ok(serde_json::to_value(self.status())?),
            "profiles" => Ok(serde_json::to_value(self.profiles()?)?),
            "import" => {
                let profile: Profile = if let Some(raw) = request["profile"].as_str() {
                    if raw.len() > MAX_PROFILE {
                        return Err(Error::Invalid("profile_too_large"));
                    }
                    serde_json::from_str(raw)?
                } else {
                    serde_json::from_value(request["profile"].clone())?
                };
                self.import(profile, request["trusted"].as_bool().unwrap_or(false))
                    .await?;
                Ok(json!({"imported":true}))
            }
            "connect" | "restore" => {
                let login = (operation == "connect")
                    .then(|| Login::deserialize(&request))
                    .transpose()?;
                self.connect(text("site"), login).await?;
                Ok(serde_json::to_value(self.status())?)
            }
            "disconnect" => {
                self.disconnect().await?;
                Ok(serde_json::to_value(self.status())?)
            }
            "forget" => {
                let _operation = self.operation.lock().await;
                let site = text("site");
                let status = self.status();
                if status.site_id == site
                    && !matches!(status.state.as_str(), "disconnected" | "failed")
                {
                    return Err(Error::Invalid("disconnect_before_forget"));
                }
                if !valid_id(site) {
                    return Err(Error::Invalid("invalid_profile"));
                }
                // A non-empty tombstone also works with native vaults that reject empty values.
                self.vault.write(&format!("remember:{site}"), b"null")?;
                Ok(json!({"forgotten":true}))
            }

            "remote_context" => self.remote_context(text("site")).await,
            "remote_command" => {
                let body = if request["body"].is_null() {
                    None
                } else if request["body"].is_string() {
                    if text("body").is_empty() {
                        None
                    } else {
                        Some(serde_json::from_str(text("body"))?)
                    }
                } else {
                    Some(request["body"].clone())
                };
                self.remote_command(
                    text("site"),
                    text("method"),
                    text("path"),
                    body,
                    text("idempotency"),
                )
                .await
            }
            "sign_possession" => Ok(
                json!({"signature":crypto::encode(&self.sign_possession(text("site"),&crypto::decode(text("message"))?).await?)}),
            ),
            "network_changed" => {
                self.network_changed(request["available"].as_bool().unwrap_or(false))
                    .await;
                Ok(json!({"notified":true}))
            }
            _ => Err(Error::Invalid("invalid_client_operation")),
        }
    }
}

#[tokio::test]
async fn abandoned_disconnect_retains_the_worker_until_joined() {
    use tokio::sync::oneshot;
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../.cache/tests/rust-rewrite/connection")
        .join(crypto::id());
    let vault = Arc::new(crate::vault::NativeVault::new(root.clone()));
    let client = Client::new(root, vault, Arc::new(crate::network::NativeTun)).unwrap();
    client.cancel();
    assert_eq!(client.status().state, "disconnected");
    let (stop, mut stopped) = watch::channel(false);
    let (release, wait) = oneshot::channel();
    let (observed, cancelled) = oneshot::channel();
    let task = tokio::spawn(async move {
        stopped.changed().await.unwrap();
        observed.send(()).unwrap();
        wait.await.unwrap();
    });
    *client.owner.lock().await = Some(Owner { stop, task });
    client.status.send_modify(|s| s.state = "connected".into());
    tokio::select! {
        result = client.disconnect() => panic!("premature disconnect: {result:?}"),
        result = cancelled => result.unwrap(),
    }
    assert!(client.owner.lock().await.is_some());
    assert_eq!(client.status().state, "disconnecting");
    release.send(()).unwrap();
    client.disconnect().await.unwrap();
    assert!(client.owner.lock().await.is_none());
    assert_eq!(client.status().state, "disconnected");
}
