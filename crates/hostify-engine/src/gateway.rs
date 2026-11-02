//! Loopback-only AI gateway. See docs/AI_COORDINATION.md, Milestone 4 contract.
//! Release builds abort on panic, so nothing here may unwrap request data.
use crate::{
    ai::AiService,
    ai_gateway_turn::{CompletionRequest, CompletionTarget, TURN_CHANNEL, TurnEvent, public_error},
};
use bytes::Bytes;
use futures_util::stream;
use hostify_ai::{
    GatewayConfig,
    api_keys::AuthenticatedKey,
    runtime::{OllamaAdapter, RuntimeAdapter},
};
use http_body_util::{
    BodyExt, Full, LengthLimitError, Limited, StreamBody, combinators::UnsyncBoxBody,
};
use hyper::{
    Method, Request, Response, StatusCode,
    body::{Frame, Incoming},
    header,
    service::service_fn,
};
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
use tokio::{
    net::TcpListener,
    sync::{Semaphore, mpsc},
};
use tokio_util::sync::CancellationToken;

const MAX_BODY: usize = 1024 * 1024;
const MAX_CONNECTIONS: usize = 64;
const READ_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_USER_FIELD: usize = 256;

#[derive(Debug, Clone, Default)]
pub struct GatewayState {
    pub running: bool,
    pub port: Option<u16>,
    pub error: Option<(String, String)>,
    pub active_requests: usize,
}
struct Tracked {
    key: String,
    principal: String,
    token: CancellationToken,
}
#[derive(Default)]
pub(crate) struct Inner {
    state: GatewayState,
    cancel: Option<CancellationToken>,
    requests: HashMap<String, Tracked>,
    buckets: HashMap<String, (f64, Instant)>,
    task: Option<tokio::task::JoinHandle<()>>,
}
impl Inner {
    pub(crate) fn cancel_requests(&self) {
        for request in self.requests.values() {
            request.token.cancel();
        }
    }
    pub(crate) fn active_requests(&self) -> usize {
        self.requests.len()
    }
}
#[derive(Default)]
pub struct Gateway {
    inner: Arc<Mutex<Inner>>,
    apply_lock: tokio::sync::Mutex<()>,
    remote_inner: Mutex<Option<std::sync::Weak<Mutex<Inner>>>>,
}
impl Gateway {
    pub fn new() -> Self {
        Self::default()
    }
    /// Stops any current listener, then starts this configuration. A failure is recorded in the
    /// state and leaves the gateway stopped. It never affects the engine.
    pub async fn apply(&self, service: Arc<AiService>, config: GatewayConfig) -> GatewayState {
        let _lock = self.apply_lock.lock().await;
        self.stop_inner().await;
        if !config.enabled {
            return self.state();
        }
        let listener = match TcpListener::bind((Ipv4Addr::LOCALHOST, config.port)).await {
            Ok(listener) if config.port != 0 => listener,
            Ok(_) => {
                self.record_failure("invalid_input", "The port must not be zero.");
                return self.state();
            }
            Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => {
                self.record_failure("port_in_use", "Another program is using this port.");
                return self.state();
            }
            Err(_) => {
                self.record_failure("listener_failed", "The gateway could not start listening.");
                return self.state();
            }
        };
        let cancel = CancellationToken::new();
        if let Ok(mut inner) = self.inner.lock() {
            inner.state = GatewayState {
                running: true,
                port: Some(config.port),
                error: None,
                active_requests: 0,
            };
            inner.cancel = Some(cancel.clone());
        }
        let inner = self.inner.clone();
        let task = tokio::spawn(async move {
            let permits = Arc::new(Semaphore::new(MAX_CONNECTIONS));
            loop {
                let socket = tokio::select! {
                    _ = cancel.cancelled() => break,
                    result = listener.accept() => match result {
                        Ok((socket, _)) => socket,
                        // Usually out of handles for a moment. Stopping here would end the listener for good.
                        Err(_) => {
                            tokio::time::sleep(Duration::from_millis(100)).await;
                            continue;
                        }
                    },
                };
                let Ok(permit) = permits.clone().try_acquire_owned() else {
                    continue;
                };
                let (service, inner, config, cancel) = (
                    service.clone(),
                    inner.clone(),
                    config.clone(),
                    cancel.clone(),
                );
                tokio::spawn(async move {
                    let _permit = permit;
                    let handler = service_fn(move |request| {
                        handle(request, service.clone(), inner.clone(), config.clone())
                    });
                    let mut builder = hyper::server::conn::http1::Builder::new();
                    builder
                        .timer(TokioTimer::new())
                        .header_read_timeout(READ_TIMEOUT);
                    let connection = builder.serve_connection(TokioIo::new(socket), handler);
                    // Dropping the connection drops its requests, whose guards cancel the work.
                    tokio::select! { _ = cancel.cancelled() => {}, _ = connection => {} }
                });
            }
        });
        if let Ok(mut inner) = self.inner.lock() {
            inner.task = Some(task);
        }
        self.state()
    }
    fn record_failure(&self, code: &str, message: &str) {
        if let Ok(mut inner) = self.inner.lock() {
            inner.state.error = Some((code.into(), message.into()));
        }
    }
    pub fn state(&self) -> GatewayState {
        self.inner
            .lock()
            .map(|i| {
                let mut s = i.state.clone();
                s.active_requests = i.requests.len();
                s
            })
            .unwrap_or_default()
    }
    pub(crate) fn attach_remote(&self, inner: &Arc<Mutex<Inner>>) {
        if let Ok(mut remote) = self.remote_inner.lock() {
            *remote = Some(Arc::downgrade(inner));
        }
    }
    pub fn cancel_key(&self, key_id: &str) {
        if let Some(remote) = self
            .remote_inner
            .lock()
            .ok()
            .and_then(|r| r.as_ref().and_then(std::sync::Weak::upgrade))
        {
            if let Ok(inner) = remote.lock() {
                for tracked in inner.requests.values().filter(|t| t.key == key_id) {
                    tracked.token.cancel();
                }
            }
        }
        if let Ok(inner) = self.inner.lock() {
            for tracked in inner.requests.values().filter(|t| t.key == key_id) {
                tracked.token.cancel();
            }
        }
    }
    async fn stop_inner(&self) {
        let task = if let Ok(mut inner) = self.inner.lock() {
            if let Some(token) = inner.cancel.take() {
                token.cancel();
            }
            inner.state = GatewayState::default();
            inner.task.take()
        } else {
            None
        };
        if let Some(task) = task {
            let _ = task.await;
        }
    }
    pub async fn stop(&self) {
        let _lock = self.apply_lock.lock().await;
        self.stop_inner().await;
    }
}

