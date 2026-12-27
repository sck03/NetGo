//! HTTP boundary: protocol/origin checks, signed requests and bounded JSON bodies.
use crate::{
    Service,
    accounts::{NewUser, UpdateUser},
    auth::{Begin, Complete, Exchange},
    remote::{GrantInput, Possession, RemoteRequest},
};
use axum::{
    Router,
    body::{Body, to_bytes},
    extract::{Request, State},
    http::{StatusCode, header},
    response::{IntoResponse, Response},
    routing::any,
};
use netgo_domain::crypto;
use netgo_domain::*;
use netgo_store::{Kind, get, list, transaction};
use serde_json::{Value, json};

pub const ROUTES: &[(&str, &str)] = &[
    ("GET", "health"),
    ("POST", "auth/transactions"),
    ("POST", "auth/transactions/{id}/complete"),
    ("POST", "auth/transactions/{id}/exchange"),
    ("POST", "auth/refresh"),
    ("GET", "site"),
    ("PUT", "peer"),
    ("GET", "peer"),
    ("GET", "network/peers"),
    ("POST", "sessions"),
    ("POST", "sessions/{id}/renew"),
    ("DELETE", "sessions/{id}"),
    ("GET", "admin/state"),
    ("GET", "admin/summary"),
    ("GET", "admin/devices"),
    ("GET", "admin/sessions"),
    ("GET", "admin/audit"),
    ("POST", "admin/reconcile"),
    ("GET", "admin/users/choices"),
    ("GET", "admin/resources/choices"),
    ("POST", "admin/users"),
    ("PUT", "admin/users/{id}"),
    ("DELETE", "admin/users/{id}"),
    ("DELETE", "admin/devices/{id}"),
    ("PUT", "admin/resources/{id}"),
    ("DELETE", "admin/resources/{id}"),
    ("DELETE", "admin/sessions/{id}"),
    ("GET", "remote"),
    ("PUT", "remote/host"),
    ("POST", "remote/host/heartbeat"),
    ("POST", "remote/sessions"),
    ("GET", "remote/sessions/{id}"),
    ("DELETE", "remote/sessions/{id}"),
    ("POST", "remote/sessions/{id}/consume"),
    ("POST", "remote/sessions/{id}/renew"),
    ("GET", "admin/remote/inventory"),
    ("GET", "admin/remote/grants"),
    ("PUT", "admin/remote/grants"),
    ("DELETE", "admin/remote/grants/{id}"),
    ("GET", "admin/remote/history"),
];
pub fn router(service: Service) -> Router {
    Router::new()
        .route("/netgo/v3/{*path}", any(api))
        .fallback(web)
        .with_state(service)
}
fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().unwrap_or("")
}
fn number(value: &Value, key: &str) -> u64 {
    value[key].as_u64().unwrap_or(0)
}
fn response(result: Result<Value>, success: u16) -> Response {
    let (status, value) = match result {
        Ok(value) => (success, value),
        Err(error) => {
            if matches!(
                error,
                Error::Storage(_) | Error::Platform(_) | Error::Transport(_)
            ) {
                tracing::error!(error=?error,"request failed");
            }
            (error.status(), json!({"error":error.to_string()}))
        }
    };
    let mut response = (
        StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
        axum::Json(value),
    )
        .into_response();
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, "no-store".parse().expect("header"));
    response.headers_mut().insert(
        "X-NetGo-Protocol",
        PROTOCOL.to_string().parse().expect("protocol"),
    );
    response
        .headers_mut()
        .insert("X-Content-Type-Options", "nosniff".parse().expect("header"));
    response
        .headers_mut()
        .insert("X-Frame-Options", "DENY".parse().expect("header"));
    if status == 503 || status == 429 {
        response
            .headers_mut()
            .insert(header::RETRY_AFTER, "1".parse().expect("header"));
    }
    response
}
async fn api(State(service): State<Service>, request: Request<Body>) -> Response {
    use std::sync::atomic::Ordering;
    let metrics = service.metrics.clone();
    metrics.requests.fetch_add(1, Ordering::Relaxed);
    let (parts, body) = request.into_parts();
    let method = parts.method.as_str().to_owned();
    let uri = parts.uri.to_string();
    let path = parts
        .uri
        .path()
        .strip_prefix("/netgo/v3/")
        .unwrap_or("")
        .to_owned();
    let query: std::collections::HashMap<String, String> =
        url::form_urlencoded::parse(parts.uri.query().unwrap_or("").as_bytes())
            .into_owned()
            .collect();
    let headers = parts.headers;
    let health = method == "GET" && path == "health";
    if !health
        && (headers.get_all("X-NetGo-Protocol").iter().count() != 1
            || headers
                .get("X-NetGo-Protocol")
                .and_then(|v| v.to_str().ok())
                != Some("3"))
    {
        return response(Err(Error::Protocol), 200);
    }
    if let Some(origin) = headers.get(header::ORIGIN) {
        let origin = origin.to_str().ok().and_then(|v| url::Url::parse(v).ok());
        let expected = url::Url::parse(&service.config.site.origin).ok();
        if headers.get_all(header::ORIGIN).iter().count() != 1
            || origin
                .zip(expected)
                .is_none_or(|(a, b)| a.origin() != b.origin())
        {
            return response(Err(Error::Forbidden), 200);
        }
    }
    let bytes = match to_bytes(body, MAX_REQUEST_BYTES).await {
        Ok(bytes) => bytes,
        Err(_) => {
            return (
                StatusCode::PAYLOAD_TOO_LARGE,
                axum::Json(json!({"error":"request_too_large"})),
            )
                .into_response();
        }
    };
    let success = if method == "POST"
        && (path == "sessions"
            || path == "remote/sessions"
            || path == "auth/transactions"
            || path == "admin/users")
    {
        201
    } else {
        200
    };
    let gate = service.gate.clone();
    metrics.active.fetch_add(1, Ordering::Relaxed);
    let result=tokio::task::spawn_blocking(move || -> Result<Value> {
        if health {return Ok(json!({"protocol":PROTOCOL,"site_id":service.config.site.id,"server_unix":now().timestamp(),"capabilities":["native-auth-v1","device-signature-v1","leases-v1","profile-revision-v1","admin-v1","diagnostics-v1","rust-network-v1"]}));}
        let value: Value=if bytes.is_empty() {json!({})} else {serde_json::from_slice(&bytes)?};
        let pieces:Vec<&str>=path.split('/').collect();
        match (method.as_str(),pieces.as_slice()) {
            ("POST",["auth","transactions"])=>return service.begin(serde_json::from_value::<Begin>(value)?),
            ("POST",["auth","transactions",id,"complete"])=>return service.complete(id,serde_json::from_value::<Complete>(value)?),
            ("POST",["auth","transactions",id,"exchange"])=>return service.exchange(id,serde_json::from_value::<Exchange>(value)?),
            _=>{}
        }
        let header_value=|key:&str|headers.get(key).and_then(|v|v.to_str().ok()).unwrap_or("");
        let token=header_value("Authorization").strip_prefix("Bearer ").ok_or(Error::Unauthorized)?;
        let admin=pieces.first()==Some(&"admin");
        let principal=service.authenticate(&method,&uri,token,header_value("X-NetGo-Time"),header_value("X-NetGo-Nonce"),header_value("X-NetGo-Signature"),&bytes,admin)?;
        let after=query.get("after").map(String::as_str).unwrap_or("");
        let host=query.get("host_id").map(String::as_str);
        match (method.as_str(),pieces.as_slice()) {
            ("GET",["site"])=>Ok(serde_json::to_value(&service.config.site)?),
            ("POST",["auth","refresh"])=>service.refresh(&principal,text(&value,"refresh_token")),
            ("PUT",["peer"])=>Ok(serde_json::to_value(service.register_peer(&principal,serde_json::from_value(value["endpoints"].clone())?)?)?),
            ("GET",["peer"])=>transaction(service.repository.as_ref(),false,|unit|Ok(serde_json::to_value(get::<Peer>(unit,Kind::Peer,&principal.device.peer_id)?)?)),
            ("GET",["network","peers"])=>service.network_peers(&principal),
            ("GET",["network","relay-ticket"])=>transaction(service.repository.as_ref(),false,|unit|{let current=Service::principal(unit,&principal.token_hash,false)?;let lease=Service::active_lease_for_http(unit,&current.device)?;
                let claims=RelayClaims {site_id:service.config.site.id.clone(),device_id:current.device.id,nonce:crypto::id(),issued_ms:now().timestamp_millis(),expires_ms:lease.expires_at.timestamp_millis().min(now().timestamp_millis()+30000)};
                let signature=crypto::sign(&service.signing_key,&serde_json::to_vec(&claims)?);Ok(serde_json::to_value(RelayToken {claims,signature})?)}),
            ("POST",["sessions"])=>Ok(serde_json::to_value(service.acquire_lease(&principal,text(&value,"peer_id"),number(&value,"generation"),value["replace"].as_bool().unwrap_or(false),header_value("Idempotency-Key"))?)?),
            ("POST",["sessions",id,"renew"])=>Ok(serde_json::to_value(service.renew_lease(&principal,id,number(&value,"generation"))?)?),
            ("DELETE",["sessions",id])=>service.revoke_lease(&principal,id,false),
            ("GET",["admin","state"])=>service.admin_state(&principal,after,query.get("section").map(String::as_str).unwrap_or("users")),
            ("POST",["admin","users"])=>service.create_user(&principal,serde_json::from_value::<NewUser>(value)?),
            ("PUT",["admin","users",id])=>service.update_user(&principal,id,serde_json::from_value::<UpdateUser>(value)?),
            ("DELETE",["admin","users",id])=>service.delete_user(&principal,id,number(&value,"edit_revision")),
            ("DELETE",["admin","devices",id])=>service.delete_device(&principal,id),
            ("PUT",["admin","resources",id])=>service.save_resource(&principal,id,serde_json::from_value(value)?),
            ("DELETE",["admin","resources",id])=>service.delete_resource(&principal,id,text(&value,"edit_token")),
            ("DELETE",["admin","sessions",id])=>service.revoke_lease(&principal,id,true),
            ("POST",["admin","reconcile"])=>{transaction(service.repository.as_ref(),true,|unit|service.apply_policy(unit))?;Ok(json!({"reconciled":true}))},
            ("GET",["admin","summary"])=>service.summary(&principal),
            ("GET",["admin","devices"])=>service.admin_devices(&principal,after),
            ("GET",["admin","sessions"])=>service.admin_sessions(&principal,after),
            ("GET",["admin","audit"])=>transaction(service.repository.as_ref(),false,|unit|{Service::principal(unit,&principal.token_hash,true)?;let rows=unit.audit_page(query.get("before").and_then(|v|v.parse().ok()).unwrap_or(0),51)?; let next=if rows.len()>50 {number(&rows[49],"sequence")} else {0};Ok(json!({"events":rows.into_iter().take(50).collect::<Vec<_>>(),"next_before":next}))}),
            ("GET",["admin","users","choices"])=>service.choices(&principal,Kind::User,after,query.get("q").map(String::as_str).unwrap_or("")),
            ("GET",["admin","resources","choices"])=>service.choices(&principal,Kind::Resource,after,query.get("q").map(String::as_str).unwrap_or("")),
            ("GET",["remote"])=>service.inventory(&principal,after,host,false),
            ("GET",["admin","remote","inventory"])=>service.inventory_search(&principal,after,host,true,query.get("q").map(String::as_str).unwrap_or("")),
            ("GET",["admin","remote","grants"])=>service.grant_page_filter(&principal,after,host,query.get("user_id").map(String::as_str)),
            ("GET",["admin","remote","history"])=>service.history(&principal,query.get("before").map(String::as_str).unwrap_or("")),
            ("PUT",["admin","remote","grants"])=>service.save_grant(&principal,serde_json::from_value::<GrantInput>(value)?),
            ("DELETE",["admin","remote","grants",id])=>service.delete_grant(&principal,id,text(&value,"edit_token")),
            ("PUT",["remote","host"])=>service.register_host(&principal,serde_json::from_value::<Host>(value)?),
            ("POST",["remote","host","heartbeat"])=>service.heartbeat_host(&principal,text(&value,"id"),text(&value,"boot")),
            ("POST",["remote","sessions"])=>Ok(serde_json::to_value(service.acquire_remote(&principal,serde_json::from_value::<RemoteRequest>(value)?,header_value("Idempotency-Key"))?)?),
            ("GET",["remote","sessions",id])=>Ok(serde_json::to_value(service.inspect_remote(&principal,id)?)?),
            ("POST",["remote","sessions",id,"renew"])=>Ok(serde_json::to_value(service.renew_remote(&principal,id,number(&value,"sequence"))?)?),
            ("POST",["remote","sessions",id,"consume"])=>Ok(serde_json::to_value(service.consume_remote(&principal,id,number(&value,"sequence"),text(&value,"boot"),serde_json::from_value::<Possession>(value["proof"].clone())?)?)?),
            ("DELETE",["remote","sessions",id])=>service.close_remote(&principal,id),
            _=>Err(Error::NotFound)
        }
    }).await.unwrap_or_else(|error|Err(Error::Storage(error.to_string())));
    metrics.active.fetch_sub(1, Ordering::Relaxed);
    if let Err(error) = &result {
        metrics.errors.fetch_add(1, Ordering::Relaxed);
        if matches!(error, Error::Unauthorized) {
            metrics.failed_auth();
        }
    }
    if matches!(result, Err(Error::Storage(_) | Error::Platform(_))) {
        let _ = gate.fail_closed();
    }
    response(result, success)
}
#[derive(rust_embed::RustEmbed)]
#[folder = "../../apps/ui/dist/"]
struct Web;
async fn web(request: Request<Body>) -> Response {
    if request.method() != axum::http::Method::GET && request.method() != axum::http::Method::HEAD {
        return StatusCode::METHOD_NOT_ALLOWED.into_response();
    }
    let path = request.uri().path().trim_start_matches('/');
    if path.starts_with("netgo/") {
        return response(Err(Error::Protocol), 200);
    }
    let key = if path.is_empty() { "index.html" } else { path };
    let Some(asset) = Web::get(key) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let mime = if key.ends_with(".html") {
        "text/html; charset=utf-8"
    } else if key.ends_with(".js") {
        "text/javascript; charset=utf-8"
    } else if key.ends_with(".css") {
        "text/css; charset=utf-8"
    } else if key.ends_with(".svg") {
        "image/svg+xml"
    } else {
        "application/octet-stream"
    };
    let bytes = if request.method() == axum::http::Method::HEAD {
        Vec::new()
    } else {
        asset.data.into_owned()
    };
    ([(header::CONTENT_TYPE,mime),(header::CONTENT_SECURITY_POLICY,"default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'self'")],bytes).into_response()
}
impl Service {
    fn summary(&self, principal: &crate::Principal) -> Result<Value> {
        let observed = self.gate.status();
        transaction(self.repository.as_ref(), false, |unit| {
            Self::principal(unit, &principal.token_hash, true)?;
            let counts = unit.counts()?;
            let revision = unit.revision(false)?;
            let observed_revision = observed
                .as_ref()
                .ok()
                .and_then(|value| value["revision"].as_u64());
            let healthy = observed_revision == Some(revision);
            let error = observed
                .as_ref()
                .err()
                .map(ToString::to_string)
                .unwrap_or_else(|| {
                    if healthy {
                        String::new()
                    } else {
                        "gateway_revision_pending".into()
                    }
                });
            Ok(
                json!({"counts":counts,"revision":revision,"observed_revision":observed_revision,"last_error":error,"runtime":{
                "generated_at":now(),"sampled_at":now(),"version":VERSION,"site_id":self.config.site.id,"config_revision":self.config.site.config_revision,
                "status":if healthy{"healthy"}else{"degraded"},"checks":[{"name":"storage","status":"ok"},{"name":"gateway","status":if healthy{"ok"}else{"unavailable"}}],"alerts":if healthy{vec![]}else{vec![json!({"code":"gateway_unavailable","severity":"critical","message":error})]},"requests":self.metrics.requests.load(std::sync::atomic::Ordering::Relaxed),"request_errors":self.metrics.errors.load(std::sync::atomic::Ordering::Relaxed),"authentication_failures_last_minute":self.metrics.auth_failures(),
                "uptime_seconds":self.started.elapsed().as_secs(),"active_requests":self.metrics.active.load(std::sync::atomic::Ordering::Relaxed),"host_resources":self.metrics.sample(&self.config.database),
                "counts":counts,"real_network_acceptance":"NOT-RUN"}}),
            )
        })
    }
    fn admin_devices(&self, principal: &crate::Principal, after: &str) -> Result<Value> {
        transaction(self.repository.as_ref(), false, |unit| {
            Self::principal(unit, &principal.token_hash, true)?;
            let rows: Vec<Device> = list(unit, Kind::Device, None, after, 51)?;
            let next = if rows.len() > 50 {
                rows[49].id.clone()
            } else {
                String::new()
            };
            let mut devices = Vec::new();
            for device in rows.into_iter().take(50) {
                let user: User = get(unit, Kind::User, &device.user_id)?;
                devices.push(json!({"id":device.id,"owner":user.alias,"ip":device.ip,"created_at":device.created_at}));
            }
            Ok(json!({"devices":devices,"next_after":next}))
        })
    }
    fn admin_sessions(&self, principal: &crate::Principal, after: &str) -> Result<Value> {
        transaction(self.repository.as_ref(), false, |unit| {
            Self::principal(unit, &principal.token_hash, true)?;
            let rows: Vec<Lease> = list::<Lease>(unit, Kind::Lease, None, after, 100_000)?
                .into_iter()
                .filter(|l| l.expires_at > now())
                .take(51)
                .collect();
            let next = if rows.len() > 50 {
                rows[49].id.clone()
            } else {
                String::new()
            };
            let mut sessions = Vec::new();
            for lease in rows.into_iter().take(50) {
                let user: User = get(unit, Kind::User, &lease.user_id)?;
                sessions.push(json!({"id":lease.id,"device_id":lease.device_id,"owner":user.alias,"ip":lease.ip,"expires_at":lease.expires_at}));
            }
            Ok(json!({"sessions":sessions,"next_after":next}))
        })
    }
    fn choices(
        &self,
        principal: &crate::Principal,
        kind: Kind,
        after: &str,
        q: &str,
    ) -> Result<Value> {
        transaction(self.repository.as_ref(), false, |unit| {
            Self::principal(unit, &principal.token_hash, true)?;
            let rows: Vec<Value> = unit
                .list(kind, None, after, 100_000)?
                .into_iter()
                .filter(|v| {
                    q.is_empty()
                        || format!("{} {}", text(v, "name"), text(v, "alias"))
                            .to_lowercase()
                            .contains(&q.to_lowercase())
                })
                .take(51)
                .collect();
            let next = if rows.len() > 50 {
                text(&rows[49], "id").to_owned()
            } else {
                String::new()
            };
            let key = if matches!(kind, Kind::User) {
                "users"
            } else {
                "resources"
            };
            let values:Vec<_>=rows.into_iter().take(50).map(|v|if matches!(kind,Kind::User) {json!({"id":v["id"],"name":v["name"],"alias":v["alias"]})} else {json!({"id":v["id"],"name":v["name"],"cidr":v["cidr"],"enabled":v["enabled"]})}).collect();
            let mut output = json!({"next_after":next});
            output[key] = values.into();
            Ok(output)
        })
    }
    pub fn network_peers(&self, principal: &crate::Principal) -> Result<Value> {
        transaction(self.repository.as_ref(), false, |unit| {
            let current = Self::principal(unit, &principal.token_hash, false)?;
            Self::active_lease_for_http(unit, &current.device)?;
            let remotes: Vec<RemoteSession> =
                list::<RemoteSession>(unit, Kind::Remote, None, "", 100_000)?
                    .into_iter()
                    .filter(|r| {
                        r.state != "closed"
                            && r.expires_at > now()
                            && (r.controller_id == current.device.id
                                || r.host_id == current.device.id)
                    })
                    .collect();
            let mut routes = Vec::new();
            for remote in &remotes {
                let controller: Device = get(unit, Kind::Device, &remote.controller_id)?;
                let host: Device = get(unit, Kind::Device, &remote.host_id)?;
                let info: Host = get(unit, Kind::Host, &host.id)?;
                routes.push(RemoteRoute {
                    id: remote.id.clone(),
                    controller_ip: controller.ip,
                    host_ip: host.ip,
                    port: info.port,
                });
            }
            let mut peers: Vec<Peer> = list::<Peer>(unit, Kind::Peer, None, "", 100_000)?
                .into_iter()
                .filter(|p| {
                    p.last_seen + chrono::Duration::seconds(15) > now()
                        && (p.device_id == current.device.id
                            || remotes.iter().any(|r| {
                                r.host_id == p.device_id || r.controller_id == p.device_id
                            }))
                })
                .collect();
            peers.push(Peer {
                id: self.config.site.gateway_peer_id.clone(),
                user_id: String::new(),
                device_id: self.config.site.gateway_peer_id.clone(),
                public_key: self.config.site.gateway_key.clone(),
                ip: self.config.site.gateway_ip.clone(),
                endpoints: self.config.site.gateway_candidates.clone(),
                last_seen: now(),
            });
            let lease: Lease = Self::active_lease_for_http(unit, &current.device)?;
            Ok(
                json!({"peers":peers,"lease":lease,"remote_routes":routes,"overlay_cidr":self.config.overlay_cidr,"relays":self.config.site.relays,"server_unix_ms":now().timestamp_millis(),"revision":unit.revision(false)?,"gateway":self.config.site.gateway_ip,"dns":self.config.site.internet_dns,"auxiliaries":self.config.auxiliaries.iter().map(|a|json!({"id":a.id,"relay":a.relay})).collect::<Vec<_>>()}),
            )
        })
    }
    fn active_lease_for_http(unit: &dyn netgo_store::UnitOfWork, device: &Device) -> Result<Lease> {
        list::<Lease>(unit, Kind::Lease, Some(&device.user_id), "", 101)?
            .into_iter()
            .find(|l| l.device_id == device.id && l.expires_at > now())
            .ok_or(Error::Forbidden)
    }
}
