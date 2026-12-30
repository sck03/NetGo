//! Shared TLS identities and ACME DNS-01 provisioning.
use crate::{deployment, operations};
use instant_acme::{
    Account, AccountCredentials, AuthorizationStatus, ChallengeType, Identifier, LetsEncrypt,
    NewAccount, NewOrder, OrderStatus, RetryPolicy,
};
use netgo_domain::{Error, Result, ServerConfig, crypto};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, pem::PemObject};
use std::{path::Path, sync::Arc, time::Duration};

const DNS_HOOK_DEADLINE: Duration = Duration::from_secs(60);

pub struct TlsIdentity {
    pub(crate) chain: Vec<CertificateDer<'static>>,
    pub(crate) key: PrivateKeyDer<'static>,
}

impl TlsIdentity {
    pub fn load(certificate: &Path, key: &Path) -> Result<Self> {
        let chain = CertificateDer::pem_file_iter(certificate)
            .map_err(error)?
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(error)?;
        Ok(Self {
            chain,
            key: PrivateKeyDer::from_pem_file(key).map_err(error)?,
        })
    }

    pub fn server(self) -> Result<rustls::ServerConfig> {
        rustls::ServerConfig::builder_with_provider(Arc::new(
            rustls::crypto::aws_lc_rs::default_provider(),
        ))
        .with_safe_default_protocol_versions()
        .map_err(error)?
        .with_no_client_auth()
        .with_single_cert(self.chain, self.key)
        .map_err(error)
    }
}

fn error(error: impl std::fmt::Display) -> Error {
    Error::Platform(error.to_string())
}
async fn hook(program: &Path, action: &str, name: &str, value: &str) -> Result<()> {
    let mut command = std::process::Command::new(program);
    command.args([action, name, value]);
    run_hook(command, DNS_HOOK_DEADLINE).await
}

async fn run_hook(command: std::process::Command, deadline: Duration) -> Result<()> {
    tokio::task::spawn_blocking(move || {
        netgo_platform::process::run(command, None, deadline).map(|_| ())
    })
    .await
    .map_err(error)?
}