type Body = UnsyncBoxBody<Bytes, Infallible>;
pub(crate) type Out = Response<Body>;

fn with_body(status: StatusCode, content_type: &'static str, bytes: Bytes) -> Out {
    let mut r = Response::new(Full::new(bytes).boxed_unsync());
    *r.status_mut() = status;
    r.headers_mut().insert(
        header::CONTENT_TYPE,
        header::HeaderValue::from_static(content_type),
    );
    r
}
fn response(status: StatusCode, value: Value) -> Out {
    with_body(status, "application/json", Bytes::from(value.to_string()))
}
/// Fixed text only. Runtime and database messages can hold paths and other internal details.
fn message_for(code: &str) -> String {
    let fixed = match code {
        "invalid_host" => "Invalid Host header.",
        "origin_not_allowed" => "This origin is not allowed.",
        "invalid_api_key" => "Invalid API key.",
        "not_found" => "Not found.",
        "method_not_allowed" => "Method not allowed.",
        "invalid_json" => "The body is not valid JSON.",
        "invalid_input" => "Check the request fields.",
        "body_too_large" => "The request body is too large.",
        "unsupported_media_type" => "Content-Type must be application/json.",
        "request_timeout" => "The request body took too long to arrive.",
        "disabled" => "AI is disabled on this computer.",
        "rate_limited" => "This key has sent too many requests. Try again later.",
        "key_busy" => "This key has too many requests running. Try again later.",
        "assistant_not_permitted" => "This key cannot use this assistant.",
        "assistant_unavailable" => "This assistant is deleted or not published.",
        "model_not_permitted" => "This key cannot use this model.",
        other => {
            return public_error(other)["message"]
                .as_str()
                .unwrap_or("The request failed.")
                .to_owned();
        }
    };
    fixed.to_owned()
}
pub(crate) fn status_for(code: &str) -> StatusCode {
    match code {
        "invalid_input" | "invalid_json" | "input_too_large" | "context_overflow"
        | "unsupported_field" => StatusCode::BAD_REQUEST,
        "conversation_busy" => StatusCode::CONFLICT,
        "invalid_api_key" => StatusCode::UNAUTHORIZED,
        "assistant_not_permitted" | "model_not_permitted" | "origin_not_allowed" => {
            StatusCode::FORBIDDEN
        }
        "not_found" | "assistant_unavailable" | "model_missing" => StatusCode::NOT_FOUND,
        "rate_limited" | "key_busy" => StatusCode::TOO_MANY_REQUESTS,
        "disabled"
        | "queue_full"
        | "runtime_offline"
        | "insufficient_memory"
        | "model_load_failed" => StatusCode::SERVICE_UNAVAILABLE,
        "timeout" => StatusCode::GATEWAY_TIMEOUT,
        _ => StatusCode::INTERNAL_SERVER_ERROR,
    }
}
fn error_body(status: StatusCode, code: &str, message: &str, id: &str) -> Value {
    let kind = match status.as_u16() {
        401 => "authentication_error",
        403 => "permission_error",
        429 => "rate_limit_error",
        500..=599 => "server_error",
        _ => "invalid_request_error",
    };
    json!({"error":{"code":code,"message":message,"type":kind,"requestId":id}})
}
fn failure_with(status: StatusCode, code: &str, message: &str, id: &str) -> Out {
    let mut r = response(status, error_body(status, code, message, id));
    let headers = r.headers_mut();
    if status == StatusCode::UNAUTHORIZED {
        headers.insert(
            header::WWW_AUTHENTICATE,
            header::HeaderValue::from_static("Bearer"),
        );
    }
    if matches!(code, "queue_full" | "key_busy") {
        headers.insert(header::RETRY_AFTER, header::HeaderValue::from_static("1"));
    }
    r
}
fn failure(status: StatusCode, code: &str, id: &str) -> Out {
    failure_with(status, code, &message_for(code), id)
}
/// A code from below. An unknown code becomes `internal`, so nothing unplanned reaches a caller.
fn coded(code: &str, id: &str) -> Out {
    let status = status_for(code);
    failure(
        status,
        if status == StatusCode::INTERNAL_SERVER_ERROR {
            "internal"
        } else {
            code
        },
        id,
    )
}
pub(crate) fn error_code(e: &anyhow::Error) -> String {
    serde_json::from_str::<Value>(&e.to_string())
        .ok()
        .and_then(|v| v["code"].as_str().map(str::to_owned))
        .unwrap_or_else(|| "internal".into())
}
fn service_error(e: anyhow::Error, id: &str) -> Out {
    coded(&error_code(&e), id)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Create {
    assistant_id: String,
    external_id: Option<String>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SendMessage {
    content: String,
    #[serde(default)]
    stream: bool,
}

/// Registered for each inference request. Dropping it, which includes a client disconnect,
/// cancels the work, releases the key's slot and records usage.
struct RequestGuard {
    inner: Arc<Mutex<Inner>>,
    service: Arc<AiService>,
    id: String,
    key: String,
    token: CancellationToken,
    errors: u64,
    rejected: u64,
    output: u64,
}
impl RequestGuard {
    fn note(&mut self, done: &Value) {
        self.output = done
            .pointer("/usage/evalCount")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        match done.pointer("/error/code").and_then(Value::as_str) {
            Some("queue_full") => self.rejected = 1,
            Some(_) => self.errors = 1,
            None => {}
        }
    }
}
impl Drop for RequestGuard {
    fn drop(&mut self) {
        self.token.cancel();
        if let Ok(mut inner) = self.inner.lock() {
            inner.requests.remove(&self.id);
        }
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            let (service, key, errors, rejected, output) = (
                self.service.clone(),
                self.key.clone(),
                self.errors,
                self.rejected,
                self.output,
            );
            handle.spawn(async move {
                service
                    .gateway_record(key, true, 1, errors, rejected, output)
                    .await
            });
        }
    }
}

/// Reserves one of the key's concurrent slots, or returns None when they are all in use.
fn register(
    inner: &Arc<Mutex<Inner>>,
    service: &Arc<AiService>,
    key: &AuthenticatedKey,
    id: &str,
) -> Option<RequestGuard> {
    let token = CancellationToken::new();
    let mut locked = inner.lock().ok()?;
    let active = locked.requests.values().filter(|t| t.key == key.id).count();
    if active >= key.max_concurrent.max(1) as usize {
        return None;
    }
    locked.requests.insert(
        id.to_owned(),
        Tracked {
            key: key.id.clone(),
            principal: key.principal.clone(),
            token: token.clone(),
        },
    );
    drop(locked);
    Some(RequestGuard {
        inner: inner.clone(),
        service: service.clone(),
        id: id.to_owned(),
        key: key.id.clone(),
        token,
        errors: 0,
        rejected: 0,
        output: 0,
    })
}
/// Token bucket refilled at the key's rate. Err holds the seconds to wait.
fn take_token(inner: &Arc<Mutex<Inner>>, key: &AuthenticatedKey) -> Result<(), u64> {
    let Ok(mut locked) = inner.lock() else {
        return Err(1);
    };
    let rate = f64::from(key.rate_per_minute.max(1));
    let now = Instant::now();
    let (tokens, last) = locked.buckets.entry(key.id.clone()).or_insert((rate, now));
    *tokens = (*tokens + now.duration_since(*last).as_secs_f64() * rate / 60.0).min(rate);
    *last = now;
    if *tokens >= 1.0 {
        *tokens -= 1.0;
        Ok(())
    } else {
        Err((((1.0 - *tokens) * 60.0 / rate).ceil() as u64).max(1))
    }
}

async fn handle(
    request: Request<Incoming>,
    service: Arc<AiService>,
    inner: Arc<Mutex<Inner>>,
    config: GatewayConfig,
) -> Result<Out, Infallible> {
    let id = format!("req_{}", uuid::Uuid::new_v4().simple());
    let origin = request
        .headers()
        .get(header::ORIGIN)
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    let host = request
        .headers()
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let valid_host = host == format!("localhost:{}", config.port)
        || host == format!("127.0.0.1:{}", config.port);
    let origin_ok = !request.headers().contains_key(header::ORIGIN)
        || origin
            .as_ref()
            .is_some_and(|o| config.cors_origins.contains(o));
    let mut result = if !valid_host {
        failure(StatusCode::MISDIRECTED_REQUEST, "invalid_host", &id)
    } else if !origin_ok {
        failure(StatusCode::FORBIDDEN, "origin_not_allowed", &id)
    } else if request.method() == Method::OPTIONS {
        if origin.is_none() {
            failure(StatusCode::FORBIDDEN, "origin_not_allowed", &id)
        } else {
            let mut r = with_body(StatusCode::NO_CONTENT, "text/plain", Bytes::new());
            r.headers_mut().remove(header::CONTENT_TYPE);
            r.headers_mut().insert(
                header::ACCESS_CONTROL_ALLOW_METHODS,
                header::HeaderValue::from_static("GET, POST, OPTIONS"),
            );
            r.headers_mut().insert(
                header::ACCESS_CONTROL_ALLOW_HEADERS,
                header::HeaderValue::from_static("Authorization, Content-Type"),
            );
            r
        }
    } else {
        route(request, service, inner, &id).await
    };
    if let Ok(v) = header::HeaderValue::from_str(&id) {
        result.headers_mut().insert("x-request-id", v);
    }
    if valid_host
        && origin_ok
        && let Some(origin) = origin
        && let Ok(v) = header::HeaderValue::from_str(&origin)
    {
        let headers = result.headers_mut();
        headers.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, v);
        headers.insert(header::VARY, header::HeaderValue::from_static("Origin"));
        headers.insert(
            header::ACCESS_CONTROL_EXPOSE_HEADERS,
            header::HeaderValue::from_static("X-Request-Id, Retry-After"),
        );
    }
    Ok(result)
}

