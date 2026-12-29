use super::*;
use crate::views::*;
use std::sync::atomic::Ordering;
impl Service {
    pub(super) fn summary(&self, principal: &crate::Principal) -> Result<Value> {
        let observed = self.gate.status();
        let (counts, revision) = transaction(self.repository.as_ref(), false, |unit| {
            Self::principal(unit, &principal.token_hash, true)?;
            Ok((unit.counts()?, unit.revision(false)?))
        })?;
        let observed_revision = observed
            .as_ref()
            .ok()
            .and_then(|value| value["revision"].as_u64());
        let recovering = observed.as_ref().is_ok_and(|v| v["recovering"] == true);
        let healthy = observed
            .as_ref()
            .is_ok_and(|value| crate::gateway::verify_applied(value, revision).is_ok());
        let error = observed
            .as_ref()
            .err()
            .map(ToString::to_string)
            .unwrap_or_else(|| {
                if healthy {
                    String::new()
                } else if recovering {
                    "gateway_recovering".into()
                } else {
                    "gateway_revision_pending".into()
                }
            });
        let (sampled_at, host_resources) = self.metrics.sample(&self.config.database);
        let runtime = RuntimeReport {
            generated_at: now(),
            sampled_at,
            version: VERSION.into(),
            site_id: self.config.site.id.clone(),
            config_revision: self.config.site.config_revision,
            status: if healthy { "healthy" } else { "degraded" }.into(),
            checks: vec![
                Check {
                    name: "storage".into(),
                    status: "ok".into(),
                },
                Check {
                    name: "gateway".into(),
                    status: if healthy { "ok" } else { "unavailable" }.into(),
                },
            ],
            alerts: if healthy {
                vec![]
            } else {
                vec![Alert {
                    code: "gateway_unavailable".into(),
                    severity: "critical".into(),
                    message: error.clone(),
                }]
            },
            requests: self.metrics.requests.load(Ordering::Relaxed),
            request_errors: self.metrics.errors.load(Ordering::Relaxed),
            authentication_failures_last_minute: self.metrics.auth_failures(),
            uptime_seconds: self.started.elapsed().as_secs(),
            active_requests: self.metrics.active.load(Ordering::Relaxed),
            host_resources,
        };
        Ok(serde_json::to_value(AdminSummary {
            counts,
            revision,
            observed_revision,
            gateway_recovering: recovering,
            last_error: error,
            runtime,
        })?)
    }
    pub(super) fn admin_page(
        &self,
        principal: &crate::Principal,
        key: &str,
        query: Selection<'_>,
    ) -> Result<Value> {
        transaction(self.repository.as_ref(), false, |unit| {
            Self::principal(unit, &principal.token_hash, true)?;
            let mut rows = unit.select(query)?;
            let next = if rows.len() > 50 {
                text(&rows[49], "id").to_owned()
            } else {
                String::new()
            };
            rows.truncate(50);
            Ok(json!({(key):rows, "next_after":next}))
        })
    }
    pub(super) fn impact(
        &self,
        principal: &crate::Principal,
        kind: &str,
        id: &str,
    ) -> Result<Value> {
        let kind = match kind {
            "user" => Kind::User,
            "resource" => Kind::Resource,
            "grant" => Kind::Grant,
            _ => return Err(Error::Invalid("invalid_request")),
        };
        transaction(self.repository.as_ref(), false, |unit| {
            Self::principal(unit, &principal.token_hash, true)?;
            let at = now();
            let [accounts, leases, sessions] = netgo_store::select::<[u64; 3]>(
                unit,
                Selection::Impact {
                    kind,
                    id,
                    now_ms: at.timestamp_millis(),
                },
            )?
            .pop()
            .ok_or(Error::NotFound)?;
            Ok(serde_json::to_value(PolicyImpact {
                accounts,
                leases,
                sessions,
                at,
            })?)
        })
    }

    pub(super) fn choices(
        &self,
        principal: &crate::Principal,
        kind: Kind,
        after: &str,
        q: &str,
    ) -> Result<Value> {
        transaction(self.repository.as_ref(), false, |unit| {
            Self::principal(unit, &principal.token_hash, true)?;
            let rows = unit.select(Selection::Catalog {
                kind,
                after,
                search: q.trim(),
                status: "",
            })?;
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
}
