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
mod admission;
mod routes;
mod views;
use netgo_domain::*;
use netgo_store::{Kind, Selection, transaction};
use serde_json::{Value, json};

static PROTOCOL_HEADER: std::sync::LazyLock<header::HeaderValue> =
    std::sync::LazyLock::new(|| header::HeaderValue::from(PROTOCOL));

pub fn router(service: Service) -> Router {
    Router::new()
        .route("/netgo/v4/{*path}", any(api))
        .fallback(web)
        .with_state(admission::Boundary {
            service,
            admission: Default::default(),
        })
}
fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().unwrap_or("")
}
fn number(value: &Value, key: &str) -> u64 {
    value[key].as_u64().unwrap_or(0)
}
fn response(result: Result<Value>, success: u16) -> Response {
    let (status, value) = match result {
        Ok(value) if value.get("pending_revision").is_some() => (202, value),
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
    response
        .headers_mut()
        .insert("X-NetGo-Protocol", PROTOCOL_HEADER.clone());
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
async fn api(State(boundary): State<admission::Boundary>, request: Request<Body>) -> Response {
    use std::sync::atomic::Ordering;
    let service = boundary.service;
    let metrics = service.metrics.clone();
    metrics.requests.fetch_add(1, Ordering::Relaxed);
    let permit = match boundary.admission.accept() {
        Ok(permit) => permit,
        Err(error) => return response(Err(error), 200),
    };
    let (parts, body) = request.into_parts();
    let method = parts.method.as_str().to_owned();
    let uri = parts.uri.to_string();
    let path = parts
        .uri
        .path()
        .strip_prefix("/netgo/v4/")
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
            || headers.get("X-NetGo-Protocol") != Some(&*PROTOCOL_HEADER))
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
    let bytes = match admission::body(body).await {
        Ok(bytes) => bytes,
        Err(error) => return response(Err(error), 200),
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
    let work = match boundary.admission.work(permit, &method, &path) {
        Ok(work) => work,
        Err(error) => return response(Err(error), 200),
    };
    let active_metrics = metrics.clone();
    let result = tokio::task::spawn_blocking(move || {
        // Cancellation of the HTTP future must not release running work's budget.
        let _work = work;
        let _active = admission::Active::start(active_metrics);
        let gate = service.gate.clone();
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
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
        }))
        .unwrap_or_else(|_| Err(Error::Storage("request worker panicked".into())));
        if matches!(result, Err(Error::Storage(_) | Error::Platform(_))) {
            let _ = gate.fail_closed();
        }
        result
    })
    .await
    .unwrap_or_else(|error| Err(Error::Storage(error.to_string())));
    if let Err(error) = &result {
        metrics.errors.fetch_add(1, Ordering::Relaxed);
        if matches!(error, Error::Unauthorized) {
            metrics.failed_auth();
        }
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