async fn json_body(request: Request<Incoming>, id: &str) -> Result<Value, Out> {
    let json = request
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split(';').next())
        .is_some_and(|s| s.trim().eq_ignore_ascii_case("application/json"));
    if !json {
        return Err(failure(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "unsupported_media_type",
            id,
        ));
    }
    let body = match tokio::time::timeout(
        READ_TIMEOUT,
        Limited::new(request.into_body(), MAX_BODY).collect(),
    )
    .await
    {
        Err(_) => return Err(failure(StatusCode::REQUEST_TIMEOUT, "request_timeout", id)),
        Ok(Err(e)) if e.downcast_ref::<LengthLimitError>().is_some() => {
            return Err(failure(StatusCode::PAYLOAD_TOO_LARGE, "body_too_large", id));
        }
        Ok(Err(_)) => return Err(failure(StatusCode::BAD_REQUEST, "invalid_json", id)),
        Ok(Ok(body)) => body.to_bytes(),
    };
    match serde_json::from_slice::<Value>(&body) {
        Ok(value) if value.is_object() => Ok(value),
        _ => Err(failure(StatusCode::BAD_REQUEST, "invalid_json", id)),
    }
}

pub(crate) async fn route(
    request: Request<Incoming>,
    service: Arc<AiService>,
    inner: Arc<Mutex<Inner>>,
    id: &str,
) -> Out {
    let path = request.uri().path().to_owned();
    let segments: Vec<&str> = path.strip_prefix('/').unwrap_or(&path).split('/').collect();
    let expected = match segments.as_slice() {
        ["healthz"] | ["readyz"] | ["v1", "assistants"] | ["v1", "conversations", _] => Method::GET,
        ["v1", "conversations"]
        | ["v1", "conversations", _, "messages"]
        | ["v1", "requests", _, "cancel"]
        | ["v1", "chat", "completions"] => Method::POST,
        _ => return failure(StatusCode::NOT_FOUND, "not_found", id),
    };
    if request.method() != expected {
        let mut r = failure(StatusCode::METHOD_NOT_ALLOWED, "method_not_allowed", id);
        r.headers_mut().insert(
            header::ALLOW,
            header::HeaderValue::from_static(if expected == Method::GET {
                "GET"
            } else {
                "POST"
            }),
        );
        return r;
    }
    if segments == ["healthz"] {
        return response(StatusCode::OK, json!({"status":"ok"}));
    }
    if segments == ["readyz"] {
        let ready = match service.gateway_settings().await {
            Ok(settings) => match OllamaAdapter::new(&settings.base_url, Duration::from_secs(2)) {
                Ok(adapter) => adapter.version().await.is_ok(),
                Err(_) => false,
            },
            Err(_) => false,
        };
        return response(
            StatusCode::OK,
            json!({"status":if ready {"ready"} else {"not_ready"}}),
        );
    }
    let bearer = request
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|h| h.to_str().ok())
        .and_then(|h| h.strip_prefix("Bearer "))
        .filter(|s| !s.is_empty() && !s.contains(char::is_whitespace));
    let key = match bearer {
        Some(key) => match service.gateway_authenticate(key.to_owned()).await {
            Ok(Some(key)) => key,
            Ok(None) => return failure(StatusCode::UNAUTHORIZED, "invalid_api_key", id),
            Err(e) => return service_error(e, id),
        },
        None => return failure(StatusCode::UNAUTHORIZED, "invalid_api_key", id),
    };
    if let Err(wait) = take_token(&inner, &key) {
        service
            .gateway_record(key.id.clone(), true, 1, 0, 1, 0)
            .await;
        let mut r = failure(StatusCode::TOO_MANY_REQUESTS, "rate_limited", id);
        if let Ok(v) = header::HeaderValue::from_str(&wait.to_string()) {
            r.headers_mut().insert(header::RETRY_AFTER, v);
        }
        return r;
    }
    let inference = matches!(
        segments.as_slice(),
        ["v1", "conversations", _, "messages"] | ["v1", "chat", "completions"]
    );
    if inference {
        let presented = bearer.unwrap_or_default().to_owned();
        return inference_route(request, &segments, service, inner, key, presented, id).await;
    }
    let out = match segments.as_slice() {
        ["v1", "assistants"] => match service.gateway_assistants(&key).await {
            Ok(v) => response(StatusCode::OK, v),
            Err(e) => service_error(e, id),
        },
        ["v1", "conversations", cid] => match service.gateway_conversation_get(&key, cid).await {
            Ok(v) => response(StatusCode::OK, v),
            Err(e) => service_error(e, id),
        },
        ["v1", "requests", target, "cancel"] => {
            let cancelled = inner.lock().is_ok_and(|locked| {
                locked
                    .requests
                    .get(*target)
                    .filter(|t| t.principal == key.principal)
                    .is_some_and(|t| {
                        t.token.cancel();
                        true
                    })
            });
            response(StatusCode::OK, json!({"cancelled":cancelled}))
        }
        _ => create_conversation(request, &service, &key, id).await,
    };
    service
        .gateway_record(
            key.id.clone(),
            true,
            1,
            u64::from(!out.status().is_success()),
            0,
            0,
        )
        .await;
    out
}

