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
    binding: String,
}

impl Drop for Login {
    fn drop(&mut self) {
        self.password.zeroize();
    }
}

impl From<ConnectOptions> for Login {
    fn from(mut options: ConnectOptions) -> Self {
        Self {
            alias: std::mem::take(&mut options.alias),
            password: std::mem::take(&mut options.password),
            internet: options.internet,
            replace: options.replace,
            remember: options.remember,
            trust: String::new(),
            binding: String::new(),
        }
    }
}

fn profile_trust(profile: &Profile) -> String {
    crypto::hash(format!(
        "{}\n{}\n{}",
        profile.id, profile.origin, profile.ca
    ))
}

#[test]
fn saved_host_binding_distinguishes_accounts_keys_sites_and_network_policy() {
    let mut profile: Profile =
        serde_json::from_str(include_str!("../../../../tests/contracts/profiles.json")).unwrap();
    let key = SigningKey::from_bytes(&[12; 32]);
    let mut login = Login::from(ConnectOptions::default());
    login.remember = true;
    login
        .bind_host(&profile, "account", "device", &key)
        .unwrap();
    login.remember = false;
    assert!(login.check_binding("").is_err());
    login
        .bind_host(&profile, "account", "device", &key)
        .unwrap();
    assert!(login.bind_host(&profile, "other", "device", &key).is_err());
    assert!(login.bind_host(&profile, "account", "other", &key).is_err());
    assert!(
        login
            .bind_host(
                &profile,
                "account",
                "device",
                &SigningKey::from_bytes(&[13; 32])
            )
            .is_err()
    );
    login.internet = true;
    assert!(
        login
            .bind_host(&profile, "account", "device", &key)
            .is_err()
    );
    login.internet = false;
    profile.ca = "changed".into();
    assert!(
        login
            .bind_host(&profile, "account", "device", &key)
            .is_err()
    );
}

impl Login {
    pub(super) fn check_binding(&self, expected: &str) -> Result<()> {
        if expected.is_empty() || self.binding != expected {
            return Err(Error::Invalid("sharing_identity_changed"));
        }
        Ok(())
    }

    fn bind_host(
        &mut self,
        profile: &Profile,
        user: &str,
        device: &str,
        key: &SigningKey,
    ) -> Result<()> {
        if self.remember || !self.binding.is_empty() {
            let digest = crypto::hash(serde_json::to_vec(&(
                profile_trust(profile),
                user,
                device,
                key.verifying_key().to_bytes(),
                self.internet,
            ))?);
            if self.remember {
                self.binding = digest;
            } else {
                self.check_binding(&digest)?;
            }
        }
        Ok(())
    }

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

    fn save(mut self, vault: &dyn Vault, profile: &Profile) -> Result<String> {
        if self.remember {
            self.trust = profile_trust(profile);
            let data = Zeroizing::new(serde_json::to_vec(&self)?);
            vault.write(&format!("remember:{}", profile.id), &data)?;
        }
        Ok(std::mem::take(&mut self.binding))
    }

    async fn authenticate(
        &self,
        profile: &Profile,
        transport: &Transport,
        network: &Network,
        key: &SigningKey,
    ) -> Result<LoginResponse> {
        let verifier = crypto::id();
        let transaction = transport.call("POST", "/netgo/v5/auth/transactions", Some(json!({
            "site_id":profile.id, "public_key":crypto::encode(key.verifying_key().as_bytes()),
            "wireguard_key":network.public_key(), "challenge":crypto::challenge(&verifier)
        })), "").await?;
        let id = transaction["id"].as_str().ok_or(Error::Protocol)?;
        let nonce = transaction["nonce"].as_str().ok_or(Error::Protocol)?;
        let proof = format!("netgo-native-v1\n{}\n{id}\n{nonce}", profile.id);
        transport.call("POST", &format!("/netgo/v5/auth/transactions/{id}/complete"), Some(json!({
            "Alias":self.alias, "Password":self.password, "Signature":crypto::sign(key,proof.as_bytes())
        })), "").await?;
        let auth = transport.call("POST", &format!("/netgo/v5/auth/transactions/{id}/exchange"), Some(json!({
            "Verifier":verifier, "Signature":crypto::sign(key, format!("{proof}\nexchange\n{verifier}").as_bytes())
        })), "").await?;
        Ok(serde_json::from_value(auth)?)
    }

    pub async fn run(
        mut self,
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
            self.bind_host(&profile, &user.id, &device_id, &key)?;
            transport.credentials(token, key.clone()).await;
            client.update(generation, "configuring", "");
            let endpoints = network.endpoints(transport.stun_address()).await?;
            let peer = transport
                .call(
                    "PUT",
                    "/netgo/v5/peer",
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
                    "/netgo/v5/sessions",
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
            let binding = self.save(client.vault.as_ref(), &profile)?;
            if !client
                .publish(
                    &connection,
                    &session.lease,
                    profile.origin,
                    user.name,
                    binding,
                )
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
        let revoke = format!("/netgo/v5/sessions/{}", session.lease.id);
        let (cleanup, _) = tokio::join!(
            client.stop_network(network),
            transport.call("DELETE", &revoke, None, "")
        );
        transport.close().await;
        match (result, cleanup) {
            (Err(error), Err(cleanup)) => Err(Error::Platform(format!(
                "{error:?}; network cleanup: {cleanup:?}"
            ))),
            (result, cleanup) => result.and(cleanup),
        }
    }
}

impl Client {
    async fn probe(
        profile: &Profile,
        stop: &mut watch::Receiver<bool>,
        factory: Arc<dyn TunFactory>,
    ) -> Result<Arc<Transport>> {
        let dialer = crate::http::Dialer::new(profile, factory)?;
        tokio::select! {
            biased;
            _ = stop.changed() => Err(Error::Cancelled),
            result = tokio::time::timeout(Duration::from_secs(12), dialer.probe()) =>
                result.map_err(|_| Error::Unavailable("control_timeout"))?,
        }
    }

    async fn publish(
        &self,
        connection: &Arc<Connection>,
        lease: &Lease,
        origin: String,
        user_name: String,
        host_binding: String,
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
            status.host_binding = host_binding;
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
