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
mod routes;
mod views;
use netgo_domain::*;
use netgo_store::{Kind, Selection, transaction};
use serde_json::{Value, json};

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
    if (path == "remote" || path.starts_with("remote/"))
        && !netgo_domain::remote_allowed(&method, &uri)
    {
        return response(Err(Error::Invalid("remote_invalid_operation")), 200);
    }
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
    let bytes = match to_bytes(body, MAX_CONTROL_BODY_BYTES).await {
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
    let result = tokio::task::spawn_blocking(move || {
        routes::RequestData {
            method,
            uri,
            path,
            query,
            headers,
            bytes,
            health,
        }
        .dispatch(service)
    })
    .await
    .unwrap_or_else(|error| Err(Error::Storage(error.to_string())));
    metrics.active.fetch_sub(1, Ordering::Relaxed);
    if let Err(error) = &result {
        metrics.errors.fetch_add(1, Ordering::Relaxed);
        if matches!(error, Error::Unauthorized) {
            metrics.failed_auth();
        }
    }
    if matches!(result, Err(Error::Storage(_) | Error::Platform(_))) {
        let _ = tokio::task::spawn_blocking(move || gate.fail_closed()).await;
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
