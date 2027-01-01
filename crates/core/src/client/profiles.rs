//! An invalid stored profile cannot be used for a connection. Its presence
//! must not prevent listing or connecting to other sites.
use super::*;
use std::{fs, io::Read, path::Path};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct ProfileSummary {
    #[serde(rename = "ID")]
    pub id: String,
    pub name: String,
    pub origin: String,
    pub ca_digest: String,
    pub requires_import: bool,
}

fn read(path: &Path) -> Result<Vec<u8>> {
    if !path.symlink_metadata()?.is_file() {
        return Err(Error::Invalid("invalid_profile"));
    }
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take(MAX_PROFILE as u64 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > MAX_PROFILE {
        return Err(Error::Invalid("profile_too_large"));
    }
    Ok(bytes)
}

fn decode(id: &str, bytes: &[u8]) -> Result<Profile> {
    let profile: Profile =
        serde_json::from_slice(bytes).map_err(|_| Error::Invalid("invalid_profile"))?;
    if profile.id != id {
        return Err(Error::Invalid("invalid_profile"));
    }
    profile.validate()?;
    Ok(profile)
}

fn check_replacement(profile: &Profile, bytes: &[u8], trusted: bool) -> Result<()> {
    if let Ok(previous) = decode(&profile.id, bytes) {
        return profile.validate_update(&previous, trusted);
    }
    // Only the identity and revision of an unusable entry can constrain its
    // replacement. Never supply missing fields or dial with this data.
    let header: Value =
        serde_json::from_slice(bytes).map_err(|_| Error::Invalid("invalid_profile"))?;
    if header["ID"] != profile.id {
        return Err(Error::Invalid("invalid_profile"));
    }
    let revision = header["ConfigRevision"]
        .as_u64()
        .ok_or(Error::Invalid("invalid_profile"))?;
    if profile.config_revision < revision {
        return Err(Error::Invalid("profile_revision_rollback"));
    }
    if profile.config_revision == revision {
        return Err(Error::Invalid("profile_revision_conflict"));
    }
    if !trusted {
        return Err(Error::Invalid("site_trust_changed"));
    }
    Ok(())
}

impl Client {
    pub(super) fn load_profile(&self, site: &str) -> Result<Profile> {
        if !valid_id(site) {
            return Err(Error::Invalid("invalid_profile"));
        }
        let path = self.root.join("profiles").join(format!("{site}.json"));
        decode(site, &read(&path)?)
    }

    pub fn profiles(&self) -> Result<Vec<ProfileSummary>> {
        let mut profiles = Vec::new();
        for file in fs::read_dir(self.root.join("profiles"))? {
            let path = file?.path();
            if path.extension().is_none_or(|ext| ext != "json") {
                continue;
            }
            let id = path
                .file_stem()
                .and_then(|s| s.to_str())
                .ok_or(Error::Invalid("invalid_profile"))?;
            let entry = match self.load_profile(id) {
                Ok(profile) => ProfileSummary {
                    id: profile.id,
                    name: profile.name,
                    origin: profile.origin,
                    ca_digest: crypto::hash(profile.ca),
                    requires_import: false,
                },
                Err(Error::Invalid(_) | Error::Protocol) if valid_id(id) => ProfileSummary {
                    id: id.into(),
                    name: id.into(),
                    origin: String::new(),
                    ca_digest: String::new(),
                    requires_import: true,
                },
                Err(error) => return Err(error),
            };
            profiles.push(entry);
        }
        profiles.sort_by(|a, b| (a.requires_import, &a.name).cmp(&(b.requires_import, &b.name)));
        Ok(profiles)
    }

    pub async fn import(&self, profile: Profile, trusted: bool) -> Result<()> {
        let _operation = self.operation.lock().await;
        let encoded = encode_profile(&profile)?;
        if !["disconnected", "failed"].contains(&self.status().state.as_str()) {
            return Err(Error::Invalid("disconnect_before_import"));
        }
        let file = self
            .root
            .join("profiles")
            .join(format!("{}.json", profile.id));
        if file.try_exists()? {
            check_replacement(&profile, &read(&file)?, trusted)?;
        }
        atomic_write(&file, &encoded)?;
        self.status
            .send_modify(|status| status.profiles_revision += 1);
        Ok(())
    }
}

#[tokio::test]
async fn invalid_profile_isolated_until_newer_confirmed_import() {
    let client = cleanup_test_client();
    let mut profile: Profile =
        serde_json::from_str(include_str!("../../../../tests/contracts/profiles.json")).unwrap();
    client.import(profile.clone(), false).await.unwrap();
    profile.id = "reimport".into();
    let mut invalid = serde_json::to_value(&profile).unwrap();
    invalid["Candidates"][0]
        .as_object_mut()
        .unwrap()
        .remove("StunPort");
    let path = client.root.join("profiles/reimport.json");
    let bytes = serde_json::to_vec(&invalid).unwrap();
    fs::write(&path, &bytes).unwrap();
    let profiles = client.profiles().unwrap();
    assert_eq!(profiles.len(), 2);
    assert!(!profiles[0].requires_import && profiles[1].requires_import);
    assert!(client.load_profile("reimport").is_err());
    assert!(client.import(profile.clone(), true).await.is_err());
    profile.bump_revision().unwrap();
    assert!(matches!(
        client.import(profile.clone(), false).await,
        Err(Error::Invalid("site_trust_changed"))
    ));
    assert_eq!(fs::read(&path).unwrap(), bytes);
    client.import(profile.clone(), true).await.unwrap();
    assert_eq!(client.load_profile("reimport").unwrap(), profile);
    assert!(
        client
            .profiles()
            .unwrap()
            .iter()
            .all(|s| !s.requires_import)
    );
}
