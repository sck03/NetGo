use crate::{Principal, Service};
use argon2::{Argon2, PasswordHash, PasswordHasher, PasswordVerifier};
use chrono::{DateTime, Duration, Utc};
use netgo_domain::{crypto, *};
use netgo_store::{Kind, Selection, UnitOfWork, get, put, select, transaction};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[cfg(test)]
mod tests;

/// The request as received, before decoding its body or normalizing its URI.
#[derive(Clone, Copy)]
pub(crate) struct SignedRequest<'a> {
    pub method: &'a str,
    pub uri: &'a str,
    pub token: &'a str,
    pub stamp: &'a str,
    pub nonce: &'a str,
    pub signature: &'a str,
    pub bytes: &'a [u8],
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Begin {
    #[serde(default)]
    pub client_type: String,
    pub site_id: String,
    pub public_key: String,
    pub wireguard_key: String,
    pub challenge: String,
}
#[derive(Clone, Serialize, Deserialize)]
struct Authentication {
    id: String,
    nonce: String,
    expires_at: DateTime<Utc>,
    begin: Begin,
    completed: bool,
    user_id: String,
    auth_revision: u64,
}

#[derive(Serialize, Deserialize)]
struct RefreshReceipt {
    user_id: String,
    new_hash: String,
    receipt: crypto::Sealed,
    expires_at: DateTime<Utc>,
}

fn signed_principal(
    unit: &dyn UnitOfWork,
    hash: &str,
    refresh: bool,
    admin: bool,
) -> Result<Principal> {
    match Service::principal(unit, hash, admin) {
        Ok(principal) => Ok(principal),
        Err(error) if refresh => {
            let recovery: RefreshReceipt = serde_json::from_value(
                unit.get(Kind::Operation, &format!("refresh:{hash}"))?
                    .ok_or(error)?,
            )?;
            if recovery.expires_at <= now() {
                return Err(Error::Unauthorized);
            }
            let mut principal = Service::principal(unit, &recovery.new_hash, admin)?;
            principal.token_hash = hash.into();
            Ok(principal)
        }
        Err(error) => Err(error),
    }
}
#[derive(Deserialize)]
#[serde(rename_all = "PascalCase", deny_unknown_fields)]
pub struct Complete {
    pub alias: String,
    pub password: String,
    pub signature: String,
}
#[derive(Deserialize)]
#[serde(rename_all = "PascalCase", deny_unknown_fields)]
pub struct Exchange {
    pub verifier: String,
    pub signature: String,
}

pub fn password_hash(password: &str) -> Result<String> {
    Argon2::default()
        .hash_password(password.as_bytes())
        .map(|hash: PasswordHash| hash.to_string())
        .map_err(|_| Error::Invalid("invalid_password"))
}
fn login_response(
    user: &User,
    device: &Device,
    token: &str,
    refresh: &str,
    expires_at: DateTime<Utc>,
) -> Result<Value> {
    Ok(serde_json::to_value(LoginResponse {
        token: token.into(),
        refresh_token: refresh.into(),
        expires_at,
        user: LoginUser {
            id: user.id.clone(),
            name: user.name.clone(),
            role: user.role.clone(),
        },
        device_id: device.id.clone(),
    })?)
}

fn proof(auth: &Authentication) -> String {
    format!(
        "netgo-native-v1\n{}\n{}\n{}",
        auth.begin.site_id, auth.id, auth.nonce
    )
}

const LOGIN_LIMIT_OWNER: &str = "login-limit";
const MAX_LOGIN_LIMITS: u64 = 2048;
const LOGIN_WINDOW_MS: i64 = 60_000;