async fn create_conversation(
    request: Request<Incoming>,
    service: &Arc<AiService>,
    key: &AuthenticatedKey,
    id: &str,
) -> Out {
    let body = match json_body(request, id).await {
        Ok(body) => body,
        Err(out) => return out,
    };
    let Ok(create) = serde_json::from_value::<Create>(body) else {
        return failure(StatusCode::BAD_REQUEST, "invalid_input", id);
    };
    match service
        .gateway_conversation_create(key, &create.assistant_id, create.external_id.as_deref())
        .await
    {
        Ok(v) => response(StatusCode::CREATED, v),
        Err(e) => service_error(e, id),
    }
}

async fn inference_route(
    request: Request<Incoming>,
    segments: &[&str],
    service: Arc<AiService>,
    inner: Arc<Mutex<Inner>>,
    key: AuthenticatedKey,
    presented: String,
    id: &str,
) -> Out {
    let parsed = match json_body(request, id).await {
        Ok(body) if segments.len() == 3 => parse_completion(&body, id),
        Ok(body) => match serde_json::from_value::<SendMessage>(body) {
            Ok(message) if !message.content.trim().is_empty() => Ok(Parsed::Native(message)),
            _ => Err(failure(StatusCode::BAD_REQUEST, "invalid_input", id)),
        },
        Err(out) => Err(out),
    };
    let parsed = match parsed {
        Ok(parsed) => parsed,
        Err(out) => {
            service
                .gateway_record(key.id.clone(), true, 1, 1, 0, 0)
                .await;
            return out;
        }
    };
    let Some(guard) = register(&inner, &service, &key, id) else {
        service
            .gateway_record(key.id.clone(), true, 1, 0, 1, 0)
            .await;
        return failure(StatusCode::TOO_MANY_REQUESTS, "key_busy", id);
    };
    // The body may have taken seconds to arrive. Revocation marks the key and then cancels what is
    // registered, so checking after registering means one of the two always catches this request.
    if !matches!(service.gateway_authenticate(presented).await, Ok(Some(_))) {
        return failure(StatusCode::UNAUTHORIZED, "invalid_api_key", id);
    }
    let timeout = service
        .gateway_settings()
        .await
        .map_or(300, |s| u64::from(s.request_timeout_sec));
    let timeout = Duration::from_secs(timeout);
    let (tx, rx) = mpsc::channel(TURN_CHANNEL);
    let token = guard.token.clone();
    let (started, shape, stream) = match parsed {
        Parsed::Native(message) => {
            let started = service
                .gateway_send(&key, segments[2], message.content, id, token, tx)
                .await;
            (started, Shape::Native, message.stream)
        }
        Parsed::Compatible {
            request,
            stream,
            include_usage,
            model,
        } => {
            let started = service
                .gateway_completion(&key, request, id, token, tx)
                .await;
            let shape = Shape::Compatible {
                id: format!("chatcmpl-{}", id.trim_start_matches("req_")),
                created: chrono::Utc::now().timestamp(),
                model,
                include_usage,
            };
            (started, shape, stream)
        }
    };
    deliver(started, rx, guard, shape, stream, timeout, id).await
}

