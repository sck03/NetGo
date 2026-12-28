//! A connection attempt owns its credentials until the lease and TUN are ready.
use super::*;
use zeroize::{Zeroize, Zeroizing};

#[derive(Deserialize, Serialize)]
pub(super) struct Login {
    alias: String,
    password: String,
    #[serde(default)]
    pub internet: bool,
    #[serde(default, skip_serializing)]
    replace: bool,
    #[serde(default, skip_serializing)]
    remember: bool,
    #[serde(default)]
    trust: String,
}

impl Drop for Login {
    fn drop(&mut self) {
        self.password.zeroize();
    }
}

fn profile_trust(profile: &Profile) -> String {
    crypto::hash(format!(
        "{}\n{}\n{}",
        profile.id, profile.origin, profile.ca
    ))
}

impl Login {
    pub fn restore(vault: &dyn Vault, profile: &Profile) -> Result<Self> {
        let bytes = Zeroizing::new(
            vault
                .read(&format!("remember:{}", profile.id))?
                .ok_or(Error::NotFound)?,
        );
        let mut saved = serde_json::from_slice::<Option<Self>>(&bytes)?.ok_or(Error::NotFound)?;
        if saved.trust != profile_trust(profile) {
            return Err(Error::Invalid("unattended_trust_changed"));
        }
        saved.replace = false;
        saved.remember = false;
        Ok(saved)
    }

    fn save(mut self, vault: &dyn Vault, profile: &Profile) -> Result<()> {
        if self.remember {
            self.trust = profile_trust(profile);
            let data = Zeroizing::new(serde_json::to_vec(&self)?);
            vault.write(&format!("remember:{}", profile.id), &data)?;
        }
        Ok(())
    }

    async fn authenticate(
        &self,
        profile: &Profile,
        transport: &Transport,
        network: &Network,
        key: &SigningKey,
    ) -> Result<LoginResponse> {
        let verifier = crypto::id();
        let transaction = transport.call("POST", "/netgo/v3/auth/transactions", Some(json!({
            "site_id":profile.id, "public_key":crypto::encode(key.verifying_key().as_bytes()),
            "wireguard_key":network.public_key(), "challenge":crypto::challenge(&verifier)
        })), "").await?;
        let id = transaction["id"].as_str().ok_or(Error::Protocol)?;
        let nonce = transaction["nonce"].as_str().ok_or(Error::Protocol)?;
        let proof = format!("netgo-native-v1\n{}\n{id}\n{nonce}", profile.id);
        transport.call("POST", &format!("/netgo/v3/auth/transactions/{id}/complete"), Some(json!({
            "Alias":self.alias, "Password":self.password, "Signature":crypto::sign(key,proof.as_bytes())
        })), "").await?;
        let auth = transport.call("POST", &format!("/netgo/v3/auth/transactions/{id}/exchange"), Some(json!({
            "Verifier":verifier, "Signature":crypto::sign(key, format!("{proof}\nexchange\n{verifier}").as_bytes())
        })), "").await?;
        Ok(serde_json::from_value(auth)?)
    }

