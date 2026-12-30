//! Local HTTP API protection: Host/DNS-rebinding checks, loopback CORS,
//! Origin isolation, and a process-local session token.

use axum::extract::Request;
use axum::http::{header, HeaderMap, HeaderValue, Method, StatusCode, Uri};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::json;
use sha2::Digest;
use std::net::IpAddr;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

pub const TOKEN_HEADER: &str = "x-velopwl-token";
pub const COOKIE_NAME: &str = "velopwl_session";

#[derive(Clone)]
pub struct LocalAuth {
    token: Arc<String>,
}

static AUTH: OnceLock<LocalAuth> = OnceLock::new();

impl LocalAuth {
    pub fn token(&self) -> &str {
        &self.token
    }
}

pub fn local_auth() -> LocalAuth {
    AUTH.get_or_init(LocalAuth::init).clone()
}

pub fn local_api_token() -> String {
    local_auth().token().to_string()
}

impl LocalAuth {
    fn init() -> Self {
        let token = std::env::var("VELOPWL_API_TOKEN")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| s.len() >= 16)
            .unwrap_or_else(generate_token);
        persist_token(&token);
        Self {
            token: Arc::new(token),
        }
    }
}

fn generate_token() -> String {
    let mut buf = [0u8; 32];
    if getrandom::getrandom(&mut buf).is_err() {
        // Last-resort fallback keeps the server usable if the OS RNG is unavailable.
        let mix = format!(
            "{:?}-{}-{}",
            std::time::SystemTime::now(),
            std::process::id(),
            std::time::Instant::now().elapsed().as_nanos()
        );
        let digest = sha2::Sha256::digest(mix.as_bytes());
        buf.copy_from_slice(&digest);
    }
    to_hex(&buf)
}

fn to_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

pub fn token_file_path() -> PathBuf {
    if let Ok(p) = std::env::var("VELOPWL_API_TOKEN_PATH") {
        let t = p.trim();
        if !t.is_empty() {
            return PathBuf::from(t);
        }
    }
    let home = std::env::var("USERPROFILE")
        .or_else(|_| std::env::var("HOME"))
        .map(PathBuf::from)
        .unwrap_or_else(|_| std::env::temp_dir());
    home.join(".velopwl").join("server.token")
}

fn persist_token(token: &str) {
    let path = token_file_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
        restrict_dir_permissions(parent);
    }
    if std::fs::write(&path, token).is_ok() {
        restrict_file_permissions(&path);
    }
}

pub fn restrict_file_permissions(path: &std::path::Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
}

pub fn restrict_dir_permissions(path: &std::path::Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700));
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
}

pub fn warn_if_non_loopback_bind(host: &str) {
    if !is_loopback_host(host) && host != "localhost" {
        eprintln!(
            "WARNING: VeloPWL is binding to {host}, which is not loopback. \
             Local APIs remain protected by Host checks and a session token, \
             but exposing the workbench beyond this machine is unsupported."
        );
    }
}

pub fn is_loopback_host(host: &str) -> bool {
    let h = host
        .trim()
        .trim_matches(|c| c == '[' || c == ']')
        .to_ascii_lowercase();
    if h == "localhost" || h == "127.0.0.1" || h == "::1" || h == "0:0:0:0:0:0:0:1" {
        return true;
    }
    h.parse::<IpAddr>().map(|ip| ip.is_loopback()).unwrap_or(false)
}

pub fn host_header_hostname(host_header: &str) -> Option<String> {
    let raw = host_header.trim();
    if raw.is_empty() {
        return None;
    }
    if let Some(rest) = raw.strip_prefix('[') {
        let end = rest.find(']')?;
        return Some(rest[..end].to_string());
    }
    if let Some((name, port)) = raw.rsplit_once(':') {
        if !name.contains(':') && port.chars().all(|c| c.is_ascii_digit()) {
            return Some(name.to_string());
        }
    }
    Some(raw.to_string())
}

pub fn origin_is_loopback(origin: &str) -> bool {
    let Ok(url) = reqwest::Url::parse(origin) else {
        return false;
    };
    if url.scheme() != "http" && url.scheme() != "https" {
        return false;
    }
    url.host_str().map(is_loopback_host).unwrap_or(false)
}

fn request_host_allowed(headers: &HeaderMap) -> bool {
    let Some(host) = headers.get(header::HOST).and_then(|v| v.to_str().ok()) else {
        return false;
    };
    host_header_hostname(host)
        .map(|h| is_loopback_host(&h))
        .unwrap_or(false)
}

fn request_origin_allowed(headers: &HeaderMap) -> bool {
    match headers.get(header::ORIGIN).and_then(|v| v.to_str().ok()) {
        None => true,
        Some(origin) if origin.eq_ignore_ascii_case("null") => false,
        Some(origin) => origin_is_loopback(origin),
    }
}