enum Parsed {
    Native(SendMessage),
    Compatible {
        request: CompletionRequest,
        stream: bool,
        include_usage: bool,
        model: String,
    },
}

/// The compatible endpoint names what it does not support, instead of quietly ignoring it.
fn parse_completion(body: &Value, id: &str) -> Result<Parsed, Out> {
    let unsupported = |field: &str| {
        let field: String = field.chars().take(64).collect();
        failure_with(
            StatusCode::BAD_REQUEST,
            "unsupported_field",
            &format!("Unsupported field: {field}"),
            id,
        )
    };
    let invalid = || failure(StatusCode::BAD_REQUEST, "invalid_input", id);
    let Some(fields) = body.as_object() else {
        return Err(invalid());
    };
    let model = fields.get("model").and_then(Value::as_str).unwrap_or("");
    let target = if let Some(assistant) = model.strip_prefix("assistant:") {
        CompletionTarget::Assistant(assistant.to_owned())
    } else if let Some(tag) = model.strip_prefix("raw:") {
        CompletionTarget::Raw(tag.to_owned())
    } else {
        return Err(failure_with(
            StatusCode::BAD_REQUEST,
            "model_not_permitted",
            "Use assistant:<id> or raw:<model> as the model.",
            id,
        ));
    };
    let raw = matches!(target, CompletionTarget::Raw(_));
    for field in fields.keys() {
        let known = matches!(
            field.as_str(),
            "model" | "messages" | "stream" | "stream_options" | "user"
        ) || (raw && matches!(field.as_str(), "max_tokens" | "temperature"));
        if !known {
            return Err(unsupported(field));
        }
    }
    let stream = match fields.get("stream") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(stream)) => *stream,
        _ => return Err(invalid()),
    };
    let mut include_usage = false;
    if let Some(options) = fields.get("stream_options").filter(|v| !v.is_null()) {
        let Some(options) = options.as_object() else {
            return Err(invalid());
        };
        for (name, value) in options {
            if name != "include_usage" {
                return Err(unsupported(&format!("stream_options.{name}")));
            }
            include_usage = value.as_bool().ok_or_else(invalid)?;
        }
    }
    if let Some(user) = fields.get("user").filter(|v| !v.is_null())
        && !user
            .as_str()
            .is_some_and(|u| u.chars().count() <= MAX_USER_FIELD)
    {
        return Err(invalid());
    }
    let messages = fields
        .get("messages")
        .and_then(Value::as_array)
        .filter(|m| !m.is_empty())
        .ok_or_else(invalid)?;
    for message in messages {
        let Some(parts) = message.as_object() else {
            return Err(invalid());
        };
        if let Some(name) = parts
            .keys()
            .find(|k| !matches!(k.as_str(), "role" | "content"))
        {
            return Err(unsupported(&format!("messages.{name}")));
        }
        if !parts.get("content").is_some_and(Value::is_string) {
            return Err(unsupported("messages.content (only text is supported)"));
        }
        match parts.get("role").and_then(Value::as_str) {
            Some("user" | "assistant") => {}
            Some("system") if raw => {}
            Some(role) => return Err(unsupported(&format!("messages.role {role}"))),
            None => return Err(invalid()),
        }
    }
    let max_tokens = match fields.get("max_tokens").filter(|v| !v.is_null()) {
        None => None,
        Some(value) => Some(
            value
                .as_u64()
                .filter(|n| *n > 0)
                .and_then(|n| u32::try_from(n).ok())
                .ok_or_else(invalid)?,
        ),
    };
    let temperature = match fields.get("temperature").filter(|v| !v.is_null()) {
        None => None,
        Some(value) => Some(
            value
                .as_f64()
                .filter(|t| (0.0..=2.0).contains(t))
                .ok_or_else(invalid)?,
        ),
    };
    Ok(Parsed::Compatible {
        request: CompletionRequest {
            target,
            messages: messages.clone(),
            max_tokens,
            temperature,
        },
        stream,
        include_usage,
        model: model.to_owned(),
    })
}

