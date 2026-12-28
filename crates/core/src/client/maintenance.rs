//! A lease remains bound to the connection that acquired it. Only an explicit
//! connect may acquire a new lease after revocation or replacement.
use super::*;

pub(super) struct Session {
    pub lease: Lease,
    refresh: String,
    auth_expires: chrono::DateTime<chrono::Utc>,
    internet: bool,
}

fn access_changed(old: &[Resource], new: &[Resource]) -> bool {
    old.len() != new.len() || !old.iter().zip(new).all(|(a, b)| a.same_access(b))
}

impl Session {
    pub fn new(
        lease: Lease,
        refresh: String,
        auth_expires: chrono::DateTime<chrono::Utc>,
        internet: bool,
    ) -> Self {
        Self {
            lease,
            refresh,
            auth_expires,
            internet,
        }
    }

    pub async fn plan(&self, transport: &Transport) -> Result<Value> {
        let mut plan = transport
            .call("GET", "/netgo/v3/network/peers", None, "")
            .await?;
        if plan["lease"]["id"].as_str() != Some(self.lease.id.as_str()) {
            return Err(Error::Conflict);
        }
        plan["control_ip"] = transport.address().ip().to_string().into();
        if plan["relays"].as_array().is_some_and(|r| !r.is_empty()) {
            plan["relay_ticket"] = transport
                .call("GET", "/netgo/v3/network/relay-ticket", None, "")
                .await?;
        }
        Ok(plan)
    }

    async fn renew(
        &mut self,
        connection: &Connection,
        network: &Network,
    ) -> Result<(Lease, Value)> {
        let transport = &connection.transport;
        if self.auth_expires - transport.server_now() < chrono::Duration::minutes(2) {
            let fresh = transport
                .call(
                    "POST",
                    "/netgo/v3/auth/refresh",
                    Some(json!({"refresh_token":self.refresh})),
                    "",
                )
                .await?;
            self.refresh = fresh["refresh_token"]
                .as_str()
                .ok_or(Error::Protocol)?
                .into();
            self.auth_expires = serde_json::from_value(fresh["expires_at"].clone())?;
            transport
                .credentials(
                    fresh["token"].as_str().ok_or(Error::Protocol)?.into(),
                    connection.key.clone(),
                )
                .await;
        }
        let endpoints = network.endpoints(transport.address().ip()).await?;
        transport
            .call(
                "PUT",
                "/netgo/v3/peer",
                Some(json!({"endpoints":endpoints})),
                "",
            )
            .await?;
        let renewed = transport
            .call(
                "POST",
                &format!("/netgo/v3/sessions/{}/renew", self.lease.id),
                Some(json!({"generation":self.lease.generation})),
                "",
            )
            .await?;
        let renewed: Lease = serde_json::from_value(renewed)?;
        if renewed.id != self.lease.id || renewed.generation != self.lease.generation {
            return Err(Error::Conflict);
        }
        Ok((renewed, self.plan(transport).await?))
    }

    pub async fn maintain(
        &mut self,
        client: &Client,
        network: &mut Network,
        profile: &Profile,
        mut previous: Value,
        stop: &mut watch::Receiver<bool>,
    ) -> Result<()> {
        let Some(connection) = client.connection.lock().await.clone() else {
            return Ok(());
        };
        let interval = Duration::from_secs(5);
        let mut ticker = tokio::time::interval_at(tokio::time::Instant::now() + interval, interval);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                biased;
                _ = stop.changed() => return Ok(()),
                _ = ticker.tick() => {}
            }
            if !network.running() {
                return Err(Error::Unavailable("network_worker_stopped"));
            }
            let result = tokio::select! {
                biased;
                _ = stop.changed() => return Ok(()),
                result = self.renew(&connection, network) => result,
            };
            let (renewed, plan) = match result {
                Ok(v) => v,
                Err(Error::NotFound) => return Err(Error::Unavailable("session_ended")),
                Err(error) => {
                    if matches!(
                        error,
                        Error::Unauthorized | Error::Forbidden | Error::Protocol | Error::Conflict
                    ) || self.lease.expires_at <= connection.transport.server_now()
                    {
                        return Err(error);
                    }
                    client.update(self.lease.generation, "recovering", &error.to_string());
                    continue;
                }
            };
            if renewed.ip != self.lease.ip
                || access_changed(&renewed.resources, &self.lease.resources)
                || (self.internet && plan["dns"] != previous["dns"])
                || plan["overlay_cidr"] != previous["overlay_cidr"]
            {
                // Do not cancel a platform route change halfway through.
                network.stop().await?;
                if *stop.borrow() {
                    return Ok(());
                }
                network
                    .start(
                        profile,
                        &renewed,
                        &plan,
                        self.internet,
                        client.factory.clone(),
                    )
                    .await?;
            } else {
                network.update(&plan).await?;
            }
            self.lease = renewed;
            previous = plan;
            let (rx, tx, path) = network.stats();
            client.status.send_modify(|status| {
                if status.generation != self.lease.generation || *stop.borrow() {
                    return;
                }
                status.data.rx = rx.saturating_sub(status.data.total_rx);
                status.data.tx = tx.saturating_sub(status.data.total_tx);
                status.data.total_rx = rx;
                status.data.total_tx = tx;
                status.data.stats_stale = false;
                status.data.path = path.clone();
                status.path = path;
                status.state = "connected".into();
                status.error.clear();
                status.lease = Some(self.lease.clone());
            });
        }
    }
}
