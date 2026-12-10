// SPDX-License-Identifier: GPL-3.0-or-later
//! Request guard for a local-only API.
//!
//! makid listens on localhost, but any web page open in a browser can still
//! send requests to `127.0.0.1`. This guard blocks the usual attacks:
//! - DNS rebinding: the `Host` header must be an allowed hostname.
//! - CSRF: state-changing requests must carry `X-Maki-Request: 1`, a custom
//!   header that cross-origin pages cannot send without a CORS preflight
//!   (and makid never answers preflights positively).
//! - Cross-site WebSocket hijacking: `Origin`, when present, must match `Host`.

use std::sync::Arc;

use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::{header, Method, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};

pub const CSRF_HEADER: &str = "x-maki-request";

/// Strips the port from a `Host`-style value (`host:port`, `[v6]:port`).
fn hostname(authority: &str) -> &str {
    if authority.starts_with('[') {
        return authority.split_inclusive(']').next().unwrap_or(authority);
    }
    authority.rsplit_once(':').map(|(h, _)| h).unwrap_or(authority)
}

fn deny(msg: &'static str) -> Response {
    (StatusCode::FORBIDDEN, msg).into_response()
}

pub async fn guard(State(allowed): State<Arc<Vec<String>>>, req: Request<Body>, next: Next) -> Response {
    let headers = req.headers();
    let host = headers.get(header::HOST).and_then(|h| h.to_str().ok()).unwrap_or("");
    if !allowed.iter().any(|a| a == "*" || a.eq_ignore_ascii_case(hostname(host))) {
        return deny("host no permitido");
    }

    if let Some(origin) = headers.get(header::ORIGIN).and_then(|o| o.to_str().ok()) {
        let origin_authority = origin.split("://").nth(1).unwrap_or("");
        if !origin_authority.eq_ignore_ascii_case(host) {
            return deny("origen no permitido");
        }
    }

    let safe = matches!(*req.method(), Method::GET | Method::HEAD);
    if !safe && headers.get(CSRF_HEADER).and_then(|v| v.to_str().ok()) != Some("1") {
        return deny("falta la cabecera X-Maki-Request");
    }
    next.run(req).await
}

#[cfg(test)]
mod tests {
    use super::hostname;

    #[test]
    fn hostname_strips_port() {
        assert_eq!(hostname("localhost:7878"), "localhost");
        assert_eq!(hostname("127.0.0.1"), "127.0.0.1");
        assert_eq!(hostname("[::1]:7878"), "[::1]");
        assert_eq!(hostname("[::1]"), "[::1]");
    }
}
