//! One connection owner and generation fence shared by all platform frontends.
mod maintenance;
use crate::{
    http::Transport,
    network::{Network, TunFactory},
    vault::{Vault, atomic_write, seed},
};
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
    pub relay: String,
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
struct Connection {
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
            cancellations: std::sync::atomic::AtomicU64::new(0),
        }))
    }
    pub fn status(&self) -> Status {
        let mut status = self.status.borrow().clone();
        status.remote_active = status
            .lease
            .as_ref()
            .is_some_and(|lease| !lease.id.is_empty())
            && ["connected", "recovering", "negotiating"].contains(&status.state.as_str());
        status.remote_ready = status.remote_active && status.state == "connected";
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
            if profile.config_revision < previous.config_revision {
                return Err(Error::Invalid("profile_revision_rollback"));
            }
            if (profile.origin != previous.origin || profile.ca != previous.ca) && !trusted {
                return Err(Error::Invalid("site_trust_changed"));
            }
            if profile.config_revision == previous.config_revision
                && serde_json::to_value(&profile)? != serde_json::to_value(&previous)?
            {
                return Err(Error::Invalid("profile_revision_conflict"));
            }
        }
        atomic_write(&file, &encoded)?;
        self.status
            .send_modify(|status| status.profiles_revision += 1);
        Ok(())
    }
    async fn stop_owner(&self) -> Result<()> {
        self.connection.lock().await.take();
        let owner = self.owner.lock().await.take();
        if let Some(mut owner) = owner {
            let _ = owner.stop.send(true);
            match tokio::time::timeout(Duration::from_secs(25), &mut owner.task).await {
                Ok(Ok(())) => {}
                Ok(Err(_)) => return Err(Error::Unavailable("engine_cleanup_failed")),
                Err(_) => {
                    *self.owner.lock().await = Some(owner);
                    return Err(Error::Unavailable("engine_cleanup_failed"));
                }
            }
        }
        Ok(())
    }
    pub async fn disconnect(&self) -> Result<()> {
        let _operation = self.operation.lock().await;
        let mut status = self.status();
        status.generation = status.generation.checked_add(1).ok_or(Error::Conflict)?;
        status.state = "disconnecting".into();
        self.status.send_replace(status.clone());
        let result = self.stop_owner().await;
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
        status.lease = None;
        self.status.send_replace(status);
        result
    }
    pub async fn connect(
        self: &Arc<Self>,
        site: &str,
        alias: String,
        password: String,
        replace: bool,
        internet: bool,
        remember: bool,
    ) -> Result<()> {
        let _operation = self.operation.lock().await;
        if !valid_id(site) {
            return Err(Error::Invalid("invalid_profile"));
        }
        let profile: Profile = serde_json::from_slice(&std::fs::read(
            self.root.join("profiles").join(format!("{site}.json")),
        )?)?;
        profile.validate()?;
        let cancellation = self
            .cancellations
            .load(std::sync::atomic::Ordering::Acquire);
        self.stop_owner().await?;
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
            internet,
            ..Default::default()
        });
        let task = crate::runtime().spawn(async move {
            let result = this
                .run(
                    generation,
                    profile,
                    alias,
                    zeroize::Zeroizing::new(password),
                    replace,
                    internet,
                    remember,
                    stopped,
                )
                .await;
            if this.status().generation == generation {
                let mut status = this.status();
                status.state = if result.is_ok() {
                    "disconnected"
                } else {
                    "failed"
                }
                .into();
                status.error = result.err().map(|e| e.to_string()).unwrap_or_default();
                status.lease = None;
                this.status.send_replace(status);
            }
        });
        if self
            .cancellations
            .load(std::sync::atomic::Ordering::Acquire)
            != cancellation
        {
            let _ = stop.send(true);
        }
        *self.owner.lock().await = Some(Owner { stop, task });
        Ok(())
    }
    fn update(&self, generation: u64, state: &str, error: &str) {
        if self.status().generation == generation {
            let mut status = self.status();
            status.state = state.into();
            status.error = error.into();
            self.status.send_replace(status);
        }
    }
    async fn probe(
        profile: &Profile,
        stop: &mut watch::Receiver<bool>,
        factory: Arc<dyn TunFactory>,
    ) -> Result<Arc<Transport>> {
        let mut jobs = tokio::task::JoinSet::new();
        for candidate in &profile.candidates {
            let candidate = candidate.clone();
            let profile = profile.clone();
            let factory = factory.clone();
            jobs.spawn(async move {
                if candidate.kind == "auxiliary" {
                    tokio::time::sleep(Duration::from_millis(800)).await;
                }
                let addresses: Vec<_> = tokio::net::lookup_host(&candidate.address)
                    .await
                    .map_err(|e| Error::Transport(e.to_string()))?
                    .collect();
                for address in addresses {
                    let transport = Transport::new(profile.clone(), address)?;
                    let factory = factory.clone();
                    transport.protection(Arc::new(move |fd| factory.protect_socket(fd)));
                    if let Ok(Ok(health)) = tokio::time::timeout(
                        Duration::from_secs(3),
                        transport.call("GET", "/netgo/v3/health", None, ""),
                    )
                    .await
                    {
                        if health["protocol"] != PROTOCOL || health["site_id"] != profile.id {
                            return Err(Error::Protocol);
                        }
                        let seconds = health["server_unix"].as_i64().ok_or(Error::Protocol)?;
                        transport.anchor(seconds);
                        return Ok(transport);
                    }
                }
                Err(Error::Unavailable("control_unavailable"))
            });
        }
        loop {
            tokio::select! {_=stop.changed()=>{jobs.abort_all();return Err(Error::Cancelled);},result=jobs.join_next()=>match result {
                Some(Ok(Ok(transport)))=>{jobs.abort_all();return Ok(transport);},Some(_)=>{},None=>return Err(Error::Unavailable("control_unavailable"))
            }}
        }
    }
    async fn run(
        self: &Arc<Self>,
        generation: u64,
        profile: Profile,
        alias: String,
        password: zeroize::Zeroizing<String>,
        replace: bool,
        internet: bool,
        remember: bool,
        mut stop: watch::Receiver<bool>,
    ) -> Result<()> {
        let scope = format!(
            "site:{}:{}",
            profile.id,
            crypto::hash(alias.trim().to_lowercase())
        );
        let key = Arc::new(SigningKey::from_bytes(&seed(self.vault.as_ref(), &scope)?));
        let network_seed = seed(self.vault.as_ref(), &format!("network:{scope}"))?;
        let mut network = Network::prepare(network_seed).await?;
        network.protect(self.factory.as_ref())?;
        let transport = Self::probe(&profile, &mut stop, self.factory.clone()).await?;
        self.update(generation, "authenticating", "");
        let verifier = crypto::id();
        let public = crypto::encode(key.verifying_key().as_bytes());
        let authentication=transport.call("POST","/netgo/v3/auth/transactions",Some(json!({"site_id":profile.id,"public_key":public,"wireguard_key":network.public_key(),"challenge":crypto::challenge(&verifier)})),"").await?;
        let id = authentication["id"].as_str().ok_or(Error::Protocol)?;
        let nonce = authentication["nonce"].as_str().ok_or(Error::Protocol)?;
        let proof = format!("netgo-native-v1\n{}\n{id}\n{nonce}", profile.id);
        transport.call("POST",&format!("/netgo/v3/auth/transactions/{id}/complete"),Some(json!({"Alias":alias,"Password":password.as_str(),"Signature":crypto::sign(&key,proof.as_bytes())})),"").await?;
        let auth=transport.call("POST",&format!("/netgo/v3/auth/transactions/{id}/exchange"),Some(json!({"Verifier":verifier,"Signature":crypto::sign(&key,format!("{proof}\nexchange\n{verifier}").as_bytes())})),"").await?;
        let token = auth["token"].as_str().ok_or(Error::Protocol)?.to_owned();
        let user: User = serde_json::from_value(auth["user"].clone())?;
        let device = auth["device_id"]
            .as_str()
            .ok_or(Error::Protocol)?
            .to_owned();
        let refresh = auth["refresh_token"].as_str().unwrap_or("").to_owned();
        let auth_expires: chrono::DateTime<chrono::Utc> =
            serde_json::from_value(auth["expires_at"].clone())?;
        transport.credentials(token, key.clone()).await;
        self.update(generation, "connecting", "");
        let endpoints = network.endpoints(transport.address().ip()).await?;
        let peer = transport
            .call(
                "PUT",
                "/netgo/v3/peer",
                Some(json!({"endpoints":endpoints})),
                "",
            )
            .await?;
        let op = crypto::id();
        let lease: Lease = serde_json::from_value(
            transport
                .call(
                    "POST",
                    "/netgo/v3/sessions",
                    Some(json!({"peer_id":peer["id"],"generation":generation,"replace":replace})),
                    &op,
                )
                .await?,
        )?;
        let mut session = Session::new(lease, refresh, auth_expires, internet);
        // Every path after acquisition, including partial startup, returns the lease.
        let result = async {
            if *stop.borrow() { return Ok(()); }
            let plan = session.plan(&transport).await?;
            if *stop.borrow() { return Ok(()); }
            network.start(&profile, &session.lease, &plan, internet, self.factory.clone()).await?;
            if *stop.borrow() { return Ok(()); }
        if remember {
            self.vault.write(&format!("remember:{}",profile.id),&serde_json::to_vec(&json!({"scope":scope,"password":password.as_str(),"alias":alias,"internet":internet,"trust":profile_trust(&profile)}))?)?;
        }
            drop(password);
            let lease = &session.lease;
        *self.connection.lock().await = Some(Arc::new(Connection {
            site: profile.id.clone(),
            user: user.id.clone(),
            device: device.clone(),
            key: key.clone(),
            transport: transport.clone(),
            stop: stop.clone(),
        }));
        let mut status = self.status();
        status.state = "connected".into();
        status.lease = Some(lease.clone());
        status.path = "direct".into();
        status.control = profile.origin.clone();
        status.control_candidate = transport.address().to_string();
        status.user_name = user.name;
        status.data = DataStatus {
            state: "connected".into(),
            path: "direct".into(),
            ip: lease.ip.clone(),
            stats_stale: true,
            ..Default::default()
        };
        self.status.send_replace(status);
            session.maintain(self, &mut network, &profile, plan, &mut stop).await
        }.await;
        self.connection.lock().await.take();
        let revoke = format!("/netgo/v3/sessions/{}", session.lease.id);
        let (cleanup, _) =
            tokio::join!(network.stop(), transport.call("DELETE", &revoke, None, ""));
        transport.close().await;
        result.and(cleanup)
    }
    pub async fn remote_context(&self, site: &str) -> Result<Value> {
        let connection = self
            .connection
            .lock()
            .await
            .clone()
            .ok_or(Error::Unavailable("remote_site_disconnected"))?;
        if connection.site != site || *connection.stop.borrow() {
            return Err(Error::Unavailable("remote_site_disconnected"));
        }
        Ok(
            json!({"site_id":site,"user_id":connection.user,"device_id":connection.device,"public_key":crypto::encode(connection.key.verifying_key().as_bytes()),
            "generation":self.status().generation,"lease":self.status().lease}),
        )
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
        let connection = self
            .connection
            .lock()
            .await
            .clone()
            .ok_or(Error::Unavailable("remote_site_disconnected"))?;
        if connection.site != site || *connection.stop.borrow() {
            return Err(Error::Unavailable("remote_site_disconnected"));
        }
        let mut stop = connection.stop.clone();
        tokio::select! {_=stop.changed()=>Err(Error::Cancelled),result=connection.transport.call(method,path,body,idempotency)=>result}
    }
    pub async fn sign_possession(&self, site: &str, message: &[u8]) -> Result<Vec<u8>> {
        if message.len() != 123 || !message.starts_with(b"NetGo remote possession v1\0") {
            return Err(Error::Invalid("remote_invalid_proof"));
        }
        let connection = self
            .connection
            .lock()
            .await
            .clone()
            .ok_or(Error::Unavailable("remote_site_disconnected"))?;
        if connection.site != site || *connection.stop.borrow() {
            return Err(Error::Unavailable("remote_site_disconnected"));
        }
        crypto::decode(&crypto::sign(&connection.key, message))
    }
    pub fn cancel(&self) {
        self.cancellations
            .fetch_add(1, std::sync::atomic::Ordering::AcqRel);
        if let Ok(owner) = self.owner.try_lock() {
            if let Some(owner) = owner.as_ref() {
                let _ = owner.stop.send(true);
            }
        }
        self.status.send_modify(|status| {
            status.state = "disconnecting".into();
            status.remote_ready = false;
            status.remote_active = false;
        });
    }
    pub async fn network_changed(&self, available: bool) {
        if let Some(connection) = self.connection.lock().await.clone() {
            connection.transport.reset().await;
            let mut status = self.status();
            status.state = "recovering".into();
            status.error = if available { "" } else { "network_unavailable" }.into();
            self.status.send_replace(status);
        }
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
            "connect" => {
                self.connect(
                    text("site"),
                    text("alias").into(),
                    text("password").into(),
                    request["replace"].as_bool().unwrap_or(false),
                    request["internet"].as_bool().unwrap_or(false),
                    request["remember"].as_bool().unwrap_or(false),
                )
                .await?;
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
            "restore" => {
                self.restore(text("site")).await?;
                Ok(serde_json::to_value(self.status())?)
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
    pub async fn restore(self: &Arc<Self>, site: &str) -> Result<()> {
        if !valid_id(site) {
            return Err(Error::Invalid("invalid_profile"));
        }
        let bytes = zeroize::Zeroizing::new(
            self.vault
                .read(&format!("remember:{site}"))?
                .ok_or(Error::NotFound)?,
        );
        let remembered: Value = serde_json::from_slice(&bytes)?;
        if remembered.is_null() {
            return Err(Error::NotFound);
        }
        let profile: Profile = serde_json::from_slice(&std::fs::read(
            self.root.join("profiles").join(format!("{site}.json")),
        )?)?;
        if remembered["trust"] != profile_trust(&profile) {
            return Err(Error::Invalid("unattended_trust_changed"));
        }
        self.connect(
            site,
            remembered["alias"]
                .as_str()
                .ok_or(Error::Invalid("invalid_remembered_login"))?
                .into(),
            remembered["password"]
                .as_str()
                .ok_or(Error::Invalid("invalid_remembered_login"))?
                .into(),
            false,
            remembered["internet"].as_bool().unwrap_or(false),
            true,
        )
        .await
    }
}
fn profile_trust(profile: &Profile) -> String {
    crypto::hash(format!(
        "{}\n{}\n{}",
        profile.id, profile.origin, profile.ca
    ))
}
fn remote_allowed(method: &str, path: &str) -> bool {
    let Some(path) = path.strip_prefix("/netgo/v3/remote") else {
        return false;
    };
    if method == "GET" && (path.is_empty() || path.starts_with('?')) {
        return true;
    }
    if method == "PUT" && path == "/host"
        || method == "POST" && ["/host/heartbeat", "/sessions"].contains(&path)
    {
        return true;
    }
    let Some(path) = path.strip_prefix("/sessions/") else {
        return false;
    };
    let mut pieces = path.split('/');
    let Some(id) = pieces.next() else {
        return false;
    };
    if id.len() != 22
        || !id
            .bytes()
            .all(|v| v.is_ascii_alphanumeric() || b"_-".contains(&v))
    {
        return false;
    }
    match (method, pieces.next(), pieces.next()) {
        ("GET" | "DELETE", None, None) | ("POST", Some("consume" | "renew"), None) => true,
        _ => false,
    }
}