fn reusable_certificate(
    config: &ServerConfig,
    previous: Option<&Renewal>,
    requested: &Renewal,
) -> bool {
    let Some(previous) = previous else {
        return false;
    };
    if !config.site.ca.is_empty()
        || previous.domain != requested.domain
        || previous.staging != requested.staging
        || config.site.origin != format!("https://{}:{}", requested.domain, config.listen.port())
    {
        return false;
    }
    let Ok(bytes) = std::fs::read(&config.tls_certificate) else {
        return false;
    };
    if previous.certificate_sha256 != crypto::hash(&bytes) {
        return false;
    }
    let Some(Ok(cert)) = CertificateDer::pem_slice_iter(&bytes).next() else {
        return false;
    };
    let Ok((_, cert)) = x509_parser::parse_x509_certificate(cert.as_ref()) else {
        return false;
    };
    cert.validity().not_after.timestamp() > netgo_domain::now().timestamp() + 30 * 86400
        && TlsIdentity::load(&config.tls_certificate, &config.tls_key)
            .and_then(TlsIdentity::server)
            .is_ok()
}
pub async fn provision(
    config_path: &Path,
    domain: &str,
    email: &str,
    dns_hook: &Path,
    staging: bool,
    agree_terms: bool,
) -> Result<()> {
    if !agree_terms
        || !dns_hook.is_absolute()
        || !dns_hook.is_file()
        || domain.is_empty()
        || domain.contains('*')
        || !email.contains('@')
    {
        return Err(Error::Invalid("invalid_acme_options"));
    }
    let mut config = operations::load(config_path)?;
    let root = config_path
        .parent()
        .ok_or(Error::Invalid("invalid_configuration_path"))?;
    let renewal_path = root.join("acme-renewal.json");
    let previous = std::fs::read(&renewal_path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Renewal>(&bytes).ok());
    let mut renewal = Renewal {
        domain: domain.into(),
        email: email.into(),
        dns_hook: dns_hook.into(),
        staging,
        certificate_sha256: String::new(),
    };
    if let Some(previous) = previous.as_ref()
        && reusable_certificate(&config, Some(previous), &renewal)
    {
        renewal
            .certificate_sha256
            .clone_from(&previous.certificate_sha256);
        return netgo_platform::vault::atomic_write(&renewal_path, &serde_json::to_vec(&renewal)?);
    }
    let account_path = root.join(if staging {
        "acme-staging.json"
    } else {
        "acme-account.json"
    });
    let account = if account_path.exists() {
        Account::builder()
            .map_err(error)?
            .from_credentials(serde_json::from_slice::<AccountCredentials>(
                &std::fs::read(&account_path)?,
            )?)
            .await
            .map_err(error)?
    } else {
        let contact = format!("mailto:{email}");
        let (account, credentials) = Account::builder()
            .map_err(error)?
            .create(
                &NewAccount {
                    contact: &[&contact],
                    terms_of_service_agreed: true,
                    only_return_existing: false,
                },
                if staging {
                    LetsEncrypt::Staging
                } else {
                    LetsEncrypt::Production
                }
                .url()
                .into(),
                None,
            )
            .await
            .map_err(error)?;
        operations::private_write(&account_path, &serde_json::to_vec(&credentials)?)?;
        account
    };
    let identifiers = [Identifier::Dns(domain.into())];
    let mut order = account
        .new_order(&NewOrder::new(&identifiers))
        .await
        .map_err(error)?;
    let mut records = Vec::new();
    let result = async {
        {
            let mut authorizations = order.authorizations();
            while let Some(auth) = authorizations.next().await {
                let mut auth = auth.map_err(error)?;
                if auth.status == AuthorizationStatus::Valid {
                    continue;
                }
                if auth.status != AuthorizationStatus::Pending {
                    return Err(Error::Invalid("acme_authorization_invalid"));
                }
                let mut challenge = auth
                    .challenge(ChallengeType::Dns01)
                    .ok_or(Error::Invalid("acme_dns_challenge_missing"))?;
                let name = format!("_acme-challenge.{}", challenge.identifier());
                let value = challenge.key_authorization().dns_value();
                records.push((name.clone(), value.clone()));
                hook(dns_hook, "present", &name, &value).await?;
                tokio::time::sleep(std::time::Duration::from_secs(10)).await;
                challenge.set_ready().await.map_err(error)?;
            }
        }
        if order
            .poll_ready(&RetryPolicy::default())
            .await
            .map_err(error)?
            != OrderStatus::Ready
        {
            return Err(Error::Invalid("acme_order_invalid"));
        }
        let key = order.finalize().await.map_err(error)?;
        let chain = order
            .poll_certificate(&RetryPolicy::default())
            .await
            .map_err(error)?;
        Ok((key, chain))
    }
    .await;
    for (name, value) in records {
        if let Err(error) = hook(dns_hook, "cleanup", &name, &value).await {
            tracing::warn!(%error, "ACME DNS cleanup failed");
        }
    }
    let (key, chain) = result?;
    let generation = netgo_domain::crypto::id();
    let certificate = root.join(format!("acme-{generation}.crt"));
    let private_key = root.join(format!("acme-{generation}.key"));
    operations::private_write(&private_key, key.as_bytes())?;
    if let Err(error) = operations::private_write(&certificate, chain.as_bytes()) {
        let _ = std::fs::remove_file(&private_key);
        return Err(error);
    }
    config.tls_certificate = certificate;
    config.tls_key = private_key;
    config.site.origin = format!("https://{domain}:{}", config.listen.port());
    config.site.ca = String::new();
    config.site.config_revision = config
        .site
        .config_revision
        .checked_add(1)
        .ok_or(Error::Invalid("configuration_revision_overflow"))?;
    renewal.certificate_sha256 = crypto::hash(chain.as_bytes());
    // Publish provenance first: an interrupted config write must not leave a new
    // certificate scheduled for renewal against the previous ACME environment.
    netgo_platform::vault::atomic_write(&renewal_path, &serde_json::to_vec(&renewal)?)?;
    deployment::write_config(config_path, &config)
}
#[derive(serde::Serialize, serde::Deserialize)]
pub struct Renewal {
    pub domain: String,
    pub email: String,
    pub dns_hook: std::path::PathBuf,
    pub staging: bool,
    /// Binds the successful issuance environment to the certificate, including after restore.
    #[serde(default)]
    pub certificate_sha256: String,
}
pub async fn renew(config: &Path) -> Result<()> {
    let previous = std::fs::read(config)?;
    let root = config
        .parent()
        .ok_or(Error::Invalid("invalid_configuration_path"))?;
    let renewal: Renewal = serde_json::from_slice(&std::fs::read(root.join("acme-renewal.json"))?)?;
    provision(
        config,
        &renewal.domain,
        &renewal.email,
        &renewal.dns_hook,
        renewal.staging,
        true,
    )
    .await?;
    #[cfg(target_os = "linux")]
    if std::fs::read(config)? != previous {
        deployment::service("restart", false)?;
    }
    let _ = previous;
    Ok(())
}
pub async fn dns_challenge(
    config: &crate::ddns::Config,
    action: &str,
    name: &str,
    value: &str,
) -> Result<()> {
    if !["present", "cleanup"].contains(&action)
        || name != format!("_acme-challenge.{}", config.name)
        || value.len() > 256
        || value.is_empty()
    {
        return Err(Error::Invalid("invalid_dns_challenge"));
    }
    let token = zeroize::Zeroizing::new(std::fs::read_to_string(&config.token_file)?);
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(15))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(error)?;
    let mut endpoint =
        url::Url::parse("https://api.cloudflare.com/client/v4/zones/").map_err(error)?;
    endpoint
        .path_segments_mut()
        .map_err(|_| Error::Invalid("invalid_dns_provider"))?
        .pop_if_empty()
        .push(&config.zone_id)
        .push("dns_records");
    let result = client
        .get({
            let mut url = endpoint.clone();
            url.query_pairs_mut()
                .append_pair("type", "TXT")
                .append_pair("name", name);
            url
        })
        .bearer_auth(token.trim())
        .send()
        .await
        .map_err(error)?;
    if !result.status().is_success() {
        return Err(Error::Unavailable("dns_provider_failed"));
    }
    let rows = crate::http_body::json(result, "invalid_dns_provider_response").await?;
    if rows["success"] != true {
        return Err(Error::Unavailable("dns_provider_failed"));
    }
    let matching: Vec<_> = rows["result"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|row| row["type"] == "TXT" && row["name"] == name && row["content"] == value)
        .collect();
    if action == "present" && matching.is_empty() {
        let reply = client
            .post(endpoint)
            .bearer_auth(token.trim())
            .json(&serde_json::json!({"type":"TXT","name":name,"content":value,"ttl":60}))
            .send()
            .await
            .map_err(error)?;
        if !reply.status().is_success()
            || crate::http_body::json(reply, "invalid_dns_provider_response").await?["success"]
                != true
        {
            return Err(Error::Unavailable("dns_provider_failed"));
        }
    } else if action == "cleanup" {
        for row in matching {
            let id = row["id"].as_str().ok_or(Error::Protocol)?;
            let mut url = endpoint.clone();
            url.path_segments_mut()
                .map_err(|_| Error::Protocol)?
                .push(id);
            let reply = client
                .delete(url)
                .bearer_auth(token.trim())
                .send()
                .await
                .map_err(error)?;
            if !reply.status().is_success() {
                return Err(Error::Unavailable("dns_provider_failed"));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "../../../tests/service/certificates.rs"]
mod tests;