fn login_attempt(unit: &mut dyn UnitOfWork, alias: &str, at: DateTime<Utc>) -> Result<bool> {
    let id = format!("login-limit:{alias}");
    let saved = unit.get(Kind::Operation, &id)?;
    let mut attempts: Vec<i64> = saved
        .as_ref()
        .map(|value| serde_json::from_value(value["attempts"].clone()))
        .transpose()?
        .unwrap_or_default();
    let now_ms = at.timestamp_millis();
    attempts.retain(|stamp| *stamp > now_ms - LOGIN_WINDOW_MS);
    if attempts.len() >= 5 {
        return Ok(false);
    }
    if saved.is_none() {
        // Expired buckets are reclaimed before admitting a new alias. Existing
        // aliases keep their own budget even when the global bucket cap is full.
        for id in select::<String>(
            unit,
            Selection::ExpiredOperations {
                owner: LOGIN_LIMIT_OWNER,
                now_ms,
            },
        )? {
            unit.delete(Kind::Operation, &id)?;
        }
        if select::<u64>(
            unit,
            Selection::OperationCount {
                owner: LOGIN_LIMIT_OWNER,
                now_ms,
            },
        )?[0]
            >= MAX_LOGIN_LIMITS
        {
            return Ok(false);
        }
    }
    attempts.push(now_ms);
    unit.put(
        Kind::Operation,
        &id,
        &json!({
            "user_id": LOGIN_LIMIT_OWNER,
            "attempts": attempts,
            "expires_at": at + Duration::milliseconds(LOGIN_WINDOW_MS),
        }),
    )?;
    Ok(true)
}

