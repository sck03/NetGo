//! Typed deserialization and routing after the HTTP size and origin checks.
use super::*;
use crate::views::{
    AdminDevicePage, AdminSessionPage, DeleteByToken, DeleteUserRequest, ResourceChoices,
    UserChoices,
};

type Query = std::collections::HashMap<String, String>;
pub(super) struct RequestData {
    pub method: String,
    pub uri: String,
    pub path: String,
    pub query: Query,
    pub headers: axum::http::HeaderMap,
    pub bytes: axum::body::Bytes,
    pub health: bool,
}
impl RequestData {
    pub(super) fn dispatch(self, service: Service) -> Result<Value> {
        let Self {
            method,
            uri,
            path,
            query,
            headers,
            bytes,
            health,
        } = self;
        if health {
            return Ok(
                json!({"protocol":PROTOCOL,"site_id":service.config.site.id,"server_unix":now().timestamp(),"capabilities":["native-auth-v1","device-signature-v1","leases-v1","profile-revision-v1","admin-v1","diagnostics-v1","rust-network-v1"]}),
            );
        }
        let value: Value = if bytes.is_empty() {
            json!({})
        } else {
            serde_json::from_slice(&bytes)?
        };
        let pieces: Vec<&str> = path.split('/').collect();
        match (method.as_str(), pieces.as_slice()) {
            ("POST", ["auth", "transactions"]) => {
                return service.begin(serde_json::from_value::<Begin>(value)?);
            }
            ("POST", ["auth", "transactions", id, "complete"]) => {
                return service.complete(id, serde_json::from_value::<Complete>(value)?);
            }
            ("POST", ["auth", "transactions", id, "exchange"]) => {
                return service.exchange(id, serde_json::from_value::<Exchange>(value)?);
            }
            _ => {}
        }
        let header_value = |key: &str| headers.get(key).and_then(|v| v.to_str().ok()).unwrap_or("");
        let token = header_value("Authorization")
            .strip_prefix("Bearer ")
            .ok_or(Error::Unauthorized)?;
        let admin = pieces.first() == Some(&"admin");
        let request = crate::auth::SignedRequest {
            method: &method,
            uri: &uri,
            token,
            stamp: header_value("X-NetGo-Time"),
            nonce: header_value("X-NetGo-Nonce"),
            signature: header_value("X-NetGo-Signature"),
            bytes: &bytes,
        };
        let principal = service.authenticate(request, admin)?;

        let route = (method.as_str(), pieces.as_slice());
        if admin {
            return admin_request(&service, &principal, route, &query, value);
        }
        if pieces.first() == Some(&"remote") {
            return remote_request(
                &service,
                &principal,
                route,
                &query,
                value,
                header_value("Idempotency-Key"),
            );
        }
        match route {
            ("GET", ["site"]) => Ok(serde_json::to_value(&service.config.site)?),
            ("POST", ["auth", "refresh"]) => {
                service.refresh(&principal, text(&value, "refresh_token"))
            }
            ("PUT", ["peer"]) => Ok(serde_json::to_value(service.register_peer(
                &principal,
                serde_json::from_value(value["endpoints"].clone())?,
            )?)?),
            ("GET", ["network", "peers"]) => {
                Ok(serde_json::to_value(service.network_peers(&principal)?)?)
            }
            ("POST", ["sessions"]) => Ok(serde_json::to_value(service.acquire_lease(
                &principal,
                text(&value, "peer_id"),
                number(&value, "generation"),
                value["replace"].as_bool().unwrap_or(false),
                header_value("Idempotency-Key"),
            )?)?),
            ("POST", ["sessions", id, "renew"]) => Ok(serde_json::to_value(service.renew_lease(
                &principal,
                id,
                serde_json::from_value(value)?,
            )?)?),
            ("DELETE", ["sessions", id]) => service.revoke_lease(&principal, id, false),
            _ => Err(Error::NotFound),
        }
    }
}
type Route<'a> = (&'a str, &'a [&'a str]);
fn admin_request(
    service: &Service,
    principal: &crate::Principal,
    route: Route<'_>,
    query: &Query,
    value: Value,
) -> Result<Value> {
    let after = query.get("after").map(String::as_str).unwrap_or("");
    let host = query.get("host_id").map(String::as_str);
    let search = query.get("q").map_or("", String::as_str).trim();
    if search.chars().count() > 256 || search.chars().any(char::is_control) {
        return Err(Error::Invalid("invalid_request"));
    }
    match route {
        ("GET", ["admin", "state"]) => service.admin_state(
            principal,
            after,
            query.get("section").map(String::as_str).unwrap_or("users"),
            search,
            query.get("status").map_or("", String::as_str),
        ),
        ("GET", ["admin", "impact"]) => service.impact(
            principal,
            query.get("kind").map_or("", String::as_str),
            query.get("id").map_or("", String::as_str),
        ),
        ("POST", ["admin", "users"]) => {
            service.create_user(principal, serde_json::from_value::<NewUser>(value)?)
        }
        ("PUT", ["admin", "users", id]) => {
            service.update_user(principal, id, serde_json::from_value::<UpdateUser>(value)?)
        }
        ("DELETE", ["admin", "users", id]) => {
            let request: DeleteUserRequest = serde_json::from_value(value)?;
            service.delete_user(principal, id, request.edit_revision)
        }
        ("DELETE", ["admin", "devices", id]) => service.delete_device(principal, id),
        ("PUT", ["admin", "resources", id]) => {
            service.save_resource(principal, id, serde_json::from_value(value)?)
        }
        ("DELETE", ["admin", "resources", id]) => {
            let request: DeleteByToken = serde_json::from_value(value)?;
            service.delete_resource(principal, id, &request.edit_token)
        }
        ("DELETE", ["admin", "sessions", id]) => service.revoke_lease(principal, id, true),
        ("POST", ["admin", "reconcile"]) => {
            transaction(service.repository.as_ref(), true, |unit| {
                service.apply_policy(unit)
            })?;
            Ok(json!({"reconciled":true}))
        }
        ("GET", ["admin", "summary"]) => service.summary(principal),
        ("GET", ["admin", "devices"]) => service.admin_page(
            principal,
            Selection::AdminDevices { after },
            |devices, next_after| AdminDevicePage {
                devices,
                next_after,
            },
        ),
        ("GET", ["admin", "sessions"]) => service.admin_page(
            principal,
            Selection::AdminSessions {
                after,
                now_ms: now().timestamp_millis(),
            },
            |sessions, next_after| AdminSessionPage {
                sessions,
                next_after,
            },
        ),
        ("GET", ["admin", "audit"]) => {
            let before = query.get("before").map_or(Ok(0), |value| {
                value
                    .parse::<i64>()
                    .ok()
                    .filter(|n| *n >= 0)
                    .ok_or(Error::Invalid("invalid_request"))
            })?;
            service.audit_page(principal, before)
        }
        ("GET", ["admin", "users", "choices"]) => service.admin_page(
            principal,
            Selection::Catalog {
                kind: Kind::User,
                after,
                search,
                status: "",
            },
            |users, next_after| UserChoices { users, next_after },
        ),
        ("GET", ["admin", "resources", "choices"]) => service.admin_page(
            principal,
            Selection::Catalog {
                kind: Kind::Resource,
                after,
                search,
                status: "",
            },
            |resources, next_after| ResourceChoices {
                resources,
                next_after,
            },
        ),
        ("GET", ["admin", "remote", "inventory"]) => {
            service.inventory_search(principal, after, host, true, search)
        }
        ("GET", ["admin", "remote", "grants"]) => service.grant_page_filter(
            principal,
            after,
            host,
            query.get("user_id").map(String::as_str),
        ),
        ("GET", ["admin", "remote", "sessions"]) => service.live_sessions(
            principal,
            after,
            query.get("scope").map(String::as_str).unwrap_or("all"),
        ),
        ("GET", ["admin", "remote", "history"]) => service.history(
            principal,
            query.get("before").map(String::as_str).unwrap_or(""),
        ),
        ("PUT", ["admin", "remote", "grants"]) => {
            service.save_grant(principal, serde_json::from_value::<GrantInput>(value)?)
        }
        ("DELETE", ["admin", "remote", "grants", id]) => {
            let request: DeleteByToken = serde_json::from_value(value)?;
            service.delete_grant(principal, id, &request.edit_token)
        }
        _ => Err(Error::NotFound),
    }
}
fn remote_request(
    service: &Service,
    principal: &crate::Principal,
    route: Route<'_>,
    query: &Query,
    value: Value,
    idempotency: &str,
) -> Result<Value> {
    let after = query.get("after").map(String::as_str).unwrap_or("");
    let query_text = query.get("q").map(String::as_str).unwrap_or("");

    match route {
        ("GET", ["remote"]) => service.inventory_search(principal, after, None, false, query_text),
        ("PUT", ["remote", "host"]) => {
            service.register_host(principal, serde_json::from_value::<Host>(value)?)
        }
        ("DELETE", ["remote", "host"]) => {
            service.disable_host(principal, text(&value, "id"), text(&value, "boot"))
        }
        ("POST", ["remote", "host", "heartbeat"]) => {
            service.heartbeat_host(principal, text(&value, "id"), text(&value, "boot"))
        }
        ("POST", ["remote", "sessions"]) => authorization_response(service.acquire_remote(
            principal,
            serde_json::from_value::<RemoteRequest>(value)?,
            idempotency,
        )?),
        ("GET", ["remote", "sessions", id]) => {
            authorization_response(service.inspect_remote(principal, id)?)
        }
        ("POST", ["remote", "sessions", id, "renew"]) => authorization_response(
            service.renew_remote(principal, id, number(&value, "sequence"))?,
        ),
        ("POST", ["remote", "sessions", id, "consume"]) => {
            authorization_response(service.consume_remote(
                principal,
                id,
                number(&value, "sequence"),
                text(&value, "boot"),
                serde_json::from_value::<Possession>(value["proof"].clone())?,
            )?)
        }
        ("POST", ["remote", "sessions", id, "activate"]) => authorization_response(
            service.activate_remote(principal, id, serde_json::from_value(value)?)?,
        ),
        ("DELETE", ["remote", "sessions", id]) => {
            service.close_remote(principal, id, text(&value, "reason"))
        }
        _ => Err(Error::NotFound),
    }
}