enum Shape {
    Native,
    Compatible {
        id: String,
        created: i64,
        model: String,
        include_usage: bool,
    },
}
fn x_hostify(done: &Value) -> Value {
    json!({
        "requestId":done["requestId"],"assistantVersion":done.get("assistantVersion"),"status":done["status"],
        "result":done["result"],"evidence":done["evidence"],"references":done["references"],
    })
}
fn openai_usage(done: &Value) -> Option<Value> {
    let prompt = done
        .pointer("/usage/promptEvalCount")
        .and_then(Value::as_u64);
    let output = done.pointer("/usage/evalCount").and_then(Value::as_u64);
    if prompt.is_none() && output.is_none() {
        return None;
    }
    let total = match (prompt, output) {
        (Some(a), Some(b)) => Some(a + b),
        _ => None,
    };
    Some(json!({"prompt_tokens":prompt,"completion_tokens":output,"total_tokens":total}))
}
fn sse(event: &str, data: &Value) -> Bytes {
    Bytes::from(format!("event: {event}\ndata: {data}\n\n"))
}
fn data(value: &Value) -> Bytes {
    Bytes::from(format!("data: {value}\n\n"))
}
impl Shape {
    fn chunk(&self, delta: Value, finish: Value) -> Value {
        let Shape::Compatible {
            id, created, model, ..
        } = self
        else {
            return Value::Null;
        };
        json!({"id":id,"object":"chat.completion.chunk","created":created,"model":model,
            "choices":[{"index":0,"delta":delta,"finish_reason":finish}]})
    }
    fn open(&self, start: &Value) -> Bytes {
        match self {
            Shape::Native => sse("start", start),
            Shape::Compatible { .. } => {
                let mut chunk = self.chunk(json!({"role":"assistant"}), Value::Null);
                chunk["x_hostify"] = json!({"requestId":start["requestId"],"assistantVersion":start.get("assistantVersion")});
                data(&chunk)
            }
        }
    }
    fn delta(&self, text: &str) -> Bytes {
        match self {
            Shape::Native => sse("delta", &json!({"text":text})),
            Shape::Compatible { .. } => data(&self.chunk(json!({"content":text}), Value::Null)),
        }
    }
    fn done(&self, done: &Value) -> Bytes {
        let Shape::Compatible {
            id,
            created,
            model,
            include_usage,
        } = self
        else {
            return sse("done", done);
        };
        let mut chunk = self.chunk(json!({}), json!("stop"));
        chunk["x_hostify"] = x_hostify(done);
        let mut out = data(&chunk).to_vec();
        if *include_usage && let Some(usage) = openai_usage(done) {
            out.extend_from_slice(&data(&json!({"id":id,"object":"chat.completion.chunk","created":created,"model":model,"choices":[],"usage":usage})));
        }
        // A stopped reply is not a success, so a client must not read it as a finished one.
        if done["status"] == "complete" {
            out.extend_from_slice(b"data: [DONE]\n\n");
        }
        Bytes::from(out)
    }
    fn error(&self, code: &str, request_id: &str) -> Bytes {
        let status = status_for(code);
        let body = error_body(status, code, &message_for(code), request_id);
        match self {
            Shape::Native => sse("error", &body),
            Shape::Compatible { .. } => data(&body),
        }
    }
    fn whole(&self, done: &Value) -> Value {
        let Shape::Compatible {
            id, created, model, ..
        } = self
        else {
            return done.clone();
        };
        let mut out = json!({"id":id,"object":"chat.completion","created":created,"model":model,
            "choices":[{"index":0,"message":{"role":"assistant","content":done["content"]},"finish_reason":"stop"}],
            "x_hostify":x_hostify(done)});
        if let Some(usage) = openai_usage(done) {
            out["usage"] = usage;
        }
        out
    }
}

