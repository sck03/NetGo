//! One connection owner and generation fence shared by all platform frontends.
mod bootstrap;
mod maintenance;
mod profiles;
mod request;
use crate::{
    http::Transport,
    network::{Network, TunFactory},
    vault::{Vault, atomic_write, seed},
};
use bootstrap::Login;
use ed25519_dalek::SigningKey;
use maintenance::Session;
use netgo_domain::{crypto, *};
pub use request::{ClientRequest, ConnectOptions, ProfileInput};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{path::PathBuf, sync::Arc, time::Duration};
use tokio::{
    sync::{Mutex, watch},
    task::JoinHandle,
};

pub use profiles::ProfileSummary;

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
    /// Non-secret identity digest, only for sessions with a saved login.
    pub host_binding: String,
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
            host_binding: String::new(),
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
        self.host_binding.clear();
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
    task: JoinHandle<Result<()>>,
}
pub struct Client {
    root: PathBuf,
    vault: Arc<dyn Vault>,
    factory: Arc<dyn TunFactory>,
    operation: Mutex<()>,
    owner: Mutex<Option<Owner>>,
    // Keep the live device and only its unfinished OS changes after a failed
    // close. The next disconnect/connect retries before starting another TUN.
    cleanup: Arc<Mutex<Option<Network>>>,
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
            cleanup: Arc::new(Mutex::new(None)),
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
    async fn stop_owner(&self) -> Result<()> {
        let mut slot = self.owner.lock().await;
        // A previously failed worker has already reported its error through
        // status. Reap it and allow this request to retry cleanup once.
        let mut retry_finished = slot.as_ref().is_some_and(|owner| owner.task.is_finished());
        loop {
            if slot.is_none() && self.cleanup.lock().await.is_some() {
                let cleanup = self.cleanup.clone();
                let (stop, _) = watch::channel(true);
                // Retry in an owned task too: abandoning this SDK request must
                // not cancel OS cleanup after it has removed some routes.
                let task = crate::runtime().spawn(async move {
                    let mut cleanup = cleanup.lock().await;
                    if let Some(network) = cleanup.as_mut() {
                        network.stop().await?;
                        cleanup.take();
                    }
                    Ok(())
                });
                *slot = Some(Owner { stop, task });
            }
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
            if retry_finished && self.cleanup.lock().await.is_some() {
                retry_finished = false;
                continue;
            }
            return joined.map_err(|_| Error::Unavailable("engine_cleanup_failed"))?;
        }
    }
    async fn stop_network(&self, mut network: Network) -> Result<()> {
        let result = network.stop().await;
        if result.is_err() {
            *self.cleanup.lock().await = Some(network);
        }
        result
    }
    /// Drop login-session state on OS logoff or user switching. A previously
    /// requested disconnect remains a stop marker for automatic sharing.
    #[cfg(windows)]
    pub(crate) async fn end_login_session(&self) -> Result<()> {
        let was_active = !matches!(
            self.status.borrow().state.as_str(),
            "disconnecting" | "disconnected" | "failed"
        );
        self.cancel();
        self.disconnect().await?;
        self.status.send_modify(|status| {
            status.user_name.clear();
            status.internet = false;
            if was_active {
                status.site_id.clear();
                status.error.clear();
            }
        });
        Ok(())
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
        // A timed-out retry can still own this lock. Reporting its pending
        // cleanup must not wait beyond the owner's shutdown deadline.
        let cleanup_failed = self
            .cleanup
            .try_lock()
            .map(|cleanup| cleanup.is_some())
            .unwrap_or(true);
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
            status.error = if cleanup_failed {
                "engine_cleanup_failed".into()
            } else {
                result
                    .as_ref()
                    .err()
                    .map(ToString::to_string)
                    .unwrap_or_default()
            };
            status.clear_session();
        });
        result
    }
    async fn connect(
        self: &Arc<Self>,
        site: &str,
        login: Option<Login>,
        binding: Option<&str>,
    ) -> Result<()> {
        let cancellation = self
            .cancellations
            .load(std::sync::atomic::Ordering::Acquire);
        let _operation = self.operation.lock().await;
        let profile = self.load_profile(site)?;
        let login = match login {
            Some(login) => login,
            None => Login::restore(self.vault.as_ref(), &profile)?,
        };
        if let Some(binding) = binding {
            use crate::remote::recovery::{SiteResume, SiteStep};
            login.check_binding(binding)?;
            match SiteResume::step(site, binding, &self.status()) {
                SiteStep::Login => {}
                SiteStep::Ready => return Ok(()),
                SiteStep::Wait => return Err(Error::Conflict),
                SiteStep::Stop(reason) => return Err(Error::Invalid(reason)),
            }
        }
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
            let cleanup_failed = this.cleanup.lock().await.is_some();
            this.status.send_modify(|status| {
                if status.generation != generation {
                    return;
                }
                let failed = result.is_err() && (!*cancelled.borrow() || cleanup_failed);
                status.state = if failed { "failed" } else { "disconnected" }.into();
                status.error = if cleanup_failed {
                    "engine_cleanup_failed".into()
                } else {
                    result
                        .as_ref()
                        .err()
                        .filter(|_| failed)
                        .map(|e| e.to_string())
                        .unwrap_or_default()
                };
                status.clear_session();
            });
            if cleanup_failed { result } else { Ok(()) }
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
        generation: Option<u64>,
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
            || generation.is_some_and(|expected| expected != connection.generation)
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
    pub async fn remote_context(&self, site: &str, generation: Option<u64>) -> Result<Value> {
        let (connection, lease) = self
            .remote_snapshot(site, generation, false, Lease::clone)
            .await?;
        Ok(json!({
            "site_id":site,"user_id":connection.user,"device_id":connection.device,
            "public_key":crypto::encode(connection.key.verifying_key().as_bytes()),
            "generation":connection.generation,"lease":lease
        }))
    }
    pub async fn remote_command(
        &self,
        site: &str,
        generation: Option<u64>,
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
            ("POST", "/netgo/v5/remote/sessions") | ("PUT", "/netgo/v5/remote/host")
        );
        let (connection, _) = self
            .remote_snapshot(site, generation, starting, |_| ())
            .await?;
        let mut stop = connection.stop.clone();
        tokio::select! {_=stop.changed()=>Err(Error::Cancelled),result=connection.transport.call(method,path,body,idempotency)=>result}
    }
    pub async fn sign_possession(
        &self,
        site: &str,
        generation: Option<u64>,
        message: &[u8],
    ) -> Result<Vec<u8>> {
        if message.len() != 123 || !message.starts_with(b"NetGo remote possession v1\0") {
            return Err(Error::Invalid("remote_invalid_proof"));
        }
        let (connection, _) = self
            .remote_snapshot(site, generation, false, |_| ())
            .await?;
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
    async fn network_changed(&self, available: bool, generation: Option<u64>) {
        let connection = self.connection.lock().await.clone();
        if let Some(connection) = connection {
            if *connection.stop.borrow() || generation.is_some_and(|id| id != connection.generation)
            {
                return;
            }
            self.update(
                connection.generation,
                "recovering",
                if available { "" } else { "network_unavailable" },
            );
            connection.transport.reset().await;
            // A reset may yield while a new lease replaces the previous one.
            let active = self.connection.lock().await;
            if active
                .as_ref()
                .is_some_and(|current| Arc::ptr_eq(current, &connection))
                && !*connection.stop.borrow()
            {
                let _ = self.path_changes.send(available);
            }
        }
    }
    pub async fn execute(self: &Arc<Self>, request: Value) -> Result<Value> {
        self.execute_request(ClientRequest::parse(request)?).await
    }
    pub async fn execute_request(self: &Arc<Self>, request: ClientRequest) -> Result<Value> {
        match request {
            ClientRequest::Status => Ok(serde_json::to_value(self.status())?),
            ClientRequest::Profiles => Ok(serde_json::to_value(self.profiles()?)?),
            ClientRequest::Import { profile, trusted } => {
                self.import(profile.into_profile()?, trusted).await?;
                Ok(json!({"imported":true}))
            }
            ClientRequest::Connect { site, options } => {
                self.connect(&site, Some(options.into()), None).await?;
                Ok(serde_json::to_value(self.status())?)
            }
            ClientRequest::Restore { site } => {
                self.connect(&site, None, None).await?;
                Ok(serde_json::to_value(self.status())?)
            }
            ClientRequest::RestoreSharing { site, binding } => {
                self.connect(&site, None, Some(&binding)).await?;
                Ok(serde_json::to_value(self.status())?)
            }
            ClientRequest::Disconnect => {
                self.disconnect().await?;
                Ok(serde_json::to_value(self.status())?)
            }
            ClientRequest::Forget { site } => {
                let _operation = self.operation.lock().await;
                let status = self.status();
                if status.site_id == site
                    && !matches!(status.state.as_str(), "disconnected" | "failed")
                {
                    return Err(Error::Invalid("disconnect_before_forget"));
                }
                if !valid_id(&site) {
                    return Err(Error::Invalid("invalid_profile"));
                }
                // A non-empty tombstone also works with native vaults that reject empty values.
                self.vault.write(&format!("remember:{site}"), b"null")?;
                Ok(json!({"forgotten":true}))
            }

            ClientRequest::RemoteInventory {
                site,
                lease,
                after,
                search,
            } => {
                let path = netgo_domain::RemoteHostPage::request_path(&after, &search)?;
                let (current, matches) = self
                    .remote_snapshot(&site, None, true, |live| live.id == lease)
                    .await?;
                if !matches {
                    return Err(Error::Unavailable("remote_site_disconnected"));
                }
                let generation = Some(current.generation);
                let data = self
                    .remote_command(&site, generation, "GET", &path, None, "")
                    .await?;
                self.remote_snapshot(&site, generation, true, |_| ())
                    .await?;
                Ok(serde_json::to_value(
                    netgo_domain::RemoteHostPage::checked(data, &after)?,
                )?)
            }
            ClientRequest::RemoteContext { site, generation } => {
                self.remote_context(&site, generation).await
            }
            ClientRequest::RemoteCommand {
                site,
                generation,
                method,
                path,
                body,
                idempotency,
            } => {
                self.remote_command(&site, generation, &method, &path, body, &idempotency)
                    .await
            }
            ClientRequest::SignPossession {
                site,
                generation,
                message,
            } => Ok(
                json!({"signature":crypto::encode(&self.sign_possession(&site,generation,&crypto::decode(&message)?).await?)}),
            ),
            ClientRequest::NetworkChanged {
                available,
                generation,
            } => {
                self.network_changed(available, generation).await;
                Ok(json!({"notified":true}))
            }
        }
    }
}