// Commit hooks (including gateway delivery) can consume part of a short lease.
fn authorization_response(mut auth: Authorization) -> Result<Value> {
    auth.server_unix_ms = now().timestamp_millis();
    Ok(serde_json::to_value(auth)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::{login_type, principal, setup};
    use ed25519_dalek::SigningKey;

    #[test]
    fn admin_projections_match_pages_and_limit_user_fields() {
        let service = setup();
        let auth = login_type(&service, &SigningKey::from_bytes(&[7; 32]), "");
        let client = principal(&service, &auth);
        let peer = service.register_peer(&client, vec![]).unwrap();
        service
            .acquire_lease(&client, &peer.id, 1, false, &crypto::id())
            .unwrap();
        let get = |route: &[&str], query| {
            admin_request(&service, &client, ("GET", route), &query, Value::Null).unwrap()
        };
        let choices = get(&["admin", "users", "choices"], Query::new());
        let user = &choices["users"][0];
        assert_eq!(user.as_object().unwrap().len(), 3);
        assert_eq!(user["alias"], "admin");
        let devices = get(&["admin", "devices"], Query::new());
        let sessions = get(&["admin", "sessions"], Query::new());
        assert_eq!(devices["devices"][0]["id"], client.device.id);
        assert_eq!(sessions["sessions"][0]["device_id"], client.device.id);
        assert_eq!(sessions["next_after"], "");
        transaction(service.repository.as_ref(), true, |unit| {
            for _ in 0..51 {
                Service::audit(unit, "admin", "test", "row")?;
            }
            Ok(())
        })
        .unwrap();
        let first = get(&["admin", "audit"], Query::new());
        let cursor = first["next_before"].as_i64().unwrap();
        assert_eq!(first["events"].as_array().unwrap().len(), 50);
        assert_eq!(first["events"][49]["sequence"], cursor);
        let next = get(
            &["admin", "audit"],
            Query::from([("before".into(), cursor.to_string())]),
        );
        assert_eq!(next["events"][0]["sequence"], cursor - 1);
    }
}