/// What the reply failed with, when it failed.
fn failed_code(done: &Value) -> Option<&str> {
    if done["status"] != "failed" {
        return None;
    }
    Some(
        done.pointer("/error/code")
            .and_then(Value::as_str)
            .unwrap_or("internal"),
    )
}

/// Sends the outcome. Stream headers wait for the first text or the final result, so a failure
/// before any text, such as a missing model or a full queue, is still a real HTTP status.
async fn deliver(
    started: anyhow::Result<Value>,
    mut rx: mpsc::Receiver<TurnEvent>,
    mut guard: RequestGuard,
    shape: Shape,
    stream_reply: bool,
    timeout: Duration,
    id: &str,
) -> Out {
    let start = match started {
        Ok(start) => start,
        Err(e) => {
            let code = error_code(&e);
            if matches!(code.as_str(), "queue_full") {
                guard.rejected = 1;
            } else {
                guard.errors = 1;
            }
            return coded(&code, id);
        }
    };
    let deadline = tokio::time::Instant::now() + timeout;
    let first = loop {
        match tokio::time::timeout_at(deadline, rx.recv()).await {
            Err(_) => {
                guard.errors = 1;
                return coded("timeout", id);
            }
            Ok(None) => {
                guard.errors = 1;
                return coded("internal", id);
            }
            Ok(Some(TurnEvent::Delta(_))) if !stream_reply => {}
            Ok(Some(TurnEvent::Done(done))) => {
                guard.note(&done);
                if let Some(code) = failed_code(&done) {
                    return coded(code, id);
                }
                if !stream_reply {
                    return response(StatusCode::OK, shape.whole(&done));
                }
                break TurnEvent::Done(done);
            }
            Ok(Some(event)) => break event,
        }
    };
    let state = Streaming {
        rx,
        guard,
        shape,
        deadline,
        id: id.to_owned(),
        start: Some(start),
        first: Some(first),
        ended: false,
    };
    let frames = stream::unfold(state, |mut state| async move {
        state
            .next()
            .await
            .map(|bytes| (Ok::<_, Infallible>(Frame::data(bytes)), state))
    });
    let mut r = Response::new(StreamBody::new(frames).boxed_unsync());
    let headers = r.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        header::HeaderValue::from_static("text/event-stream; charset=utf-8"),
    );
    headers.insert(
        header::CACHE_CONTROL,
        header::HeaderValue::from_static("no-cache"),
    );
    r
}

