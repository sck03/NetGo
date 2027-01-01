//! A lease remains bound to the connection that acquired it. Only an explicit
//! connect may acquire a new lease after revocation or replacement.
use super::*;

pub(super) struct Session {
    pub lease: Lease,
    refresh: String,
    auth_expires: i64,
    refresh_at: i64,
    internet: bool,
}

fn access_changed(old: &[Resource], new: &[Resource]) -> bool {
    old.len() != new.len() || !old.iter().zip(new).all(|(a, b)| a.same_access(b))
}

// Same schedule as packages/ui/auth-refresh.ts, expressed in server seconds.
fn next_refresh(now: i64, previous: i64, expires: i64) -> i64 {
    let lead = if expires <= previous { 30 } else { 120 };
    expires.min((now + 30).max(expires - lead))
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
            auth_expires: auth_expires.timestamp(),
            refresh_at: auth_expires.timestamp() - 120,
            internet,
        }
    }

    fn decode(&self, value: Value) -> Result<NetworkPlan> {
        let plan: NetworkPlan = serde_json::from_value(value)?;
        if plan.lease.id != self.lease.id || plan.lease.generation != self.lease.generation {
            return Err(Error::Conflict);
        }
        Ok(plan)
    }

    pub async fn plan(&self, transport: &Transport) -> Result<NetworkPlan> {
        self.decode(
            transport
                .call("GET", "/netgo/v4/network/peers", None, "")
                .await?,
        )
    }

    async fn renew(
        &mut self,
        connection: &Connection,
        network: &Network,
        previous: &NetworkPlan,
        probe: bool,
        invalidate: bool,
    ) -> Result<NetworkPlan> {
        let transport = &connection.transport;
        if transport.server_now().timestamp() >= self.refresh_at {
            let fresh = transport
                .call(
                    "POST",
                    "/netgo/v4/auth/refresh",
                    Some(json!({"refresh_token":self.refresh})),
                    "",
                )
                .await?;
            let fresh: LoginResponse = serde_json::from_value(fresh)?;
            if fresh.device_id != connection.device || fresh.user.id != connection.user {
                return Err(Error::Protocol);
            }
            self.refresh = fresh.refresh_token;
            let now = transport.server_now().timestamp();
            let expires = fresh.expires_at.timestamp();
            if expires <= now {
                return Err(Error::Unauthorized);
            }
            self.refresh_at = next_refresh(now, self.auth_expires, expires);
            self.auth_expires = expires;
            transport
                .credentials(fresh.token, connection.key.clone())
                .await;
        }

        let endpoints = if probe {
            Some(network.endpoints(transport.stun_address()).await?)
        } else {
            None
        };
        let renew_relay = previous.relay_ticket.as_ref().is_none_or(|t| {
            t.claims.expires_ms <= transport.server_now().timestamp_millis() + 12_000
        });
        let request = LeaseRenewal {
            generation: self.lease.generation,
            endpoints,
            topology_id: if invalidate {
                String::new()
            } else {
                previous.topology_id.clone()
            },
            renew_relay,
        };
        let response = transport
            .call(
                "POST",
                &format!("/netgo/v4/sessions/{}/renew", self.lease.id),
                Some(serde_json::to_value(request)?),
                "",
            )
            .await?;
        self.decode(response)
    }

    pub async fn maintain(
        &mut self,
        client: &Client,
        connection: &Connection,
        network: &mut Network,
        mut previous: NetworkPlan,
        stop: &mut watch::Receiver<bool>,
        mut changes: watch::Receiver<bool>,
    ) -> Result<()> {
        let mut online = true;
        let mut renewal = ticker(5000);
        let mut sample = ticker(1000);
        let mut last_probe = crate::network::clock::millis();
        let mut health = Health::new(network.traffic_totals());
        let mut recovering = false;
        let mut invalidate = false;
        loop {
            tokio::select! {
                biased;
                _ = stop.changed() => return Ok(()),
                signal = changes.changed() => {
                    if signal.is_err() {return Ok(())}
                    online = *changes.borrow_and_update();
                    if !online {
                        client.update(self.lease.generation, "recovering", "network_unavailable");
                    }
                    invalidate = true;
                    network.invalidate_paths()?;
                    recovering = true;
                }
                _ = renewal.tick() => {}
                _ = sample.tick() => {
                    if self.lease.expires_at<=connection.transport.server_now() {
                        return Err(Error::Unavailable("session_ended"))
                    }
                    if !online { continue }
                    if network.running() {
                        if !recovering {health.sample(client,&self.lease,network);}
                        continue;
                    }
                    client.update(self.lease.generation,"recovering","network_worker_stopped");
                    recovering = true;
                }
            }
            if !online {
                continue;
            }
            if self.lease.expires_at <= connection.transport.server_now() {
                return Err(Error::Unavailable("session_ended"));
            }
            if invalidate {
                // Preserve the lease. A temporary DNS outage can still leave
                // the last known address usable, so try renewal either way.
                tokio::select! {
                    biased;
                    _ = stop.changed() => return Ok(()),
                    _ = connection.transport.reselect() => {}
                }
            }
            let probe = invalidate
                || !network.running()
                || crate::network::clock::millis().saturating_sub(last_probe) >= 60_000;
            let result = tokio::select! {
                biased;
                _ = stop.changed() => return Ok(()),
                result = self.renew(connection,network,&previous,probe,invalidate || !network.running())=>result,
            };
            let mut plan = match result {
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
                    invalidate |= matches!(
                        error,
                        Error::Transport(_)
                            | Error::Unavailable("control_timeout")
                            | Error::Platform(_)
                    );
                    recovering = true;
                    client.update(self.lease.generation, "recovering", &error.to_string());
                    continue;
                }
            };
            if *stop.borrow() {
                return Ok(());
            }
            if probe {
                last_probe = crate::network::clock::millis();
            }
            if plan.topology.is_none() && previous.topology_id != plan.topology_id {
                return Err(Error::Protocol);
            }
            let restart = !network.running()
                || plan.lease.ip != self.lease.ip
                || access_changed(&plan.lease.resources, &self.lease.resources)
                || network.routes_changed(
                    &plan,
                    connection.transport.address().ip(),
                    self.internet,
                )?;
            if restart {
                client.update(self.lease.generation, "configuring", "");
                network.stop().await?;
                if *stop.borrow() {
                    return Ok(());
                }
                if plan.topology.is_none() {
                    plan.topology = previous.topology.take();
                }
                if plan.relay_ticket.is_none() {
                    plan.relay_ticket = previous.relay_ticket.take();
                }
                network
                    .start(
                        &plan,
                        connection.transport.address().ip(),
                        self.internet,
                        client.factory.clone(),
                    )
                    .await?;
                health = Health::new(network.traffic_totals());
            } else {
                network.update(&plan)?;
                if plan.topology.is_none() {
                    plan.topology = previous.topology.take();
                    if plan.relay_ticket.is_none() {
                        plan.relay_ticket = previous.relay_ticket.take();
                    }
                }
            }
            self.lease = plan.lease.clone();
            previous = plan;
            client.status.send_modify(|status| {
                if status.generation == self.lease.generation && status.state != "disconnecting" {
                    status.lease = Some(self.lease.clone());
                    status.control_candidate = connection.transport.address().to_string();
                }
            });
            invalidate = false;
            recovering = false;
            if !changes.has_changed().unwrap_or(true) {
                health.sample(client, &self.lease, network);
            }
        }
    }
}

