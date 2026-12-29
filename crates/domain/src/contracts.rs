//! Public control outcomes and connection permissions. Native bindings and the web
//! console are generated from these declarations by scripts/generate-contracts.py.

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RemoteAccess {
    Idle,
    Existing,
    Ready,
}

pub const CONNECTION_STATES: &[(&str, RemoteAccess)] = &[
    ("connected", RemoteAccess::Ready),
    ("negotiating", RemoteAccess::Existing),
    ("degraded", RemoteAccess::Ready),
    ("configuring", RemoteAccess::Existing),
    ("probing", RemoteAccess::Idle),
    ("recovering", RemoteAccess::Existing),
    ("authenticating", RemoteAccess::Idle),
    ("disconnecting", RemoteAccess::Idle),
    ("disconnected", RemoteAccess::Idle),
    ("failed", RemoteAccess::Idle),
];

pub fn connection_access(state: &str) -> RemoteAccess {
    CONNECTION_STATES
        .iter()
        .find(|(name, _)| *name == state)
        .map_or(RemoteAccess::Idle, |(_, access)| *access)
}

/// Status codes shared by the HTTP response and the native transport adapter.
pub const CONTROL_ERRORS: &[(&str, u16)] = &[
    ("database_schema_incompatible", 400),
    ("device_limit", 400),
    ("internet_resource_requires_bypass", 400),
    ("invalid_operation_key", 400),
    ("invalid_password", 400),
    ("invalid_peer_endpoints", 400),
    ("invalid_remote_grant", 400),
    ("invalid_remote_host", 400),
    ("invalid_remote_request", 400),
    ("invalid_remote_scope", 400),
    ("invalid_request", 400),
    ("invalid_resource", 400),
    ("invalid_resource_cidr", 400),
    ("invalid_resource_protocol", 400),
    ("invalid_session_request", 400),
    ("invalid_user", 400),
    ("last_permanent_administrator", 400),
    ("password_length", 400),
    ("remote_capabilities_unavailable", 400),
    ("remote_invalid_operation", 400),
    ("remote_user_inactive", 400),
    ("resource_outside_lan", 400),
    ("unauthorized", 401),
    ("forbidden", 403),
    ("remote_access_disabled", 403),
    ("not_found", 404),
    ("control_cancelled", 408),
    ("account_conflict", 409),
    ("edit_conflict", 409),
    ("remote_host_busy", 409),
    ("remote_host_unavailable", 409),
    ("remote_session_limit", 409),
    ("session_conflict", 409),
    ("request_too_large", 413),
    ("protocol_incompatible", 426),
    ("rate_limited", 429),
    ("platform_failure", 500),
    ("storage_failure", 500),
    ("transport_failure", 502),
    ("authentication_capacity_exceeded", 503),
    ("control_capacity_exceeded", 503),
    ("control_unavailable", 503),
    ("gateway_apply_failed", 503),
    ("gateway_capacity_exceeded", 503),
    ("gateway_recovering", 503),
    ("gateway_revision_pending", 503),
    ("gateway_status_unavailable", 503),
    ("gateway_unavailable", 503),
    ("network_address_capacity", 503),
    ("remote_capacity_exceeded", 503),
];

pub fn control_status(code: &str) -> Option<u16> {
    CONTROL_ERRORS
        .iter()
        .find_map(|&(name, status)| (name == code).then_some(status))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_transport_preserves_control_status() {
        for &(code, expected) in CONTROL_ERRORS {
            let error = crate::Error::remote(code);
            assert_eq!(error.to_string(), code);
            assert_eq!(error.status(), expected, "{code}");
        }
    }
}
