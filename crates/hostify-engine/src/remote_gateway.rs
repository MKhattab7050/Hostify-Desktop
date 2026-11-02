//! Separate loopback listener for remote access.
use crate::{ai::AiService, gateway};
use bytes::Bytes;
use chrono::Utc;
use http_body_util::{BodyExt, Full, LengthLimitError, Limited};
use hyper::{Method, Request, Response, StatusCode, body::Incoming, header, service::service_fn};
use hyper_util::rt::{TokioIo, TokioTimer};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    convert::Infallible,
    net::Ipv4Addr,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use subtle::ConstantTimeEq;
use tokio::{net::TcpListener, sync::Semaphore};
use tokio_util::sync::CancellationToken;
include!(concat!(env!("OUT_DIR"), "/remote_assets.rs"));
const TIMEOUT: Duration = Duration::from_secs(10);
const DUMMY: &str = "$argon2id$v=19$m=19456,t=2,p=1$c29tZXNhbHQxMjM0NTY3OA$QdV2WlHBUarF8nyq2YgMQK3Fnkd5thKk5Mu9JYpO+qA";
pub fn web_assets_present() -> bool {
    ASSETS.iter().any(|(p, _, _)| *p == "/remote.html")
}
#[derive(Clone)]
pub struct RemoteOptions {
    pub hostname: String,
    pub port: u16,
    pub marker_nonce: Option<String>,
    #[cfg(any(test, feature = "remote-dev"))]
    pub dev_http: bool,
}
impl RemoteOptions {
    fn dev(&self) -> bool {
        #[cfg(any(test, feature = "remote-dev"))]
        {
            self.dev_http
        }
        #[cfg(not(any(test, feature = "remote-dev")))]
        {
            false
        }
    }
}
#[derive(Default)]
struct Inner {
    state: gateway::GatewayState,
    cancel: Option<CancellationToken>,
    task: Option<tokio::task::JoinHandle<()>>,
    budget: Option<(Instant, u32)>,
    clients: HashMap<String, (Instant, u32, Option<Instant>)>,
    last_audit: Option<Instant>,
}
pub struct RemoteGateway {
    pub(crate) turns: crate::ai_remote_turn::WebTurns,
    inner: Arc<Mutex<Inner>>,
    lock: tokio::sync::Mutex<()>,
    api: Arc<Mutex<gateway::Inner>>,
    hashing: Arc<Semaphore>,
}
impl Default for RemoteGateway {
    fn default() -> Self {
        Self::new()
    }
}
impl RemoteGateway {
    pub fn new() -> Self {
        Self {
            turns: Default::default(),
            inner: Arc::new(Mutex::new(Inner::default())),
            lock: tokio::sync::Mutex::new(()),
            api: Arc::new(Mutex::new(gateway::Inner::default())),
            hashing: Arc::new(Semaphore::new(2)),
        }
    }
    pub async fn start(
        &self,
        service: Arc<AiService>,
        options: RemoteOptions,
    ) -> gateway::GatewayState {
        let _guard = self.lock.lock().await;
        service.gateway.attach_remote(&self.api);
        self.stop_inner().await;
        if !options.dev()
            && (options.hostname.is_empty()
                || !options.hostname.is_ascii()
                || options.hostname.contains([':', '/', '\\', ' ', '@'])
                || options.hostname.eq_ignore_ascii_case("localhost"))
        {
            if let Ok(mut i) = self.inner.lock() {
                i.state.error = Some(("invalid_input".into(), "Invalid remote hostname.".into()));
            }
            return self.state();
        }
        let listener = match TcpListener::bind((Ipv4Addr::LOCALHOST, options.port)).await {
            Ok(l) if options.port != 0 => l,
            result => {
                let code = match result {
                    Ok(_) => "invalid_input",
                    Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => "port_in_use",
                    Err(_) => "listener_failed",
                };
                if let Ok(mut i) = self.inner.lock() {
                    i.state.error =
                        Some((code.into(), "The remote listener could not start.".into()));
                }
                return self.state();
            }
        };
        let cancel = CancellationToken::new();
        if let Ok(mut i) = self.inner.lock() {
            i.state = gateway::GatewayState {
                running: true,
                port: Some(options.port),
                error: None,
                active_requests: 0,
            };
            i.cancel = Some(cancel.clone());
        }
        let inner = self.inner.clone();
        let api = self.api.clone();
        let hashing = self.hashing.clone();
        let task = tokio::spawn(async move {
            let permits = Arc::new(Semaphore::new(64));
            loop {
                let socket = tokio::select! { _ = cancel.cancelled() => break, r = listener.accept() => match r { Ok((s,_)) => s, Err(_) => { tokio::time::sleep(Duration::from_millis(100)).await; continue } } };
                let Ok(permit) = permits.clone().try_acquire_owned() else {
                    continue;
                };
                let (svc, i, a, h, o, c) = (
                    service.clone(),
                    inner.clone(),
                    api.clone(),
                    hashing.clone(),
                    options.clone(),
                    cancel.clone(),
                );
                tokio::spawn(async move {
                    let _permit = permit;
                    let request_cancel = c.clone();
                    let f = service_fn(move |mut req: Request<Incoming>| {
                        req.extensions_mut().insert(request_cancel.clone());
                        handle(req, svc.clone(), i.clone(), a.clone(), h.clone(), o.clone())
                    });
                    let mut b = hyper::server::conn::http1::Builder::new();
                    b.timer(TokioTimer::new()).header_read_timeout(TIMEOUT);
                    let conn = b.serve_connection(TokioIo::new(socket), f);
                    tokio::select! { _ = c.cancelled() => {}, _ = conn => {} }
                });
            }
        });
        if let Ok(mut i) = self.inner.lock() {
            i.task = Some(task);
        }
        self.state()
    }
    async fn stop_inner(&self) {
        let task = if let Ok(mut i) = self.inner.lock() {
            if let Some(c) = i.cancel.take() {
                c.cancel();
            }
            i.state = gateway::GatewayState::default();
            i.task.take()
        } else {
            None
        };
        if let Some(t) = task {
            let _ = t.await;
        }
    }
    pub async fn stop(&self) {
        let _guard = self.lock.lock().await;
        self.turns.cancel_all();
        if let Ok(api) = self.api.lock() {
            api.cancel_requests();
        }
        self.stop_inner().await;
    }
    pub fn state(&self) -> gateway::GatewayState {
        let mut state = self
            .inner
            .lock()
            .map(|i| i.state.clone())
            .unwrap_or_default();
        state.active_requests = self.api.lock().map_or(0, |api| api.active_requests());
        state
    }
    // R3 will register session-owned turns here.
    pub fn cancel_session(&self, id: &str) {
        self.turns.cancel_session(id);
    }
    pub fn cancel_all(&self) {
        self.turns.cancel_all();
    }
}
fn response(status: StatusCode, body: Value) -> gateway::Out {
    let mut r = Response::new(Full::new(Bytes::from(body.to_string())).boxed_unsync());
    *r.status_mut() = status;
    r.headers_mut().insert(
        header::CONTENT_TYPE,
        header::HeaderValue::from_static("application/json"),
    );
    r
}
fn fail(status: StatusCode, code: &str, id: &str) -> gateway::Out {
    let kind = match status.as_u16() {
        401 => "authentication_error",
        403 => "permission_error",
        429 => "rate_limit_error",
        500..=599 => "server_error",
        _ => "invalid_request_error",
    };
    response(
        status,
        json!({"error":{"message":"The request could not be completed.","type":kind,"code":code,"requestId":id}}),
    )
}
fn retry(code: &str, id: &str, seconds: u64) -> gateway::Out {
    let mut r = fail(StatusCode::TOO_MANY_REQUESTS, code, id);
    if let Ok(v) = header::HeaderValue::from_str(&seconds.max(1).to_string()) {
        r.headers_mut().insert(header::RETRY_AFTER, v);
    }
    r
}
fn single<'a>(r: &'a Request<Incoming>, name: header::HeaderName) -> Option<&'a str> {
    let mut h = r.headers().get_all(name).iter();
    let v = h.next()?.to_str().ok()?;
    if h.next().is_some() { None } else { Some(v) }
}
fn cookie(r: &Request<Incoming>, dev: bool) -> Option<String> {
    let name = if dev {
        "hostify_dev_session"
    } else {
        "__Host-hostify_session"
    };
    let mut found = None;
    for h in r.headers().get_all(header::COOKIE) {
        let s = h.to_str().ok()?;
        for p in s.split(';') {
            if let Some((k, v)) = p.trim().split_once('=') {
                if k == name {
                    if found.is_some() {
                        return None;
                    }
                    found = Some(v.to_owned());
                }
            }
        }
    }
    found
}
fn decode_query(input: &str) -> Option<String> {
    let mut out = Vec::with_capacity(input.len());
    let b = input.as_bytes();
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b'%' => {
                if i + 2 >= b.len() {
                    return None;
                }
                let digit = |c: u8| -> Option<u8> {
                    match c {
                        b'0'..=b'9' => Some(c - b'0'),
                        b'a'..=b'f' => Some(c - b'a' + 10),
                        b'A'..=b'F' => Some(c - b'A' + 10),
                        _ => None,
                    }
                };
                out.push(digit(b[i + 1])? * 16 + digit(b[i + 2])?);
                i += 3;
            }
            c => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8(out).ok()
}
fn session_json(s: &Value) -> Value {
    json!({"id":s["id"],"deviceLabel":s["deviceLabel"],"createdAt":s["createdAt"],"lastSeenAt":s["lastSeenAt"],"expiresAt":s["expiresAt"]})
}
fn budget(inner: &Arc<Mutex<Inner>>) -> bool {
    let Ok(mut i) = inner.lock() else {
        return false;
    };
    let now = Instant::now();
    let b = i.budget.get_or_insert((now, 0));
    if now.duration_since(b.0) >= Duration::from_secs(60) {
        *b = (now, 0);
    }
    if b.1 >= 120 {
        false
    } else {
        b.1 += 1;
        true
    }
}
fn allowed_origin(r: &Request<Incoming>, o: &RemoteOptions) -> bool {
    let host = single(r, header::HOST).unwrap_or("");
    let expected = if o.dev() {
        format!("http://{host}")
    } else {
        format!("https://{}", o.hostname)
    };
    single(r, header::ORIGIN) == Some(expected.as_str())
}
fn is_json(r: &Request<Incoming>) -> bool {
    single(r, header::CONTENT_TYPE)
        .and_then(|v| v.split(';').next())
        .is_some_and(|v| v.trim().eq_ignore_ascii_case("application/json"))
}
async fn body(r: Request<Incoming>, max: usize, id: &str) -> Result<Value, gateway::Out> {
    match tokio::time::timeout(TIMEOUT, Limited::new(r.into_body(), max).collect()).await {
        Err(_) => Err(fail(StatusCode::REQUEST_TIMEOUT, "request_timeout", id)),
        Ok(Err(e)) if e.downcast_ref::<LengthLimitError>().is_some() => {
            Err(fail(StatusCode::PAYLOAD_TOO_LARGE, "body_too_large", id))
        }
        Ok(Err(_)) => Err(fail(StatusCode::BAD_REQUEST, "invalid_input", id)),
        Ok(Ok(b)) => serde_json::from_slice(&b.to_bytes())
            .map_err(|_| fail(StatusCode::BAD_REQUEST, "invalid_input", id)),
    }
}
fn set_cookie(r: &mut gateway::Out, token: &str, dev: bool, age: u64) {
    let name = if dev {
        "hostify_dev_session"
    } else {
        "__Host-hostify_session"
    };
    let secure = if dev { "" } else { " Secure;" };
    if let Ok(v) = header::HeaderValue::from_str(&format!(
        "{name}={token};{secure} HttpOnly; SameSite=Strict; Path=/; Max-Age={age}"
    )) {
        r.headers_mut().insert(header::SET_COOKIE, v);
    }
}
fn device(r: &Request<Incoming>) -> String {
    let ua = single(r, header::USER_AGENT).unwrap_or("");
    let browser = if ua.contains("Edg/") {
        "Edge"
    } else if ua.contains("Firefox/") {
        "Firefox"
    } else if ua.contains("Chrome/") {
        "Chrome"
    } else if ua.contains("Safari/") {
        "Safari"
    } else {
        return "Unknown device".into();
    };
    let os = if ua.contains("Android") {
        "Android"
    } else if ua.contains("iPhone") || ua.contains("iPad") {
        "iOS"
    } else if ua.contains("Windows") {
        "Windows"
    } else if ua.contains("Mac OS") {
        "macOS"
    } else if ua.contains("Linux") {
        "Linux"
    } else {
        return browser.into();
    };
    format!("{browser} on {os}")
}
async fn handle(
    r: Request<Incoming>,
    svc: Arc<AiService>,
    inner: Arc<Mutex<Inner>>,
    api: Arc<Mutex<gateway::Inner>>,
    hashing: Arc<Semaphore>,
    o: RemoteOptions,
) -> Result<gateway::Out, Infallible> {
    let id = format!("req_{}", uuid::Uuid::new_v4().simple());
    let path = r.uri().path().to_owned();
    let host = single(&r, header::HOST);
    let valid = if o.dev() {
        host == Some(format!("127.0.0.1:{}", o.port).as_str())
            || host == Some(format!("localhost:{}", o.port).as_str())
    } else {
        host == Some(o.hostname.as_str()) && !o.hostname.contains(':') && !o.hostname.contains('/')
    };
    let api_path = path.starts_with("/web/api/") || path.starts_with("/v1/");
    let mut out = if !valid {
        fail(StatusCode::MISDIRECTED_REQUEST, "invalid_host", &id)
    } else if path.starts_with("/v1/") {
        if r.headers().contains_key(header::ORIGIN) {
            fail(StatusCode::FORBIDDEN, "origin_not_allowed", &id)
        } else {
            let out = gateway::route(r, svc.clone(), api, &id).await;
            if out.status() == StatusCode::UNAUTHORIZED {
                let audit = if let Ok(mut i) = inner.lock() {
                    let now = Instant::now();
                    if i.last_audit
                        .is_none_or(|t| now.duration_since(t) >= Duration::from_secs(60))
                    {
                        i.last_audit = Some(now);
                        true
                    } else {
                        false
                    }
                } else {
                    false
                };
                if audit {
                    let _ = svc
                        .work(|db| {
                            db.remote_audit_add("api_auth_failure", "", Utc::now())?;
                            Ok(Value::Null)
                        })
                        .await;
                }
                if !budget(&inner) {
                    retry("too_many_requests", &id, 60)
                } else {
                    out
                }
            } else {
                out
            }
        }
    } else {
        route(r, svc, inner, hashing, &o, &id).await
    };
    let h = out.headers_mut();
    if let Ok(v) = header::HeaderValue::from_str(&id) {
        h.insert("x-request-id", v);
    }
    h.insert(
        "x-content-type-options",
        header::HeaderValue::from_static("nosniff"),
    );
    h.insert(
        "referrer-policy",
        header::HeaderValue::from_static("no-referrer"),
    );
    h.insert("x-frame-options", header::HeaderValue::from_static("DENY"));
    if !o.dev() {
        h.insert(
            header::STRICT_TRANSPORT_SECURITY,
            header::HeaderValue::from_static("max-age=86400"),
        );
    }
    if api_path {
        h.insert(
            header::CACHE_CONTROL,
            header::HeaderValue::from_static("no-store"),
        );
    }
    Ok(out)
}
async fn conversation_detail(svc: &AiService, cid: String) -> anyhow::Result<Value> {
    let lookup = cid.clone();
    let mut value = svc
        .work(move |db| {
            let Some(mut d) = db.get_conversation("owner", &lookup)? else {
                return Ok(Value::Null);
            };
            let c = db.remote_config()?;
            let reason = if let Some(aid) = &d.conversation.assistant_id {
                if !c.web_assistant_ids.contains(aid) {
                    Some("assistant_not_allowed")
                } else if db
                    .assistant("owner", aid)?
                    .is_none_or(|a| a["publishedVersion"].is_null())
                {
                    Some("assistant_unavailable")
                } else {
                    None
                }
            } else if !c.plain_chat {
                Some("plain_chat_off")
            } else {
                None
            };
            let truncated = d.messages.len() > 200;
            if truncated {
                d.messages.drain(..d.messages.len() - 200);
            }
            let mut v = serde_json::to_value(d)?;
            if let Some(messages) = v["messages"].as_array_mut() {
                for message in messages {
                    let refs = crate::ai_gateway_turn::references(message.get("retrieval"));
                    if let Some(obj) = message.as_object_mut() {
                        obj.remove("retrieval");
                        obj.insert("references".into(), refs);
                    }
                }
            }
            v["truncated"] = json!(truncated);
            v["canSend"] = json!(reason.is_none());
            v["sendBlockedReason"] = json!(reason);
            Ok(v)
        })
        .await?;
    if !value.is_null() {
        value["activeRequestId"] = json!(
            svc.active_turns
                .lock()
                .ok()
                .and_then(|turns| turns.get(&("owner".to_owned(), cid)).cloned())
        );
    }
    Ok(value)
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Login {
    password: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Create {
    assistant_id: Option<String>,
    title: Option<String>,
}
async fn route(
    r: Request<Incoming>,
    svc: Arc<AiService>,
    inner: Arc<Mutex<Inner>>,
    hashing: Arc<Semaphore>,
    o: &RemoteOptions,
    id: &str,
) -> gateway::Out {
    let path = r.uri().path().to_owned();
    let parts: Vec<_> = path.trim_start_matches('/').split('/').collect();
    if r.method() == Method::GET && path == "/healthz" {
        return response(StatusCode::OK, json!({"status":"ok"}));
    }
    if r.method() == Method::GET
        && parts.len() == 3
        && parts[0] == ".well-known"
        && parts[1] == "hostify-remote"
        && o.marker_nonce.as_deref() == Some(parts[2])
    {
        let mut out =
            Response::new(Full::new(Bytes::copy_from_slice(parts[2].as_bytes())).boxed_unsync());
        out.headers_mut().insert(
            header::CONTENT_TYPE,
            header::HeaderValue::from_static("text/plain"),
        );
        return out;
    }
    if r.method() == Method::GET
        && (path == "/" || path == "/manifest.webmanifest" || path.starts_with("/assets/"))
    {
        let target = if path == "/" {
            "/remote.html"
        } else {
            path.as_str()
        };
        if let Some((_, mime, bytes)) = ASSETS.iter().find(|(p, _, _)| *p == target) {
            let mut out = Response::new(Full::new(Bytes::from_static(bytes)).boxed_unsync());
            if let Ok(v) = header::HeaderValue::from_str(mime) {
                out.headers_mut().insert(header::CONTENT_TYPE, v);
            }
            if path == "/" {
                out.headers_mut().insert(
                    header::CACHE_CONTROL,
                    header::HeaderValue::from_static("no-cache"),
                );
            } else if path.starts_with("/assets/")
                && path.rsplit('/').next().is_some_and(|name| {
                    name.rsplit_once('.')
                        .and_then(|(stem, _)| stem.rsplit_once('-'))
                        .is_some_and(|(_, hash)| {
                            hash.len() >= 8
                                && hash.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
                        })
                })
            {
                out.headers_mut().insert(
                    header::CACHE_CONTROL,
                    header::HeaderValue::from_static("public, max-age=31536000, immutable"),
                );
            }
            if mime.starts_with("text/html") {
                out.headers_mut().insert(header::CONTENT_SECURITY_POLICY,header::HeaderValue::from_static("default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self' data:; font-src 'self'; connect-src 'self'; manifest-src 'self'; base-uri 'none'; form-action 'self'; frame-ancestors 'none'"));
            }
            return out;
        }
        return if path == "/" && !web_assets_present() {
            fail(StatusCode::SERVICE_UNAVAILABLE, "web_assets_missing", id)
        } else {
            fail(StatusCode::NOT_FOUND, "not_found", id)
        };
    }
    let known = matches!(
        (r.method(), parts.as_slice()),
        (&Method::POST, ["web", "api", "login" | "logout"])
            | (
                &Method::GET,
                [
                    "web",
                    "api",
                    "session" | "sessions" | "assistants" | "conversations"
                ]
            )
            | (&Method::POST, ["web", "api", "conversations"])
            | (&Method::GET, ["web", "api", "conversations", _])
            | (&Method::POST, ["web", "api", "sessions", "revoke-all"])
            | (&Method::POST, ["web", "api", "sessions", _, "revoke"])
            | (
                &Method::POST,
                ["web", "api", "conversations", _, "messages"]
            )
            | (&Method::POST, ["web", "api", "requests", _, "cancel"])
    );
    if !known || parts.iter().any(|s| s.len() > 128) {
        if path.starts_with("/web/api/") {
            let token = cookie(&r, o.dev());
            let authenticated = if let Some(token) = token {
                svc.work(move |db| {
                    Ok(json!(
                        db.remote_session_authenticate(&token, Utc::now())?
                            .is_some()
                    ))
                })
                .await
                .ok()
                .and_then(|v| v.as_bool())
                .unwrap_or(false)
            } else {
                false
            };
            if !authenticated && !budget(&inner) {
                return retry("too_many_requests", id, 60);
            }
        }
        return fail(StatusCode::NOT_FOUND, "not_found", id);
    }
    if path == "/web/api/login" {
        if !budget(&inner) {
            return retry("too_many_requests", id, 60);
        }
        if !allowed_origin(&r, o) {
            return fail(StatusCode::FORBIDDEN, "origin_not_allowed", id);
        }
        if !is_json(&r) {
            return fail(
                StatusCode::UNSUPPORTED_MEDIA_TYPE,
                "unsupported_media_type",
                id,
            );
        }
        let client = single(&r, header::HeaderName::from_static("cf-connecting-ip"))
            .and_then(|s| s.parse::<std::net::IpAddr>().ok())
            .map(|v| v.to_string())
            .unwrap_or_else(|| "unknown".into());
        let label = device(&r);
        let old = cookie(&r, o.dev());
        let data = match body(r, 4096, id).await {
            Ok(v) => v,
            Err(e) => return e,
        };
        let login: Login = match serde_json::from_value(data) {
            Ok(v) => v,
            Err(_) => return fail(StatusCode::BAD_REQUEST, "invalid_input", id),
        };
        let locked = svc
            .work(|db| Ok(json!(db.remote_login_check(Utc::now())?)))
            .await;
        match locked {
            Ok(v) if v.as_u64().is_some() => {
                return retry("login_limited", id, v.as_u64().unwrap_or(900));
            }
            Err(_) => return fail(StatusCode::INTERNAL_SERVER_ERROR, "internal", id),
            _ => {}
        }
        let limited = if let Ok(mut i) = inner.lock() {
            let now = Instant::now();
            i.clients.retain(|_, v| {
                now.duration_since(v.0) < Duration::from_secs(900) || v.2.is_some_and(|t| t > now)
            });
            i.clients
                .get(&client)
                .and_then(|v| v.2)
                .is_some_and(|t| t > now)
        } else {
            true
        };
        if limited {
            return retry("login_limited", id, 900);
        }
        let Ok(_permit) = hashing.try_acquire() else {
            return retry("login_busy", id, 1);
        };
        let hash = match svc.work(|db| Ok(json!(db.remote_owner_hash()?))).await {
            Ok(v) => v.as_str().map(str::to_owned),
            Err(_) => return fail(StatusCode::INTERNAL_SERVER_ERROR, "internal", id),
        };
        let expected_hash = hash.clone();
        let exists = hash.is_some();
        let verified = tokio::task::spawn_blocking(move || {
            hostify_ai::remote::verify_password(hash.as_deref().unwrap_or(DUMMY), &login.password)
        })
        .await
        .unwrap_or(false)
            && exists;
        if !verified {
            if let Ok(mut i) = inner.lock() {
                let now = Instant::now();
                if i.clients.len() >= 1024 && !i.clients.contains_key(&client) {
                    if let Some(k) = i
                        .clients
                        .iter()
                        .min_by_key(|(_, v)| v.0)
                        .map(|(k, _)| k.clone())
                    {
                        i.clients.remove(&k);
                    }
                }
                let v = i.clients.entry(client).or_insert((now, 0, None));
                if now.duration_since(v.0) >= Duration::from_secs(900) {
                    *v = (now, 0, None);
                }
                v.1 += 1;
                if v.1 >= 5 {
                    v.2 = Some(now + Duration::from_secs(900));
                }
            }
            let _ = svc
                .work(|db| {
                    db.remote_login_failure(Utc::now())?;
                    db.remote_audit_add("login_failure", "", Utc::now())?;
                    Ok(Value::Null)
                })
                .await;
            return fail(StatusCode::UNAUTHORIZED, "invalid_credentials", id);
        }
        let created=svc.work(move |db| { if db.remote_owner_hash()? != expected_hash { return Err(crate::ai::error("invalid_credentials", "The password changed during login.")); } let now=Utc::now(); let previous=db.remote_sessions(now)?; if let Some(token)=old { if let Some(s)=db.remote_session_authenticate(&token,now)? { db.remote_session_revoke(&s.id,now)?; } } let s=db.remote_session_create(&label,now)?; let current=db.remote_sessions(now)?; let revoked:Vec<String>=previous.iter().filter(|old| !current.iter().any(|new|new["id"]==old["id"])).filter_map(|v|v["id"].as_str().map(str::to_owned)).collect(); db.remote_login_success(now)?; db.remote_audit_add("login_success","",now)?; Ok(json!({"revokedIds":revoked,"token":s.token,"csrfToken":s.csrf_token,"session":{"id":s.id,"deviceLabel":label,"createdAt":s.created_at,"lastSeenAt":s.created_at,"expiresAt":s.expires_at}})) }).await;
        return match created {
            Ok(v) => {
                if let Some(ids) = v["revokedIds"].as_array() {
                    for id in ids.iter().filter_map(Value::as_str) {
                        svc.remote.cancel_session(id);
                    }
                }
                let mut out = response(
                    StatusCode::OK,
                    json!({"csrfToken":v["csrfToken"],"session":v["session"]}),
                );
                if let Some(token) = v["token"].as_str() {
                    set_cookie(&mut out, token, o.dev(), 2592000);
                }
                out
            }
            Err(_) => fail(StatusCode::INTERNAL_SERVER_ERROR, "internal", id),
        };
    }
    let token = cookie(&r, o.dev());
    let session = if let Some(token) = token {
        svc.work(move |db| { Ok(match db.remote_session_authenticate(&token,Utc::now())? { Some(s)=>json!({"id":s.id,"csrfToken":s.csrf_token,"deviceLabel":s.device_label,"createdAt":s.created_at,"lastSeenAt":s.last_seen_at,"expiresAt":s.expires_at}),None=>Value::Null }) }).await.ok().unwrap_or(Value::Null)
    } else {
        Value::Null
    };
    if session.is_null() {
        if !budget(&inner) {
            return retry("too_many_requests", id, 60);
        }
        return fail(StatusCode::UNAUTHORIZED, "session_required", id);
    }
    if r.method() == Method::POST {
        if !allowed_origin(&r, o) {
            return fail(StatusCode::FORBIDDEN, "origin_not_allowed", id);
        }
        let csrf = single(&r, header::HeaderName::from_static("x-hostify-csrf")).unwrap_or("");
        let expected = session["csrfToken"].as_str().unwrap_or("");
        if !bool::from(csrf.as_bytes().ct_eq(expected.as_bytes())) {
            return fail(StatusCode::FORBIDDEN, "csrf_failed", id);
        }
        if !is_json(&r) {
            return fail(
                StatusCode::UNSUPPORTED_MEDIA_TYPE,
                "unsupported_media_type",
                id,
            );
        }
    }
    let sid = session["id"].as_str().unwrap_or("").to_owned();
    match parts.as_slice() {
        ["web","api","session"] => response(StatusCode::OK,json!({"csrfToken":session["csrfToken"],"session":session_json(&session),"limits":{"absoluteDays":30,"idleDays":7}})),
        ["web","api","sessions"] => match svc.work(move |db| { let mut list=db.remote_sessions(Utc::now())?; for s in &mut list { s["current"]=json!(s["id"].as_str()==Some(&sid)); } Ok(json!(list)) }).await { Ok(v)=>response(StatusCode::OK,v),Err(_)=>fail(StatusCode::INTERNAL_SERVER_ERROR,"internal",id) },
        ["web","api","logout"] | ["web","api","sessions","revoke-all"] | ["web","api","sessions",_,"revoke"] => { let all=path.ends_with("revoke-all"); let target=if parts.len()==5 { parts[3].to_owned() } else { sid.clone() }; let current=all || target==sid; let cancel_target=target.clone(); let result=svc.work(move |db| { if all { db.remote_sessions_revoke_all(Utc::now())?; } else { db.remote_session_revoke(&target,Utc::now())?; } Ok(json!({"ok":true})) }).await; match result { Ok(v)=>{ if all { svc.remote.cancel_all(); } else { svc.remote.cancel_session(&cancel_target); } let mut out=response(StatusCode::OK,v); if current { set_cookie(&mut out,"",o.dev(),0); } out },Err(_)=>fail(StatusCode::INTERNAL_SERVER_ERROR,"internal",id) } },
        ["web","api","assistants"] => match svc.work(|db| { let c=db.remote_config()?; let mut out=Vec::new(); for aid in c.web_assistant_ids { if let Some(a)=db.assistant("owner",&aid)? { if !a["publishedVersion"].is_null() { out.push(json!({"id":a["id"],"name":a["name"],"description":a["description"],"publishedVersion":a["publishedVersion"]})); } } } Ok(json!(out)) }).await { Ok(v)=>response(StatusCode::OK,v),Err(_)=>fail(StatusCode::INTERNAL_SERVER_ERROR,"internal",id) },
        ["web","api","conversations"] if r.method()==Method::GET => { let query=r.uri().query().unwrap_or(""); let mut q=None; let mut limit=100usize; for part in query.split('&') { if let Some((k,v))=part.split_once('=') { if k=="query" { q=decode_query(v); if q.is_none() { return fail(StatusCode::BAD_REQUEST,"invalid_input",id); } } if k=="limit" { limit=v.parse::<usize>().unwrap_or(100).clamp(1,100); } } } if q.as_ref().is_some_and(|s|s.chars().count()>200) { return fail(StatusCode::BAD_REQUEST,"invalid_input",id); } match svc.work(move |db| { let mut list=db.list_conversations("owner",q.as_deref())?; list.truncate(limit); Ok(json!(list)) }).await { Ok(v)=>response(StatusCode::OK,v),Err(_)=>fail(StatusCode::INTERNAL_SERVER_ERROR,"internal",id) } },
        ["web","api","conversations",cid] if r.method()==Method::GET => { match conversation_detail(&svc,cid.to_string()).await { Ok(v) if v.is_null()=>fail(StatusCode::NOT_FOUND,"not_found",id),Ok(v)=>response(StatusCode::OK,v),Err(_)=>fail(StatusCode::INTERNAL_SERVER_ERROR,"internal",id) } },
        ["web","api","conversations"] => { let data=match body(r,4096,id).await { Ok(v)=>v,Err(e)=>return e }; let c: Create=match serde_json::from_value(data) { Ok(v)=>v,Err(_)=>return fail(StatusCode::BAD_REQUEST,"invalid_input",id) }; if c.title.as_ref().is_some_and(|t|t.chars().count()>200) { return fail(StatusCode::BAD_REQUEST,"invalid_input",id); } match svc.work(move |db| { let config=db.remote_config()?; let assistant=if let Some(aid)=c.assistant_id { if !config.web_assistant_ids.contains(&aid) { return Ok(json!({"denied":true})); } match db.assistant("owner",&aid)? { Some(a) if a["publishedVersion"].as_i64().is_some()=>Some((aid,a)),_=>return Ok(json!({"denied":true})) } } else if !config.plain_chat { return Ok(json!({"denied":true})); } else { None }; let selected=if let Some((aid,a))=assistant { let version=a["publishedVersion"].as_i64().unwrap_or_default(); let version_data=db.assistant_version("owner",&aid,version)?; match version_data.and_then(|v|v["config"]["model"].as_str().map(str::to_owned)) { Some(model)=>Some((aid,version,model)), None=>return Ok(json!({"denied":true})) } } else { None }; let cid=uuid::Uuid::new_v4().to_string(); db.create_conversation("owner",&cid,c.title.as_deref().unwrap_or("New conversation"),None)?; if let Some((aid,version,model))=selected { db.set_conversation_assistant("owner",&cid,&aid,version,&model)?; } Ok(json!(cid)) }).await { Ok(v) if v.get("denied").is_some()=>fail(StatusCode::FORBIDDEN,"not_permitted",id),Ok(v)=>match v.as_str() { Some(cid)=>match conversation_detail(&svc,cid.to_owned()).await { Ok(detail)=>response(StatusCode::CREATED,detail),Err(_)=>fail(StatusCode::INTERNAL_SERVER_ERROR,"internal",id) },None=>fail(StatusCode::INTERNAL_SERVER_ERROR,"internal",id) },Err(_)=>fail(StatusCode::INTERNAL_SERVER_ERROR,"internal",id) } },
        // R3 replaces these unavailable turn endpoints.
        ["web","api","conversations",cid,"messages"] => { let session_id=session["id"].as_str().unwrap_or("").to_owned(); let cid=cid.to_string(); let listener_cancel=match r.extensions().get::<CancellationToken>().cloned() { Some(c)=>c, None=>return fail(StatusCode::SERVICE_UNAVAILABLE,"remote_disabled",id) }; let data=match body(r,262144,id).await { Ok(v)=>v,Err(e)=>return e }; crate::ai_remote_turn::web_send(&svc,&session_id,&cid,data,id,listener_cancel).await },
        ["web","api","requests",target,"cancel"] => response(StatusCode::OK,json!({"cancelled":svc.remote.turns.cancel_request(target)})),
        _=>fail(StatusCode::NOT_FOUND,"not_found",id),
    }
}