struct Streaming {
    rx: mpsc::Receiver<TurnEvent>,
    guard: RequestGuard,
    shape: Shape,
    deadline: tokio::time::Instant,
    id: String,
    start: Option<Value>,
    first: Option<TurnEvent>,
    ended: bool,
}
impl Streaming {
    async fn next(&mut self) -> Option<Bytes> {
        if self.ended {
            return None;
        }
        if let Some(start) = self.start.take() {
            return Some(self.shape.open(&start));
        }
        let event = match self.first.take() {
            Some(event) => Some(event),
            None => match tokio::time::timeout_at(self.deadline, self.rx.recv()).await {
                Ok(event) => event,
                Err(_) => {
                    self.ended = true;
                    self.guard.errors = 1;
                    return Some(self.shape.error("timeout", &self.id));
                }
            },
        };
        match event {
            Some(TurnEvent::Delta(text)) => Some(self.shape.delta(&text)),
            Some(TurnEvent::Done(done)) => {
                self.ended = true;
                self.guard.note(&done);
                match failed_code(&done) {
                    Some(code) => {
                        let code = if status_for(code) == StatusCode::INTERNAL_SERVER_ERROR {
                            "internal"
                        } else {
                            code
                        };
                        Some(self.shape.error(code, &self.id))
                    }
                    None => Some(self.shape.done(&done)),
                }
            }
            // The channel closed without a result: the client read too slowly and was cancelled.
            None => {
                self.ended = true;
                self.guard.errors = 1;
                Some(self.shape.error("stream_stalled", &self.id))
            }
        }
    }
}