    pub async fn run(
        self,
        client: &Client,
        generation: u64,
        profile: Profile,
        mut stop: watch::Receiver<bool>,
        changes: watch::Receiver<bool>,
    ) -> Result<()> {
        if *stop.borrow() {
            return Ok(());
        }
        let scope = format!(
            "site:{}:{}",
            profile.id,
            crypto::hash(self.alias.trim().to_lowercase())
        );
        let key = Arc::new(SigningKey::from_bytes(&seed(
            client.vault.as_ref(),
            &scope,
        )?));
        let network_seed = seed(client.vault.as_ref(), &format!("network:{scope}"))?;
        let mut network = Network::prepare(network_seed).await?;
        network.protect(client.factory.as_ref())?;
        let transport = Client::probe(&profile, &mut stop, client.factory.clone()).await?;
        client.update(generation, "authenticating", "");
        let prepare = async {
            let LoginResponse {
                token,
                refresh_token,
                expires_at,
                user,
                device_id,
            } = self
                .authenticate(&profile, &transport, &network, &key)
                .await?;
            transport.credentials(token, key.clone()).await;
            client.update(generation, "configuring", "");
            let endpoints = network.endpoints(transport.address().ip()).await?;
            let peer = transport
                .call(
                    "PUT",
                    "/netgo/v3/peer",
                    Some(json!({"endpoints":endpoints})),
                    "",
                )
                .await?;
            let peer_id = peer["id"].as_str().ok_or(Error::Protocol)?.to_owned();
            Result::Ok((refresh_token, expires_at, user, device_id, peer_id))
        };
        let (refresh_token, expires_at, user, device_id, peer_id) = tokio::select! {
            biased;
            _ = stop.changed() => return Ok(()),
            result = prepare => result?,
        };

        if *stop.borrow() {
            return Ok(());
        }
        // Once this request is sent, wait for its ID even on cancellation so
        // that we can release the lease without waiting for server expiry.
        let lease: Lease = serde_json::from_value(
            transport
                .call(
                    "POST",
                    "/netgo/v3/sessions",
                    Some(json!({"peer_id":peer_id,"generation":generation,"replace":self.replace})),
                    &crypto::id(),
                )
                .await?,
        )?;
        let mut session = Session::new(lease, refresh_token, expires_at, self.internet);
        let connection = Arc::new(Connection {
            generation,
            site: profile.id.clone(),
            user: user.id,
            device: device_id,
            key,
            transport: transport.clone(),
            stop: stop.clone(),
        });

        let result = async {
            if session.lease.generation != generation
                || session.lease.device_id != connection.device
                || session.lease.user_id != connection.user
                || session.lease.peer_id != peer_id
            {
                return Err(Error::Protocol);
            }
            let plan = tokio::select! {
                biased;
                _ = stop.changed() => return Ok(()),
                plan = session.plan(&transport) => plan?,
            };
            network
                .start(
                    &plan,
                    transport.address().ip(),
                    self.internet,
                    client.factory.clone(),
                )
                .await?;
            if *stop.borrow() {
                return Ok(());
            }
            self.save(client.vault.as_ref(), &profile)?;
            if !client
                .publish(&connection, &session.lease, profile.origin, user.name)
                .await
            {
                return Ok(());
            }
            session
                .maintain(client, &connection, &mut network, plan, &mut stop, changes)
                .await
        }
        .await;
        client.connection.lock().await.take();
        let revoke = format!("/netgo/v3/sessions/{}", session.lease.id);
        let (cleanup, _) =
            tokio::join!(network.stop(), transport.call("DELETE", &revoke, None, ""));
        transport.close().await;
        result.and(cleanup)
    }
}

impl Client {
    async fn probe(
        profile: &Profile,
        stop: &mut watch::Receiver<bool>,
        factory: Arc<dyn TunFactory>,
    ) -> Result<Arc<Transport>> {
        let dialer = crate::http::Dialer::new(profile, factory)?;
        let mut jobs = tokio::task::JoinSet::new();
        for candidate in &profile.candidates {
            let candidate = candidate.clone();
            let site = profile.id.clone();
            let dialer = dialer.clone();
            jobs.spawn(async move {
                if candidate.kind == "auxiliary" {
                    tokio::time::sleep(Duration::from_millis(800)).await;
                }
                let addresses = tokio::net::lookup_host(&candidate.address)
                    .await
                    .map_err(|e| Error::Transport(e.to_string()))?;
                for address in addresses {
                    let transport = dialer.at(address);
                    if let Ok(Ok(health)) = tokio::time::timeout(
                        Duration::from_secs(3),
                        transport.call("GET", "/netgo/v3/health", None, ""),
                    )
                    .await
                    {
                        if health["protocol"] != PROTOCOL || health["site_id"] != site {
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
            tokio::select! {
                biased;
                _ = stop.changed() => return Err(Error::Cancelled),
                result = jobs.join_next() => match result {
                    Some(Ok(Ok(transport))) => return Ok(transport),
                    Some(_) => continue,
                    None => return Err(Error::Unavailable("control_unavailable")),
                }
            }
        }
    }

    async fn publish(
        &self,
        connection: &Arc<Connection>,
        lease: &Lease,
        origin: String,
        user_name: String,
    ) -> bool {
        let mut current = self.connection.lock().await;
        self.status.send_if_modified(|status| {
            if status.generation != connection.generation
                || status.state == "disconnecting"
                || *connection.stop.borrow()
            {
                return false;
            }
            status.state = "negotiating".into();
            status.lease = Some(lease.clone());
            status.path.clear();
            status.control = origin;
            status.control_candidate = connection.transport.address().to_string();
            status.user_name = user_name;
            status.data = DataStatus {
                state: "negotiating".into(),
                ip: lease.ip.clone(),
                stats_stale: true,
                ..Default::default()
            };
            *current = Some(connection.clone());
            true
        })
    }
}