#[cfg(test)]
fn cleanup_test_client() -> Arc<Client> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../.cache/tests/backend-cleanup/connection")
        .join(crypto::id());
    let vault = Arc::new(crate::vault::NativeVault::new(root.clone()));
    Client::new(root, vault, Arc::new(crate::network::NativeTun)).unwrap()
}

#[tokio::test]
#[cfg(windows)]
async fn changing_login_sessions_preserves_explicit_disconnects_only() {
    let client = cleanup_test_client();
    for (state, expected) in [
        ("connected", ""),
        ("disconnecting", "home"),
        ("disconnected", "home"),
    ] {
        client.status.send_modify(|s| {
            s.state = state.into();
            s.site_id = "home".into();
            s.user_name = "fixture".into();
        });
        client.end_login_session().await.unwrap();
        let status = client.status();
        assert_eq!(status.state, "disconnected");
        assert!(status.user_name.is_empty());
        assert_eq!(status.site_id, expected);
    }
}

#[tokio::test]
async fn abandoned_disconnect_retains_the_worker_until_joined() {
    use tokio::sync::oneshot;
    let client = cleanup_test_client();
    client.cancel();
    assert_eq!(client.status().state, "disconnected");
    let (stop, mut stopped) = watch::channel(false);
    let (release, wait) = oneshot::channel();
    let (observed, cancelled) = oneshot::channel();
    let task = tokio::spawn(async move {
        stopped.changed().await.unwrap();
        observed.send(()).unwrap();
        wait.await.unwrap();
        Ok(())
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

#[tokio::test]
async fn disconnect_reports_the_workers_cleanup_failure() {
    let client = cleanup_test_client();
    let (stop, _) = watch::channel(false);
    let task = tokio::spawn(async { Err(Error::Platform("DNS cleanup failed".into())) });
    *client.owner.lock().await = Some(Owner { stop, task });
    client.status.send_modify(|s| s.state = "connected".into());
    client.cancel();
    let error = client.disconnect().await.unwrap_err();
    assert!(matches!(error, Error::Platform(ref detail) if detail.contains("DNS cleanup failed")));
    assert_eq!(client.status().state, "failed");
    assert_eq!(client.status().error, "platform_failure");
}

#[tokio::test]
async fn disconnect_retains_failed_cleanup_and_retries_it_successfully() {
    let client = cleanup_test_client();
    // The connection worker leaves its failed cleanup resource in the slot.
    // Its next stop has no native operations left and succeeds without a TUN.
    *client.cleanup.lock().await = Some(Network::prepare([4; 32]).await.unwrap());
    let (stop, mut stopped) = watch::channel(false);
    let task = tokio::spawn(async move {
        stopped.changed().await.unwrap();
        Err(Error::Platform("DNS cleanup failed".into()))
    });
    *client.owner.lock().await = Some(Owner { stop, task });
    assert!(client.disconnect().await.is_err());
    assert_eq!(client.status().state, "failed");
    assert_eq!(client.status().error, "engine_cleanup_failed");
    assert!(client.cleanup.lock().await.is_some());
    client.disconnect().await.unwrap();
    assert!(client.cleanup.lock().await.is_none());
    assert!(client.owner.lock().await.is_none());
    assert_eq!(client.status().state, "disconnected");
}

#[tokio::test]
async fn disconnect_retries_cleanup_from_an_already_failed_owner() {
    let client = cleanup_test_client();
    *client.cleanup.lock().await = Some(Network::prepare([5; 32]).await.unwrap());
    let (stop, _) = watch::channel(false);
    let task = tokio::spawn(async { Err(Error::Platform("DNS cleanup failed".into())) });
    while !task.is_finished() {
        tokio::task::yield_now().await;
    }
    *client.owner.lock().await = Some(Owner { stop, task });
    client.status.send_modify(|status| {
        status.state = "failed".into();
        status.error = "engine_cleanup_failed".into();
    });
    client.disconnect().await.unwrap();
    assert!(client.cleanup.lock().await.is_none());
    assert!(client.owner.lock().await.is_none());
    assert_eq!(client.status().state, "disconnected");
    assert!(client.status().error.is_empty());
}