impl Service {
    pub fn begin(&self, begin: Begin) -> Result<Value> {
        if begin.site_id != self.config.site.id
            || !["", "admin"].contains(&begin.client_type.as_str())
        {
            return Err(Error::Forbidden);
        }
        crypto::fixed::<32>(&begin.public_key)?;
        crypto::fixed::<32>(&begin.challenge)?;
        netgo_network::wireguard_key(&begin.wireguard_key)?;
        transaction(self.repository.as_ref(), true, |unit| {
            let now_ms = now().timestamp_millis();
            for id in select::<String>(
                unit,
                Selection::ExpiredOperations {
                    owner: "authentication",
                    now_ms,
                },
            )? {
                unit.delete(Kind::Operation, &id)?;
            }
            if select::<u64>(
                unit,
                Selection::OperationCount {
                    owner: "authentication",
                    now_ms,
                },
            )?[0]
                >= 2048
            {
                return Err(Error::Capacity("authentication_capacity_exceeded"));
            }
            let auth = Authentication {
                id: crypto::id(),
                nonce: format!(
                    "netgo:{}:{}:{}",
                    begin.public_key,
                    begin.wireguard_key,
                    crypto::id()
                ),
                expires_at: now() + Duration::minutes(1),
                begin,
                completed: false,
                user_id: String::new(),
                auth_revision: 0,
            };
            let mut saved = serde_json::to_value(&auth)?;
            saved["user_id"] = "authentication".into();
            unit.put(Kind::Operation, &format!("auth:{}", auth.id), &saved)?;
            Ok(json!({"id":auth.id,"nonce":auth.nonce,"expires_at":auth.expires_at}))
        })
    }
    pub fn complete(&self, id: &str, request: Complete) -> Result<Value> {
        if request.password.len() > 1024 || request.alias.len() > 64 {
            return Err(Error::Unauthorized);
        }
        let (auth, user, password) = transaction(self.repository.as_ref(), true, |unit| {
            let mut auth: Authentication = get(unit, Kind::Operation, &format!("auth:{id}"))?;
            if auth.completed || now() >= auth.expires_at {
                return Err(Error::Unauthorized);
            }
            crypto::verify(
                &auth.begin.public_key,
                proof(&auth).as_bytes(),
                &request.signature,
            )?;
            auth.completed = true;
            let mut value = serde_json::to_value(&auth)?;
            value["user_id"] = "authentication".into();
            unit.put(Kind::Operation, &format!("auth:{id}"), &value)?;
            let alias = request.alias.trim().to_ascii_lowercase();
            if !login_attempt(unit, &alias, now())? {
                return Ok((auth, None, None));
            }
            let user = select::<User>(
                unit,
                Selection::Account {
                    alias: &alias,
                    email: None,
                },
            )?
            .into_iter()
            .find(|user| user.active(now()));
            let password = user
                .as_ref()
                .map(|user| unit.secret(&format!("password:{}", user.id)))
                .transpose()?
                .flatten();
            Ok((auth, user, password))
        })?;
        let user = user.ok_or(Error::Unauthorized)?;
        let password = password.ok_or(Error::Unauthorized)?;
        let password = std::str::from_utf8(&password).map_err(|_| Error::Unauthorized)?;
        let parsed = PasswordHash::new(password).map_err(|_| Error::Unauthorized)?;
        Argon2::default()
            .verify_password(request.password.as_bytes(), &parsed)
            .map_err(|_| Error::Unauthorized)?;
        transaction(self.repository.as_ref(), true, |unit| {
            let current: User = get(unit, Kind::User, &user.id)?;
            if !current.active(now())
                || current.auth_revision != user.auth_revision
                || now() >= auth.expires_at
            {
                return Err(Error::Unauthorized);
            }
            let mut auth = auth;
            auth.user_id = user.id.clone();
            auth.auth_revision = user.auth_revision;
            let mut saved = serde_json::to_value(&auth)?;
            saved["user_id"] = "authentication".into();
            saved["account_id"] = user.id.clone().into();
            unit.put(Kind::Operation, &format!("auth:{id}"), &saved)?;
            unit.delete(
                Kind::Operation,
                &format!("login-limit:{}", user.alias.to_ascii_lowercase()),
            )?;
            Ok(json!({"authorized":true}))
        })
    }
    pub fn exchange(&self, id: &str, request: Exchange) -> Result<Value> {
        transaction(self.repository.as_ref(), true, |unit| {
            let raw = unit
                .get(Kind::Operation, &format!("auth:{id}"))?
                .ok_or(Error::Unauthorized)?;
            let mut auth: Authentication = serde_json::from_value(raw.clone())?;
            auth.user_id = raw["account_id"].as_str().unwrap_or("").into();
            if !auth.completed
                || auth.user_id.is_empty()
                || now() >= auth.expires_at
                || !(43..=128).contains(&request.verifier.len())
                || crypto::challenge(&request.verifier) != auth.begin.challenge
            {
                return Err(Error::Unauthorized);
            }
            crypto::verify(
                &auth.begin.public_key,
                format!("{}\nexchange\n{}", proof(&auth), request.verifier).as_bytes(),
                &request.signature,
            )?;
            let user: User = get(unit, Kind::User, &auth.user_id)?;
            if !user.active(now())
                || user.auth_revision != auth.auth_revision
                || (auth.begin.client_type == "admin" && user.role != "admin")
            {
                return Err(Error::Unauthorized);
            }
            let device_id = crypto::hash(format!(
                "{}:{}:{}",
                self.config.site.id, user.id, auth.begin.public_key
            ));
            let device = match unit.get(Kind::Device, &device_id)? {
                Some(value) => {
                    let device: Device = serde_json::from_value(value)?;
                    if device.wireguard_key != auth.begin.wireguard_key
                        || device.client_type != auth.begin.client_type
                    {
                        return Err(Error::Forbidden);
                    }
                    device
                }
                None => {
                    if auth.begin.client_type != "admin"
                        && select::<u64>(unit, Selection::DeviceCount { owner: &user.id })?[0]
                            >= u64::from(user.max_devices)
                    {
                        return Err(Error::Invalid("device_limit"));
                    }
                    Device {
                        id: device_id.clone(),
                        user_id: user.id.clone(),
                        public_key: auth.begin.public_key,
                        wireguard_key: auth.begin.wireguard_key,
                        client_type: auth.begin.client_type,
                        peer_id: String::new(),
                        ip: String::new(),
                        remote_generation: 0,
                        created_at: now(),
                    }
                }
            };
            put(unit, Kind::Device, &device.id, &device)?;
            let token = crypto::id();
            let refresh_token = crypto::id();
            let expires = if never(user.expires_at) {
                now() + Duration::hours(8)
            } else {
                user.expires_at.min(now() + Duration::hours(8))
            };
            let credential = Credential {
                user_id: user.id.clone(),
                device_id: device.id.clone(),
                expires_at: expires,
                auth_revision: user.auth_revision,
            };
            put(unit, Kind::Credential, &crypto::hash(&token), &credential)?;
            unit.save_secret(
                &format!("refresh:{}", device.id),
                crypto::hash(&refresh_token).as_bytes(),
            )?;
            unit.delete(Kind::Operation, &format!("auth:{id}"))?;
            Self::audit(unit, &user.id, "auth.success", &device.id)?;
            login_response(&user, &device, &token, &refresh_token, expires)
        })
    }
    pub(crate) fn authenticate(
        &self,
        request: SignedRequest<'_>,
        admin: bool,
    ) -> Result<Principal> {
        let SignedRequest {
            method,
            uri,
            token,
            stamp,
            nonce,
            signature,
            bytes,
        } = request;
        let ts: i64 = stamp.parse().map_err(|_| Error::Unauthorized)?;
        if now().timestamp().abs_diff(ts) > 30 || !(32..=128).contains(&nonce.len()) {
            return Err(Error::Unauthorized);
        }
        let hash = crypto::hash(token);
        let refresh = method == "POST" && uri == "/netgo/v4/auth/refresh";
        let verified = transaction(self.repository.as_ref(), false, |unit| {
            signed_principal(unit, &hash, refresh, admin)
        })?;
        // Signature work must not serialize unrelated requests behind SQLite's
        // writer. Revalidate identity and authorization inside the replay fence.
        crypto::verify(
            &verified.device.public_key,
            crypto::request_message(method, uri, stamp, nonce, bytes, token).as_bytes(),
            signature,
        )?;
        transaction(self.repository.as_ref(), true, |unit| {
            let principal = signed_principal(unit, &hash, refresh, admin)?;
            if principal.device.id != verified.device.id
                || principal.device.public_key != verified.device.public_key
                || principal.user.id != verified.user.id
                || now().timestamp().abs_diff(ts) > 30
            {
                return Err(Error::Unauthorized);
            }
            let now_ms = now().timestamp_millis();
            unit.consume_nonce(
                &crypto::hash(format!("api:{}:{nonce}", principal.device.id)),
                now_ms + 61_000,
                now_ms,
            )?;
            Ok(principal)
        })
    }
    pub fn refresh(&self, principal: &Principal, refresh_token: &str) -> Result<Value> {
        transaction(self.repository.as_ref(), true, |unit| {
            if let Some(recovery) = unit.get(
                Kind::Operation,
                &format!("refresh:{}", principal.token_hash),
            )? {
                let recovery: RefreshReceipt = serde_json::from_value(recovery)?;
                if recovery.expires_at <= now() {
                    return Err(Error::Unauthorized);
                }
                Self::principal(unit, &recovery.new_hash, false)?;
                return Ok(serde_json::from_slice(&crypto::unseal(
                    refresh_token.as_bytes(),
                    &recovery.receipt,
                )?)?);
            }
            let current = Self::principal(unit, &principal.token_hash, false)?;
            if unit
                .secret(&format!("refresh:{}", current.device.id))?
                .as_deref()
                != Some(crypto::hash(refresh_token).as_bytes())
            {
                return Err(Error::Unauthorized);
            }
            let token = crypto::id();
            let refresh = crypto::id();
            let expires = if never(current.user.expires_at) {
                now() + Duration::hours(8)
            } else {
                current.user.expires_at.min(now() + Duration::hours(8))
            };
            let credential = Credential {
                expires_at: expires,
                ..current.credential
            };
            put(unit, Kind::Credential, &crypto::hash(&token), &credential)?;
            for mut remote in select::<RemoteSession>(
                unit,
                Selection::DeviceSessions {
                    device: &current.device.id,
                    now_ms: now().timestamp_millis(),
                },
            )? {
                if remote.state != RemotePhase::Closed
                    && remote.controller_auth == principal.token_hash
                {
                    remote.controller_auth = crypto::hash(&token);
                    put(unit, Kind::Remote, &remote.id, &remote)?;
                }
            }
            unit.delete(Kind::Credential, &principal.token_hash)?;
            unit.save_secret(
                &format!("refresh:{}", current.device.id),
                crypto::hash(&refresh).as_bytes(),
            )?;
            let response =
                login_response(&current.user, &current.device, &token, &refresh, expires)?;
            let receipt = crypto::seal(refresh_token.as_bytes(), &serde_json::to_vec(&response)?)?;
            put(
                unit,
                Kind::Operation,
                &format!("refresh:{}", principal.token_hash),
                &RefreshReceipt {
                    user_id: current.user.id,
                    new_hash: crypto::hash(&token),
                    receipt,
                    expires_at: (now() + Duration::seconds(60))
                        .min(principal.credential.expires_at),
                },
            )?;
            Ok(response)
        })
    }
}