fn tokens_equal(a: &str, b: &str) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.bytes().zip(b.bytes()).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

fn cookie_token(headers: &HeaderMap) -> Option<String> {
    let raw = headers.get(header::COOKIE)?.to_str().ok()?;
    for part in raw.split(';') {
        let part = part.trim();
        if let Some(v) = part.strip_prefix(&format!("{COOKIE_NAME}=")) {
            let t = v.trim();
            if !t.is_empty() {
                return Some(t.to_string());
            }
        }
    }
    None
}

fn presented_token(headers: &HeaderMap, uri: &Uri) -> Option<String> {
    if let Some(v) = headers.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()) {
        if let Some(rest) = v.strip_prefix("Bearer ").or_else(|| v.strip_prefix("bearer ")) {
            let t = rest.trim();
            if !t.is_empty() {
                return Some(t.to_string());
            }
        }
    }
    if let Some(v) = headers.get(TOKEN_HEADER).and_then(|v| v.to_str().ok()) {
        let t = v.trim();
        if !t.is_empty() {
            return Some(t.to_string());
        }
    }
    if let Some(t) = cookie_token(headers) {
        return Some(t);
    }
    if let Some(q) = uri.query() {
        for pair in q.split('&') {
            if let Some(v) = pair.strip_prefix("token=") {
                let t = v.trim();
                if !t.is_empty() {
                    return Some(t.to_string());
                }
            }
        }
    }
    None
}

fn path_requires_token(method: &Method, path: &str) -> bool {
    if method == Method::OPTIONS {
        return false;
    }
    if path == "/api/health" || path == "/api/session" {
        return false;
    }
    if method == Method::GET
        && (path == "/api/plugins/sdk.js" || path.starts_with("/api/plugins/") && path.contains("/asset/"))
    {
        return false;
    }
    path.starts_with("/api/") || path.starts_with("/ws/")
}

pub fn session_cookie_header(token: &str) -> HeaderValue {
    HeaderValue::from_str(&format!(
        "{COOKIE_NAME}={token}; Path=/; HttpOnly; SameSite=Strict"
    ))
    .unwrap_or_else(|_| HeaderValue::from_static("velopwl_session=invalid; Path=/; SameSite=Strict"))
}

pub async fn api_session() -> Response {
    let auth = local_auth();
    let mut resp = Json(json!({ "ok": true })).into_response();
    resp.headers_mut()
        .insert(header::SET_COOKIE, session_cookie_header(auth.token()));
    resp
}

pub async fn guard_local_requests(req: Request, next: Next) -> Response {
    let headers = req.headers();
    if !request_host_allowed(headers) {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({ "error": "invalid Host header" })),
        )
            .into_response();
    }
    if !request_origin_allowed(headers) {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({ "error": "cross-origin request blocked" })),
        )
            .into_response();
    }

    let path = req.uri().path().to_string();
    if path_requires_token(req.method(), &path) {
        let expected = local_auth();
        let presented = presented_token(headers, req.uri());
        let ok = presented
            .as_deref()
            .map(|t| tokens_equal(t, expected.token()))
            .unwrap_or(false);
        if !ok {
            return (
                StatusCode::UNAUTHORIZED,
                Json(json!({ "error": "missing or invalid local API token" })),
            )
                .into_response();
        }
    }
    next.run(req).await
}

pub fn cors_layer() -> tower_http::cors::CorsLayer {
    use axum::http::HeaderName;
    use tower_http::cors::{AllowOrigin, CorsLayer};

    CorsLayer::new()
        .allow_origin(AllowOrigin::predicate(|origin: &HeaderValue, _| {
            origin.to_str().map(origin_is_loopback).unwrap_or(false)
        }))
        .allow_credentials(true)
        .allow_methods([Method::GET, Method::POST, Method::DELETE, Method::OPTIONS])
        .allow_headers([
            header::AUTHORIZATION,
            header::CONTENT_TYPE,
            header::ACCEPT,
            HeaderName::from_static(TOKEN_HEADER),
        ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loopback_host_and_origin_parsing() {
        assert!(is_loopback_host("127.0.0.1"));
        assert!(is_loopback_host("localhost"));
        assert!(is_loopback_host("::1"));
        assert!(!is_loopback_host("evil.example"));
        assert_eq!(
            host_header_hostname("127.0.0.1:3001").as_deref(),
            Some("127.0.0.1")
        );
        assert_eq!(host_header_hostname("[::1]:3001").as_deref(), Some("::1"));
        assert!(origin_is_loopback("http://localhost:5173"));
        assert!(origin_is_loopback("http://127.0.0.1:3001"));
        assert!(!origin_is_loopback("https://evil.example"));
        assert!(!origin_is_loopback("http://evil.example/127.0.0.1"));
    }
}