fn ticker(ms: u64) -> tokio::time::Interval {
    let interval = Duration::from_millis(ms);
    let mut ticker = tokio::time::interval_at(tokio::time::Instant::now() + interval, interval);
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    ticker
}

struct Health {
    started: u64,
    sampled: u64,
    counters: (u64, u64),
    connected: bool,
}
impl Health {
    fn new(counters: (u64, u64)) -> Self {
        let tick = crate::network::clock::millis();
        Self {
            started: tick,
            sampled: tick,
            counters,
            connected: false,
        }
    }
    fn state(&mut self, peers: &[crate::network::PeerHealth], tick: u64) -> &'static str {
        if peers.iter().any(|p| p.gateway && p.reachable) {
            self.connected = true;
            if peers
                .iter()
                .any(|p| !p.gateway && !p.reachable && p.path != "gateway")
            {
                "degraded"
            } else {
                "connected"
            }
        } else if self.connected || tick.saturating_sub(self.started) > 15_000 {
            "recovering"
        } else {
            "negotiating"
        }
    }
    fn sample(&mut self, client: &Client, lease: &Lease, network: &Network) {
        let stats = network.stats();
        let tick = crate::network::clock::millis();
        let state = self.state(&stats.peers, tick);
        let elapsed = tick.saturating_sub(self.sampled).max(1);
        let path = stats
            .peers
            .iter()
            .find(|p| p.gateway && p.reachable)
            .map(|p| p.path.clone())
            .unwrap_or_default();
        self.sampled = tick;
        client.status.send_modify(|status| {
            if status.generation != lease.generation || status.state == "disconnecting" {
                return;
            }
            let data = &mut status.data;
            data.rx = stats
                .rx
                .saturating_sub(self.counters.0)
                .saturating_mul(1000)
                / elapsed;
            data.tx = stats
                .tx
                .saturating_sub(self.counters.1)
                .saturating_mul(1000)
                / elapsed;
            self.counters = (stats.rx, stats.tx);
            data.total_rx = stats.rx;
            data.total_tx = stats.tx;
            data.stats_stale = path.is_empty();
            data.path.clone_from(&path);
            data.state = state.into();
            data.ip.clone_from(&lease.ip);
            data.peers = stats.peers;
            status.path = path;
            status.state = state.into();
            status.error = if state == "recovering" {
                "network_path_unavailable".into()
            } else {
                String::new()
            };
        });
    }
}

