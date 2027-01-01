use crate::views::{Access, AdminCreated, AdminPageState, AdminUser};
use crate::{Principal, Service, auth::password_hash};
use chrono::{DateTime, Utc};
use netgo_domain::{crypto, *};
use netgo_store::{Kind, Selection, UnitOfWork, get, list, put, select, transaction};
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
fn protect_admin(unit: &dyn UnitOfWork, user: &User) -> Result<()> {
    if user.role == "admin"
        && !select::<User>(unit, Selection::PermanentAdmins)?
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
fn accounts_empty(unit: &dyn UnitOfWork) -> Result<bool> {
    Ok(list::<User>(unit, Kind::User, None, "", 1)?.is_empty())
}
impl Service {
    /// The installer can resume after the configuration has been written.
    /// The write transaction below repeats the check in case another installer won.
    pub fn needs_initial_admin(&self) -> Result<bool> {
        transaction(self.repository.as_ref(), false, |unit| accounts_empty(unit))
    }

    pub fn initialize_admin(&self, alias: &str, password: &str) -> Result<()> {
        if password.len() < 12 || password.len() > 1024 {
            return Err(Error::Invalid("password_length"));
        }
        let hash = password_hash(password)?;
        transaction(self.repository.as_ref(), true, |unit| {
            if !accounts_empty(unit)? {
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
            if !unit
                .select(Selection::Account {
                    alias: &input.alias,
                    email: Some(&input.email),
                })?
                .is_empty()
            {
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
            let response = serde_json::to_value(AdminCreated {
                user: user.into(),
                initial_password: password,
            })?;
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
        self.policy_change(|unit| {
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
                return Ok(serde_json::to_value(AdminUser::from(user))?);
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
            if authority_changed {
                self.apply_policy(unit)?;
            }
            Ok(serde_json::to_value(AdminUser::from(user))?)
        })
    }
    pub fn delete_user(&self, principal: &Principal, id: &str, revision: u64) -> Result<Value> {
        self.policy_change(|unit| {
            let actor = Self::principal(unit, &principal.token_hash, true)?;
            let user: User = get(unit, Kind::User, id)?;
            if revision != user.edit_revision {
                return Err(Error::EditConflict);
            }
            protect_admin(unit, &user)?;
            self.revoke_owner(unit, id, "account_removed")?;
            loop {
                let devices = list::<Device>(unit, Kind::Device, Some(id), "", 128)?;
                if devices.is_empty() {
                    break;
                }
                for device in devices {
                    self.delete_device_in(unit, &device.id)?;
                }
            }
            Self::delete_owned(unit, Kind::Grant, id)?;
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
        self.policy_change(|unit| {
            let actor = Self::principal(unit, &principal.token_hash, true)?;
            self.delete_device_in(unit, id)?;
            Self::audit(unit, &actor.user.id, "device.delete", id)?;
            self.apply_policy(unit)?;
            Ok(json!({"deleted":true}))
        })
    }
    fn delete_device_in(&self, unit: &mut dyn UnitOfWork, id: &str) -> Result<()> {
        let device: Device = get(unit, Kind::Device, id)?;
        for key in select::<String>(unit, Selection::DeviceCredentials { device: id })? {
            unit.delete(Kind::Credential, &key)?;
        }
        for lease in select::<Lease>(unit, Selection::DeviceLeases { device: id })? {
            unit.delete(Kind::Lease, &lease.id)?;
        }
        if !device.peer_id.is_empty() {
            unit.delete(Kind::Peer, &device.peer_id)?;
        }
        self.close_remote_sessions(unit, netgo_store::RemoteScope::Device(id), "device_removed")?;
        loop {
            let grants = unit.select(Selection::Grants {
                after: "",
                host: Some(id),
                owner: None,
            })?;
            if grants.is_empty() {
                break;
            }
            for grant in grants {
                unit.delete(Kind::Grant, grant["id"].as_str().ok_or(Error::Schema)?)?;
            }
        }
        unit.remove_secret(&format!("generation:{id}"))?;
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
        self.policy_change(|unit| {
            let actor = Self::principal(unit, &principal.token_hash, true)?;
            let mut access_changed = false;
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
                    access_changed = true;
                }
            } else if !resource.edit_token.is_empty() {
                return Err(Error::EditConflict);
            }
            resource.edit_token = crypto::id();
            put(unit, Kind::Resource, id, &resource)?;
            Self::audit(unit, &actor.user.id, "resource.put", id)?;
            if access_changed {
                self.apply_policy(unit)?;
            }
            Ok(serde_json::to_value(resource)?)
        })
    }
    pub fn delete_resource(&self, principal: &Principal, id: &str, token: &str) -> Result<Value> {
        self.policy_change(|unit| {
            let actor = Self::principal(unit, &principal.token_hash, true)?;
            let resource: Resource = get(unit, Kind::Resource, id)?;
            if token.is_empty() || token != resource.edit_token {
                return Err(Error::EditConflict);
            }
            self.revoke_resource(unit, id)?;
            for mut user in select::<User>(unit, Selection::ResourceUsers { id })? {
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
    pub fn admin_state(
        &self,
        principal: &Principal,
        after: &str,
        section: &str,
        search: &str,
        status: &str,
    ) -> Result<Value> {
        let kind = match (section, status) {
            ("users", "" | "active" | "disabled" | "expired") => Kind::User,
            ("resources", "" | "enabled" | "disabled") => Kind::Resource,
            _ => return Err(Error::Invalid("invalid_request")),
        };
        transaction(self.repository.as_ref(), false, |unit| {
            Self::principal(unit, &principal.token_hash, true)?;
            let mut page = AdminPageState::default();
            let query = Selection::Catalog {
                kind,
                after,
                search,
                status,
            };
            if matches!(kind, Kind::User) {
                let rows: Vec<User> = select(unit, query)?;
                if rows.len() > 50 {
                    page.next_after = rows[49].id.clone();
                }
                let ids = rows
                    .iter()
                    .take(50)
                    .flat_map(|user| user.resources.iter().map(String::as_str))
                    .collect::<std::collections::BTreeSet<_>>();
                let ids: Vec<_> = ids.into_iter().collect();
                page.resource_names.extend(select::<(String, String)>(
                    unit,
                    Selection::Labels {
                        kind: Kind::Resource,
                        ids: &ids,
                    },
                )?);
                for user in rows.into_iter().take(50) {
                    page.users.insert(user.id.clone(), user.into());
                }
            } else {
                let rows: Vec<Resource> = select(unit, query)?;
                if rows.len() > 50 {
                    page.next_after = rows[49].id.clone();
                }
                for resource in rows.into_iter().take(50) {
                    page.resources.insert(resource.id.clone(), resource);
                }
                page.network = Some(Access::from(&*self.config));
            }
            Ok(serde_json::to_value(page)?)
        })
    }
}
