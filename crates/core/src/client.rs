//! One connection owner and generation fence shared by all platform frontends.
use crate::{
    http::Transport,
    network::{Network, TunFactory},
    vault::{Vault, atomic_write, seed},
};
use ed25519_dalek::SigningKey;
use netgo_domain::{crypto, *};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tokio::{
    sync::{Mutex, watch},
    task::JoinHandle,
};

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
    pub fn subscribe(&self) -> watch::Receiver<Status> {
        self.status.subscribe()
    }
    pub fn profiles(&self) -> Result<Vec<Profile>> {
        let mut profiles = Vec::new();
        for file in std::fs::read_dir(self.root.join("profiles"))? {
            let file = file?;
            if file.path().extension().is_some_and(|v| v == "json") {
                let profile: Profile = serde_json::from_slice(&std::fs::read(file.path())?)?;
                profile.validate()?;
                profiles.push(profile);
            }
        }
        profiles.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(profiles)
    }
    pub async fn import(&self, profile: Profile, trusted: bool) -> Result<()> {
        let _operation = self.operation.lock().await;
        profile.validate()?;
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
        atomic_write(&file, &serde_json::to_vec_pretty(&profile)?)?;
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
        let profile: Profile = serde_json::from_slice(&std::fs::read(
            self.root.join("profiles").join(format!("{site}.json")),
        )?)?;
        profile.validate()?;
        let cancellation = self
            .cancellations
            .load(std::sync::atomic::Ordering::Acquire);
        self.stop_owner().await?;
        let generation = self
            .status()
            .generation
            .checked_add(1)
            .ok_or(Error::Conflict)?;
        atomic_write(
            &self.root.join("generation"),
            &serde_json::to_vec(&generation)?,
        )?;
        let (stop, stopped) = watch::channel(false);
        let this = self.clone();
        self.status.send_replace(Status {
            generation,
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
        let mut refresh = auth["refresh_token"].as_str().unwrap_or("").to_owned();
        let mut auth_expires: chrono::DateTime<chrono::Utc> =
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
        let mut plan = transport
            .call("GET", "/netgo/v3/network/peers", None, "")
            .await?;
        plan["control_ip"] = transport.address().ip().to_string().into();
        if plan["relays"].as_array().is_some_and(|r| !r.is_empty()) {
            plan["relay_ticket"] = transport
                .call("GET", "/netgo/v3/network/relay-ticket", None, "")
                .await?;
        }
        if remember {
            self.vault.write(&format!("remember:{}",profile.id),&serde_json::to_vec(&json!({"scope":scope,"password":password.as_str(),"alias":alias,"internet":internet,"trust":profile_trust(&profile)}))?)?;
        }
        network
            .start(&profile, &lease, &plan, internet, self.factory.clone())
            .await?;
        if *stop.borrow() {
            network.stop().await?;
            transport.close().await;
            return Ok(());
        }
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
        drop(password);
        let mut ticker = tokio::time::interval(Duration::from_secs(5));
        let mut latest = lease;
        let mut lease_generation = generation;
        let mut recovery_key = String::new();
        let mut previous_plan = plan;
        let result = loop {
            tokio::select! {_=stop.changed()=>break Ok(()),_=ticker.tick()=>{
                let maintenance=async {
                    let peer=transport.call("PUT","/netgo/v3/peer",Some(json!({"endpoints":network.endpoints(transport.address().ip()).await?})),"").await?;
                    if auth_expires-transport.server_now()<chrono::Duration::minutes(2) {
                        let fresh=transport.call("POST","/netgo/v3/auth/refresh",Some(json!({"refresh_token":refresh})),"").await?;
                        refresh=fresh["refresh_token"].as_str().ok_or(Error::Protocol)?.into();auth_expires=serde_json::from_value(fresh["expires_at"].clone())?;
                        transport.credentials(fresh["token"].as_str().ok_or(Error::Protocol)?.into(),key.clone()).await;
                    }
                    let renewed=transport.call("POST",&format!("/netgo/v3/sessions/{}/renew",latest.id),Some(json!({"generation":lease_generation})),"").await;
                    let renewed:Lease=serde_json::from_value(match renewed{Ok(value)=>{recovery_key.clear();value},Err(Error::NotFound|Error::Forbidden)=>{if recovery_key.is_empty(){lease_generation=lease_generation.checked_add(1).ok_or(Error::Conflict)?;atomic_write(&self.root.join("generation"),&serde_json::to_vec(&lease_generation)?)?;recovery_key=crypto::id();}transport.call("POST","/netgo/v3/sessions",Some(json!({"peer_id":peer["id"],"generation":lease_generation,"replace":false})),&recovery_key).await?},Err(error)=>return Err(error)})?;
                    let mut plan=transport.call("GET","/netgo/v3/network/peers",None,"").await?;plan["control_ip"]=transport.address().ip().to_string().into();if plan["relays"].as_array().is_some_and(|r|!r.is_empty()){plan["relay_ticket"]=transport.call("GET","/netgo/v3/network/relay-ticket",None,"").await?;}
                    if renewed.ip!=latest.ip||renewed.resources!=latest.resources||plan["dns"]!=previous_plan["dns"]||plan["overlay_cidr"]!=previous_plan["overlay_cidr"]{network.stop().await?;network.start(&profile,&renewed,&plan,internet,self.factory.clone()).await?;}else{network.update(&plan).await?;}latest=renewed;previous_plan=plan;
                    let mut status=self.status();if status.generation==generation {let (rx,tx,path)=network.stats();status.data.rx=rx.saturating_sub(status.data.total_rx);status.data.tx=tx.saturating_sub(status.data.total_tx);status.data.total_rx=rx;status.data.total_tx=tx;status.data.stats_stale=false;status.data.path=path.clone();status.path=path;status.state="connected".into();status.error.clear();status.lease=Some(latest.clone());self.status.send_replace(status);}Ok::<(),Error>(())
                };
                tokio::select! {_=stop.changed()=>break Ok(()),result=maintenance=>if let Err(error)=result {
                    if matches!(error,Error::Unauthorized|Error::Forbidden|Error::Protocol) || latest.expires_at<=transport.server_now() {break Err(error);}
                    self.update(generation,"recovering",&error.to_string());
                }}
            }}
        };
        self.connection.lock().await.take();
        let _ = transport
            .call(
                "DELETE",
                &format!("/netgo/v3/sessions/{}", latest.id),
                None,
                "",
            )
            .await;
        let cleanup = network.stop().await;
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
    pub fn root(&self) -> &Path {
        &self.root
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
                let profile: Profile = if request["profile"].is_string() {
                    serde_json::from_str(text("profile"))?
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
        let bytes = zeroize::Zeroizing::new(
            self.vault
                .read(&format!("remember:{site}"))?
                .ok_or(Error::NotFound)?,
        );
        let remembered: Value = serde_json::from_slice(&bytes)?;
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