#[test]
fn connection_contract() {
    let contract: Value =
        serde_json::from_str(include_str!("../../../../tests/contracts/connection.json")).unwrap();
    for case in contract["refresh"].as_array().unwrap() {
        let seconds = |key: &str| case[key].as_i64().unwrap();
        assert_eq!(
            next_refresh(seconds("now"), seconds("previous"), seconds("expires")),
            seconds("next"),
            "{case}"
        );
    }
    let mut status = Status {
        lease: Some(Lease {
            id: "session".into(),
            user_id: "u".into(),
            device_id: "d".into(),
            peer_id: "p".into(),
            ip: "100.96.0.2".into(),
            generation: 1,
            expires_at: now(),
            resources: Vec::new(),
        }),
        ..Default::default()
    };
    for case in contract["states"].as_array().unwrap() {
        status.state = case["state"].as_str().unwrap().into();
        status.remote_flags();
        assert_eq!(
            status.remote_active,
            case["active"].as_bool().unwrap(),
            "{case}"
        );
        assert_eq!(
            status.remote_ready,
            case["ready"].as_bool().unwrap(),
            "{case}"
        );
    }
}

#[test]
fn gateway_handshake_determines_connectivity() {
    let mut health = Health::new((0, 0));
    let at = health.started;
    let mut peer = crate::network::PeerHealth {
        id: "gateway".into(),
        ip: "100.96.0.1".into(),
        gateway: true,
        path: String::new(),
        last_rx_ms: None,
        handshake_age_ms: None,
        latency_ms: None,
        reachable: false,
    };
    assert_eq!(health.state(&[], at), "negotiating");
    assert_eq!(
        health.state(std::slice::from_ref(&peer), at + 16_000),
        "recovering"
    );
    peer.reachable = true;
    assert_eq!(
        health.state(std::slice::from_ref(&peer), at + 17_000),
        "connected"
    );
    let mut down = peer.clone();
    down.gateway = false;
    down.reachable = false;
    assert_eq!(health.state(&[peer, down], at + 18_000), "degraded");
    assert_eq!(health.state(&[], at + 19_000), "recovering");
}
