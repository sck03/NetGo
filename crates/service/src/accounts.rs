use crate::{Principal, Service, auth::password_hash};
use chrono::{DateTime, Utc};
use netgo_domain::{crypto, *};
use netgo_store::{Kind, UnitOfWork, get, list, put, transaction};
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase", deny_unknown_fields)]
pub struct NewUser {
    pub alias: String,
    pub email: String,
    pub name: String,
    #[serde(default, rename = "operation_key")]
    pub operation_key: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateUser {
    pub name: String,
    pub role: String,
    pub disabled: bool,
    pub expires_at: DateTime<Utc>,
    pub max_devices: u32,
    pub max_sessions: u32,
    pub max_remote_sessions: u32,
    pub resources: Vec<String>,
    pub edit_revision: u64,
}
fn admin_view(user: &User) -> Result<Value> {
    let mut value = serde_json::to_value(user)?;
    value["status"] = user.status(now()).into();
    value
        .as_object_mut()
        .expect("serialized user")
        .remove("auth_revision");
    Ok(value)
}
fn protect_admin(unit: &dyn UnitOfWork, user: &User) -> Result<()> {
    if user.role == "admin"
        && !list::<User>(unit, Kind::User, None, "", 100_000)?
            .iter()
            .any(|other| {
                other.id != user.id
                    && other.role == "admin"
                    && other.active(now())
                    && never(other.expires_at)
            })
    {
        return Err(Error::Invalid("last_permanent_administrator"));
    }
    Ok(())
}
impl Service {
    pub fn initialize_admin(&self, alias: &str, password: &str) -> Result<()> {
        if password.len() < 12 || password.len() > 1024 {
            return Err(Error::Invalid("password_length"));
        }
        let hash = password_hash(password)?;
        transaction(self.repository.as_ref(), true, |unit| {
            if !list::<User>(unit, Kind::User, None, "", 1)?.is_empty() {
                return Err(Error::Invalid("administrator_already_initialized"));
            }
            let user = User {
                id: crypto::id(),
                alias: alias.into(),
                email: format!("{alias}@netgo.local"),
                name: alias.into(),
                role: "admin".into(),
                disabled: false,
                expires_at: zero_time(),
                max_devices: 10,
                max_sessions: 10,
                max_remote_sessions: 10,
                resources: vec![],
                auth_revision: 0,
                edit_revision: 1,
            };
            user.validate()?;
            put(unit, Kind::User, &user.id, &user)?;
            unit.save_secret(&format!("password:{}", user.id), hash.as_bytes())?;
            Self::audit(unit, "system", "admin.initialize", &user.id)
        })
    }
    pub fn create_user(&self, principal: &Principal, input: NewUser) -> Result<Value> {
        let password = crypto::id()[..20].to_owned();
        let hash = password_hash(&password)?;
        transaction(self.repository.as_ref(), true, |unit| {
            let actor = Self::principal(unit, &principal.token_hash, true)?;
            let recovery_key = format!(
                "create:{}",
                crypto::hash(format!(
                    "{}:{}:{}",
                    actor.user.id, actor.device.id, input.operation_key
                ))
            );
            let fingerprint = crypto::hash(serde_json::to_vec(
                &json!({"Alias":input.alias,"Email":input.email,"Name":input.name}),
            )?);
            if !input.operation_key.is_empty() {
                if !(32..=128).contains(&input.operation_key.len()) {
                    return Err(Error::Invalid("invalid_operation_key"));
                }
                if let Some(recovery) = unit.get(Kind::Operation, &recovery_key)? {
                    if recovery["fingerprint"] != fingerprint {
                        return Err(Error::EditConflict);
                    }
                    let sealed: crypto::Sealed =
                        serde_json::from_value(recovery["receipt"].clone())?;
                    return Ok(serde_json::from_slice(&crypto::unseal(
                        input.operation_key.as_bytes(),
                        &sealed,
                    )?)?);
                }
            }
            let users: Vec<User> = list(unit, Kind::User, None, "", 100_000)?;
            if users.iter().any(|u| {
                u.alias.eq_ignore_ascii_case(&input.alias)
                    || u.email.eq_ignore_ascii_case(&input.email)
            }) {
                return Err(Error::AccountConflict);
            }
            let user = User {
                id: crypto::id(),
                alias: input.alias,
                email: input.email,
                name: input.name,
                role: "user".into(),
                disabled: false,
                expires_at: zero_time(),
                max_devices: 5,
                max_sessions: 1,
                max_remote_sessions: 1,
                resources: vec![],
                auth_revision: 0,
                edit_revision: 1,
            };
            user.validate()?;
            put(unit, Kind::User, &user.id, &user)?;
            unit.save_secret(&format!("password:{}", user.id), hash.as_bytes())?;
            Self::audit(unit, &actor.user.id, "user.create", &user.id)?;
            let response = json!({"user":admin_view(&user)?,"initial_password":password});
            if !input.operation_key.is_empty() {
                let receipt = crypto::seal(
                    input.operation_key.as_bytes(),
                    &serde_json::to_vec(&response)?,
                )?;
                unit.put(Kind::Operation,&recovery_key,&json!({"user_id":actor.user.id,"fingerprint":fingerprint,"receipt":receipt,"expires_at":now()+chrono::Duration::minutes(10)}))?;
            }
            Ok(response)
        })
    }
    pub fn update_user(&self, principal: &Principal, id: &str, input: UpdateUser) -> Result<Value> {
        transaction(self.repository.as_ref(), true, |unit| {
            let actor = Self::principal(unit, &principal.token_hash, true)?;
            let mut user: User = get(unit, Kind::User, id)?;
            if user.edit_revision != input.edit_revision {
                return Err(Error::EditConflict);
            }
            let mut resources = input.resources;
            resources.sort_unstable();
            resources.dedup();
            for resource in &resources {
                let _: Resource = get(unit, Kind::Resource, resource)?;
            }
            let authority_changed = user.role != input.role
                || user.disabled != input.disabled
                || user.expires_at != input.expires_at
                || user.resources != resources
                || user.max_devices != input.max_devices
                || user.max_sessions != input.max_sessions
                || user.max_remote_sessions != input.max_remote_sessions;
            if user.name == input.name && !authority_changed {
                return admin_view(&user);
            }
            if user.role == "admin"
                && (input.role != "admin" || input.disabled || !never(input.expires_at))
            {
                protect_admin(unit, &user)?;
            }
            user.name = input.name;
            user.role = input.role;
            user.disabled = input.disabled;
            user.expires_at = input.expires_at;
            user.resources = resources;
            user.max_devices = input.max_devices;
            user.max_sessions = input.max_sessions;
            user.max_remote_sessions = input.max_remote_sessions;
            user.edit_revision = user
                .edit_revision
                .checked_add(1)
                .ok_or(Error::EditConflict)?;
            if authority_changed {
                user.auth_revision = user
                    .auth_revision
                    .checked_add(1)
                    .ok_or(Error::EditConflict)?;
                self.revoke_owner(unit, id, "account_changed")?;
            }
            user.validate()?;
            put(unit, Kind::User, id, &user)?;
            Self::audit(unit, &actor.user.id, "user.update", id)?;
            self.apply_policy(unit)?;
            admin_view(&user)
        })
    }
    pub fn delete_user(&self, principal: &Principal, id: &str, revision: u64) -> Result<Value> {
        transaction(self.repository.as_ref(), true, |unit| {
            let actor = Self::principal(unit, &principal.token_hash, true)?;
            let user: User = get(unit, Kind::User, id)?;
            if revision != user.edit_revision {
                return Err(Error::EditConflict);
            }
            protect_admin(unit, &user)?;
            self.revoke_owner(unit, id, "account_removed")?;
            for device in list::<Device>(unit, Kind::Device, Some(id), "", 101)? {
                self.delete_device_in(unit, &device.id)?;
            }
            for value in unit.list(Kind::Grant, Some(id), "", 100_000)? {
                if let Some(key) = value["id"].as_str() {
                    unit.delete(Kind::Grant, key)?;
                }
            }
            unit.delete(Kind::User, id)?;
            unit.remove_secret(&format!("password:{id}"))?;
            Self::audit(unit, &actor.user.id, "user.delete", id)?;
            self.apply_policy(unit)?;
            Ok(json!({"deleted":true}))
        })
    }
    pub fn reset_password(&self, id: &str, password: &str) -> Result<()> {
        if password.len() < 12 || password.len() > 1024 {
            return Err(Error::Invalid("password_length"));
        }
        let hash = password_hash(password)?;
        transaction(self.repository.as_ref(), true, |unit| {
            let mut user: User = get(unit, Kind::User, id)?;
            user.auth_revision = user
                .auth_revision
                .checked_add(1)
                .ok_or(Error::EditConflict)?;
            put(unit, Kind::User, id, &user)?;
            unit.save_secret(&format!("password:{id}"), hash.as_bytes())?;
            self.revoke_owner(unit, id, "password_changed")?;
            self.apply_policy(unit)?;
            Self::audit(unit, "system", "password.reset", id)
        })
    }
    pub fn delete_device(&self, principal: &Principal, id: &str) -> Result<Value> {
        transaction(self.repository.as_ref(), true, |unit| {
            let actor = Self::principal(unit, &principal.token_hash, true)?;
            self.delete_device_in(unit, id)?;
            Self::audit(unit, &actor.user.id, "device.delete", id)?;
            self.apply_policy(unit)?;
            Ok(json!({"deleted":true}))
        })
    }
    fn delete_device_in(&self, unit: &mut dyn UnitOfWork, id: &str) -> Result<()> {
        let device: Device = get(unit, Kind::Device, id)?;
        for kind in [Kind::Credential, Kind::Lease, Kind::Peer] {
            for value in unit.list(kind, Some(&device.user_id), "", 100_000)? {
                if value["device_id"] == id {
                    let key = value["id"].as_str().unwrap_or("");
                    if matches!(kind, Kind::Credential) {
                        self.remove_device_credentials(unit, id, &device.user_id)?;
                        break;
                    }
                    if !key.is_empty() {
                        unit.delete(kind, key)?;
                    }
                }
            }
        }
        self.close_remote_matching(
            unit,
            |r| r.host_id == id || r.controller_id == id,
            "device_removed",
        )?;
        for value in unit.list(Kind::Grant, None, "", 100_000)? {
            if value["host_id"] == id {
                if let Some(key) = value["_storage_key"].as_str() {
                    unit.delete(Kind::Grant, key)?;
                }
            }
        }
        unit.delete(Kind::Host, id)?;
        unit.delete(Kind::Device, id)?;
        unit.remove_secret(&format!("refresh:{id}"))?;
        Ok(())
    }
    pub fn save_resource(
        &self,
        principal: &Principal,
        id: &str,
        mut resource: Resource,
    ) -> Result<Value> {
        resource.id = id.into();
        resource.normalize();
        self.config.validate_resource(&resource)?;
        transaction(self.repository.as_ref(), true, |unit| {
            let actor = Self::principal(unit, &principal.token_hash, true)?;
            if let Some(old) = unit.get(Kind::Resource, id)? {
                let old: Resource = serde_json::from_value(old)?;
                if resource.edit_token.is_empty() || resource.edit_token != old.edit_token {
                    return Err(Error::EditConflict);
                }
                if old == resource {
                    return Ok(serde_json::to_value(old)?);
                }
                if !old.same_access(&resource) {
                    self.revoke_resource(unit, id)?;
                }
            } else if !resource.edit_token.is_empty() {
                return Err(Error::EditConflict);
            }
            resource.edit_token = crypto::id();
            put(unit, Kind::Resource, id, &resource)?;
            Self::audit(unit, &actor.user.id, "resource.put", id)?;
            self.apply_policy(unit)?;
            Ok(serde_json::to_value(resource)?)
        })
    }
    pub fn delete_resource(&self, principal: &Principal, id: &str, token: &str) -> Result<Value> {
        transaction(self.repository.as_ref(), true, |unit| {
            let actor = Self::principal(unit, &principal.token_hash, true)?;
            let resource: Resource = get(unit, Kind::Resource, id)?;
            if token.is_empty() || token != resource.edit_token {
                return Err(Error::EditConflict);
            }
            self.revoke_resource(unit, id)?;
            for mut user in list::<User>(unit, Kind::User, None, "", 100_000)? {
                if user.resources.iter().any(|r| r == id) {
                    user.resources.retain(|r| r != id);
                    user.edit_revision = user
                        .edit_revision
                        .checked_add(1)
                        .ok_or(Error::EditConflict)?;
                    put(unit, Kind::User, &user.id, &user)?;
                }
            }
            unit.delete(Kind::Resource, id)?;
            Self::audit(unit, &actor.user.id, "resource.delete", id)?;
            self.apply_policy(unit)?;
            Ok(json!({"deleted":true}))
        })
    }
    pub fn admin_state(&self, principal: &Principal, after: &str, kind: &str) -> Result<Value> {
        transaction(self.repository.as_ref(), false, |unit| {
            Self::principal(unit, &principal.token_hash, true)?;
            let mut users = serde_json::Map::new();
            let mut resources = serde_json::Map::new();
            let mut names = serde_json::Map::new();
            let mut next = String::new();
            if kind != "resources" {
                let rows: Vec<User> = list(unit, Kind::User, None, after, 51)?;
                if rows.len() > 50 {
                    next = rows[49].id.clone();
                }
                for user in rows.into_iter().take(50) {
                    for id in &user.resources {
                        if let Ok(resource) = get::<Resource>(unit, Kind::Resource, id) {
                            names.insert(id.clone(), resource.name.into());
                        }
                    }
                    users.insert(user.id.clone(), admin_view(&user)?);
                }
            } else {
                let rows: Vec<Resource> = list(unit, Kind::Resource, None, after, 51)?;
                if rows.len() > 50 {
                    next = rows[49].id.clone();
                }
                for resource in rows.into_iter().take(50) {
                    resources.insert(resource.id.clone(), serde_json::to_value(resource)?);
                }
            }
            Ok(
                json!({"users":users,"resources":resources,"resource_names":names,"next_after":next,"network":{
                "overlay_cidr":self.config.overlay_cidr,"lan_interface":self.config.lan_interface,"local_cidrs":self.config.local_cidrs,
                "internet_enabled":self.config.bypass.enabled,"gateway":self.config.bypass.gateway,"dns":self.config.bypass.dns,"fake_ip_cidr":self.config.bypass.fake_ip_cidr}}),
            )
        })
    }
}
