//! Web chat turns for the signed-in owner. See docs/AI_COORDINATION.md, Milestone 5, "Turns".
//! Unlike API requests, a web turn survives a browser disconnect: phones lose connections, and the
//! client recovers the reply from the saved conversation. Streams cannot be resumed.
use crate::{
    ai::{AiService, db_error, error, run_saved_turn},
    ai_gateway_turn::references,
    gateway,
};
use anyhow::Result;
use bytes::Bytes;
use chrono::Utc;
use futures_util::stream;
use hostify_ai::{
    AiDatabase,
    remote::{PrepareOutcome, PrepareTurn},
};
use http_body_util::{BodyExt, Full, StreamBody};
use hyper::{Response, StatusCode, body::Frame, header};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    convert::Infallible,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

const TURN_CHANNEL: usize = 1024;
const SESSION_TURNS: usize = 2;
const SESSION_SENDS_PER_MINUTE: u32 = 30;
/// Silence longer than about 100 s makes Cloudflare close the request. A model can take that long
/// to load, so the stream sends a comment line until the first text.
const KEEPALIVE: Duration = Duration::from_secs(15);

struct Tracked {
    session: String,
    token: CancellationToken,
}
#[derive(Default)]
struct Registry {
    turns: HashMap<String, Tracked>,
    sends: HashMap<String, (Instant, u32)>,
}
/// Running web turns, so revocation and shutdown can stop them.
#[derive(Default)]
pub struct WebTurns(Arc<Mutex<Registry>>);
impl WebTurns {
    pub fn cancel_session(&self, session: &str) {
        if let Ok(registry) = self.0.lock() {
            for turn in registry.turns.values().filter(|t| t.session == session) {
                turn.token.cancel();
            }
        }
    }
    pub fn cancel_all(&self) {
        if let Ok(registry) = self.0.lock() {
            for turn in registry.turns.values() {
                turn.token.cancel();
            }
        }
    }
    pub fn cancel_request(&self, id: &str) -> bool {
        self.0.lock().is_ok_and(|registry| {
            registry.turns.get(id).is_some_and(|turn| {
                turn.token.cancel();
                true
            })
        })
    }
    pub fn active(&self) -> usize {
        self.0.lock().map_or(0, |registry| registry.turns.len())
    }
    /// Err holds the code to return. Counts the send only when it is allowed.
    fn admit(
        &self,
        session: &str,
        id: &str,
        token: CancellationToken,
    ) -> std::result::Result<TurnEntry, &'static str> {
        let mut registry = self.0.lock().map_err(|_| "internal")?;
        let running = registry
            .turns
            .values()
            .filter(|t| t.session == session)
            .count();
        if running >= SESSION_TURNS {
            return Err("session_busy");
        }
        let now = Instant::now();
        registry
            .sends
            .retain(|_, (start, _)| now.duration_since(*start) < Duration::from_secs(60));
        let (_, sends) = registry.sends.entry(session.to_owned()).or_insert((now, 0));
        if *sends >= SESSION_SENDS_PER_MINUTE {
            return Err("too_many_requests");
        }
        *sends += 1;
        registry.turns.insert(
            id.to_owned(),
            Tracked {
                session: session.to_owned(),
                token,
            },
        );
        Ok(TurnEntry {
            registry: self.0.clone(),
            id: id.to_owned(),
        })
    }
}
/// Removes the turn from the registry when the turn ends, not when its response ends.
struct TurnEntry {
    registry: Arc<Mutex<Registry>>,
    id: String,
}
impl Drop for TurnEntry {
    fn drop(&mut self) {
        if let Ok(mut registry) = self.registry.lock() {
            registry.turns.remove(&self.id);
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SendBody {
    #[serde(default)]
    content: String,
    client_message_id: String,
    regenerate_message_id: Option<String>,
}

fn json_response(status: StatusCode, body: Value) -> gateway::Out {
    let mut r = Response::new(Full::new(Bytes::from(body.to_string())).boxed_unsync());
    *r.status_mut() = status;
    r.headers_mut().insert(
        header::CONTENT_TYPE,
        header::HeaderValue::from_static("application/json"),
    );
    r
}
fn status_of(code: &str) -> StatusCode {
    match code {
        "not_permitted" => StatusCode::FORBIDDEN,
        "session_required" => StatusCode::UNAUTHORIZED,
        "session_busy" | "too_many_requests" => StatusCode::TOO_MANY_REQUESTS,
        other => gateway::status_for(other),
    }
}
fn message_of(code: &str) -> &'static str {
    match code {
        "not_found" => "Conversation not found.",
        "not_permitted" => "This conversation cannot send from a remote device.",
        "invalid_input" => "Check the request fields.",
        "conversation_busy" => "Another device is generating a reply in this conversation.",
        "session_busy" => "This device already has replies running.",
        "too_many_requests" => "Too many messages. Try again in a minute.",
        "session_required" => "Sign in again.",
        "assistant_unavailable" => "This assistant is deleted or not published.",
        "model_missing" => "The model is not installed on the host.",
        "input_too_large" => "The message is too long.",
        "context_overflow" => "The conversation is too long for this assistant's context.",
        "queue_full" => "Too many requests are waiting. Try again later.",
        "disabled" => "AI is disabled on the host.",
        _ => "The request failed.",
    }
}
fn failure(code: &str, id: &str, active: Option<&str>) -> gateway::Out {
    let status = status_of(code);
    let code = if status == StatusCode::INTERNAL_SERVER_ERROR {
        "internal"
    } else {
        code
    };
    let kind = match status.as_u16() {
        401 => "authentication_error",
        403 => "permission_error",
        429 => "rate_limit_error",
        500..=599 => "server_error",
        _ => "invalid_request_error",
    };
    let mut body =
        json!({"error":{"code":code,"message":message_of(code),"type":kind,"requestId":id}});
    if let Some(active) = active {
        body["error"]["activeRequestId"] = json!(active);
    }
    let mut r = json_response(status, body);
    let retry = match code {
        "queue_full" | "session_busy" => Some("2"),
        "too_many_requests" => Some("60"),
        _ => None,
    };
    if let Some(retry) = retry {
        r.headers_mut()
            .insert(header::RETRY_AFTER, header::HeaderValue::from_static(retry));
    }
    r
}
fn coded(e: &anyhow::Error, id: &str) -> gateway::Out {
    failure(&gateway::error_code(e), id, None)
}

/// Which assistant this send uses. A deleted or disallowed assistant never becomes plain chat.
async fn authorize(
    svc: &Arc<AiService>,
    settings: &hostify_ai::AiSettings,
    state: &Value,
) -> Result<(
    Option<(String, i64)>,
    String,
    Option<hostify_ai::assistant::AssistantConfig>,
)> {
    match state["assistantId"].as_str() {
        Some(assistant) => {
            let allowed = state["webAssistantIds"]
                .as_array()
                .is_some_and(|ids| ids.iter().any(|id| id == assistant));
            if !allowed {
                return Err(error("not_permitted", "Not permitted"));
            }
            let (version, config) = svc.published(assistant).await?;
            if config.model.trim().is_empty() {
                return Err(error("model_missing", "No model"));
            }
            Ok((
                Some((assistant.to_owned(), version)),
                config.model.clone(),
                Some(config),
            ))
        }
        None => {
            if state["plainChat"] != true {
                return Err(error("not_permitted", "Not permitted"));
            }
            let model = settings
                .default_model
                .clone()
                .filter(|m| !m.trim().is_empty())
                .ok_or_else(|| error("model_missing", "No model"))?;
            Ok((None, model, None))
        }
    }
}

pub(crate) async fn web_send(
    svc: &Arc<AiService>,
    session: &str,
    conversation: &str,
    body: Value,
    id: &str,
    listener_cancel: CancellationToken,
) -> gateway::Out {
    if listener_cancel.is_cancelled() {
        return failure("remote_disabled", id, None);
    }
    let Ok(send) = serde_json::from_value::<SendBody>(body) else {
        return failure("invalid_input", id, None);
    };
    let regenerate = send.regenerate_message_id.is_some();
    if uuid::Uuid::parse_str(&send.client_message_id).is_err()
        || (!regenerate && send.content.trim().is_empty())
    {
        return failure("invalid_input", id, None);
    }
    let settings = match svc.gateway_settings().await {
        Ok(settings) => settings,
        Err(e) => return coded(&e, id),
    };
    let (lookup, client) = (conversation.to_owned(), send.client_message_id.clone());
    // A repeat is answered first, so a retry after a lost response is never limited or re-run.
    let state = svc
        .work(move |db| {
            let Some(detail) = db.get_conversation("owner", &lookup).map_err(db_error)? else {
                return Err(error("not_found", "Conversation not found"));
            };
            if let Some(turn) = db
                .remote_idempotency_find("owner", &lookup, &client)
                .map_err(db_error)?
            {
                return Ok(json!({"duplicate":{"requestId":turn.request_id,"userMessageId":turn.user_message_id,
                    "assistantMessageId":turn.assistant_message_id,"status":turn.status}}));
            }
            let config = db.remote_config().map_err(db_error)?;
            Ok(json!({"assistantId":detail.conversation.assistant_id,"webAssistantIds":config.web_assistant_ids,"plainChat":config.plain_chat}))
        })
        .await;
    let state = match state {
        Ok(state) => state,
        Err(e) => return coded(&e, id),
    };
    if let Some(found) = state.get("duplicate") {
        return json_response(
            StatusCode::OK,
            json!({"duplicate":true,"requestId":found["requestId"],"userMessageId":found["userMessageId"],
                "assistantMessageId":found["assistantMessageId"],"status":found["status"]}),
        );
    }
    let (assistant, model, config) = match authorize(svc, &settings, &state).await {
        Ok(found) => found,
        Err(e) => return coded(&e, id),
    };
    if !regenerate {
        let checked = match &config {
            Some(config) => hostify_ai::scheduler::check_input_reserved(
                &send.content,
                &config.effective_settings(&settings),
                config.prompt_chars(),
            ),
            None => hostify_ai::scheduler::check_input(&send.content, &settings),
        };
        if let Err(e) = checked {
            return failure(e.code, id, None);
        }
    }
    let token = listener_cancel.child_token();
    let entry = match svc.remote.turns.admit(session, id, token.clone()) {
        Ok(entry) => entry,
        Err(code) => return failure(code, id, None),
    };
    // Revocation marks the session and then cancels what is registered, so checking after
    // registering means one of the two always catches this turn.
    let live_id = session.to_owned();
    let live = svc
        .work(move |db| {
            Ok(json!(
                db.remote_session_is_live(&live_id, Utc::now())
                    .map_err(db_error)?
            ))
        })
        .await;
    if !matches!(live, Ok(Value::Bool(true))) {
        return failure("session_required", id, None);
    }
    let claim = match svc.claim_turn("owner", conversation, id) {
        Ok(claim) => claim,
        Err(active) => return failure("conversation_busy", id, Some(&active)),
    };
    let op = uuid::Uuid::new_v4().to_string();
    let scheduler = match svc.admit(&settings, &op, &token) {
        Ok(scheduler) => scheduler,
        Err(e) => return coded(&e, id),
    };
    let release = |svc: &Arc<AiService>| {
        if let Ok(mut ops) = svc.operations.lock() {
            ops.remove(&op);
        }
    };
    let (reply, new_user) = (
        uuid::Uuid::new_v4().to_string(),
        uuid::Uuid::new_v4().to_string(),
    );
    let prepared = {
        let (cid, client, request, reply, new_user, regenerate_id, content, assistant, model) = (
            conversation.to_owned(),
            send.client_message_id.clone(),
            id.to_owned(),
            reply.clone(),
            new_user.clone(),
            send.regenerate_message_id.clone(),
            send.content.clone(),
            assistant.clone(),
            model.clone(),
        );
        svc.work(move |db| {
            let outcome = db
                .remote_turn_prepare(
                    PrepareTurn {
                        user: "owner",
                        conversation: &cid,
                        client_message_id: &client,
                        request_id: &request,
                        user_message_id: Some(&new_user),
                        content: &content,
                        assistant_message_id: &reply,
                        regenerate_message_id: regenerate_id.as_deref(),
                        assistant: assistant.as_ref().map(|(a, v)| (a.as_str(), *v, model.as_str())),
                    },
                    Utc::now(),
                )
                .map_err(db_error)?;
            Ok(match outcome {
                PrepareOutcome::NotFound => json!({"code":"not_found"}),
                PrepareOutcome::InvalidRegenerate => json!({"code":"invalid_input"}),
                PrepareOutcome::Duplicate(turn) => json!({"duplicate":{"requestId":turn.request_id,"userMessageId":turn.user_message_id,
                    "assistantMessageId":turn.assistant_message_id,"status":turn.status}}),
                PrepareOutcome::Started { content, .. } => json!({"content":content}),
            })
        })
        .await
    };
    let content = match prepared {
        Ok(value) => {
            if let Some(code) = value["code"].as_str() {
                release(svc);
                return failure(code, id, None);
            }
            if let Some(found) = value.get("duplicate") {
                release(svc);
                return json_response(
                    StatusCode::OK,
                    json!({"duplicate":true,"requestId":found["requestId"],"userMessageId":found["userMessageId"],
                        "assistantMessageId":found["assistantMessageId"],"status":found["status"]}),
                );
            }
            value["content"].as_str().unwrap_or_default().to_owned()
        }
        Err(e) => {
            release(svc);
            return coded(&e, id);
        }
    };
    svc.store.emit(
        "ai_conversation_changed",
        json!({"conversationId":conversation}),
    );
    let (tx, rx) = mpsc::channel(TURN_CHANNEL);
    // Shared so that a stalled or gone client closes the channel while the turn keeps running.
    let sender = Arc::new(Mutex::new(Some(tx)));
    let stalled = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let start = json!({"requestId":id,"conversationId":conversation,
        "assistantVersion":assistant.as_ref().map(|(_, v)| *v)});
    let (root, handle, operations, store, cid, request) = (
        svc.root.clone(),
        tokio::runtime::Handle::current(),
        svc.operations.clone(),
        svc.store.clone(),
        conversation.to_owned(),
        id.to_owned(),
    );
    let (delta_sender, delta_stalled) = (sender.clone(), stalled.clone());
    tokio::task::spawn_blocking(move || {
        let (_entry, _claim) = (entry, claim);
        let turn = run_saved_turn(
            &root,
            &handle,
            &scheduler,
            &settings,
            "owner",
            &cid,
            &reply,
            &model,
            &content,
            config.as_ref(),
            &token,
            &mut |_| {},
            &mut move |delta| {
                if let Ok(mut slot) = delta_sender.lock()
                    && let Some(tx) = slot.as_ref()
                    && let Err(e) = tx.try_send(delta.to_owned())
                {
                    if matches!(e, mpsc::error::TrySendError::Full(_)) {
                        delta_stalled.store(true, std::sync::atomic::Ordering::SeqCst);
                    }
                    *slot = None;
                }
            },
        );
        if let Ok(mut ops) = operations.lock() {
            ops.remove(&op);
        }
        let saved = AiDatabase::open_existing(&root).ok().and_then(|db| {
            db.knowledge_message_retrieval("owner", &reply)
                .ok()
                .flatten()
        });
        let retrieval = saved.or(turn.retrieval);
        let mut done = json!({
            "requestId":request,"conversationId":cid,"messageId":reply,
            "assistantId":assistant.as_ref().map(|(a, _)| a.clone()),
            "assistantVersion":assistant.as_ref().map(|(_, v)| *v),
            "model":model,"status":turn.status,"content":turn.content,
            "evidence":retrieval.as_ref().map_or(Value::Null, |r| r["evidence"].clone()),
            "references":references(retrieval.as_ref()),
        });
        match turn.result {
            Ok(parsed) => done["result"] = json!(parsed),
            Err(e) if e.code != "cancelled" => {
                done["error"] = crate::ai_gateway_turn::public_error(e.code);
            }
            Err(_) => {}
        }
        if let Some(usage) = turn.usage {
            done["usage"] = usage;
        }
        store.emit("ai_conversation_changed", json!({"conversationId":cid}));
        if let Ok(mut slot) = sender.lock()
            && let Some(tx) = slot.take()
        {
            // A delta channel holds text only, so the final reply travels as one tagged line.
            let _ = tx.try_send(format!("\u{0}{done}"));
        }
    });
    stream_response(start, rx, stalled)
}

struct Delivery {
    rx: mpsc::Receiver<String>,
    stalled: Arc<std::sync::atomic::AtomicBool>,
    start: Option<Value>,
    ended: bool,
}
fn sse(event: &str, data: &Value) -> Bytes {
    Bytes::from(format!("event: {event}\ndata: {data}\n\n"))
}
impl Delivery {
    async fn next(&mut self) -> Option<Bytes> {
        if let Some(start) = self.start.take() {
            return Some(sse("start", &start));
        }
        if self.ended {
            return None;
        }
        match tokio::time::timeout(KEEPALIVE, self.rx.recv()).await {
            Err(_) => Some(Bytes::from_static(b": keepalive\n\n")),
            Ok(Some(text)) => match text.strip_prefix('\u{0}') {
                Some(done) => {
                    self.ended = true;
                    let done = serde_json::from_str::<Value>(done).unwrap_or(Value::Null);
                    Some(sse("done", &done))
                }
                None => Some(sse("delta", &json!({"text":text}))),
            },
            // The turn dropped the channel without a final reply: only a stalled client or a panic
            // gets here. Either way the client reloads the saved conversation.
            Ok(None) => {
                self.ended = true;
                let code = if self.stalled.load(std::sync::atomic::Ordering::SeqCst) {
                    "stream_stalled"
                } else {
                    "internal"
                };
                Some(sse(
                    "error",
                    &json!({"error":{"code":code,"message":"The live reply stopped. Reload the conversation to see it."}}),
                ))
            }
        }
    }
}
fn stream_response(
    start: Value,
    rx: mpsc::Receiver<String>,
    stalled: Arc<std::sync::atomic::AtomicBool>,
) -> gateway::Out {
    let frames = stream::unfold(
        Delivery {
            rx,
            stalled,
            start: Some(start),
            ended: false,
        },
        |mut state| async move {
            state
                .next()
                .await
                .map(|bytes| (Ok::<_, Infallible>(Frame::data(bytes)), state))
        },
    );
    let mut r = Response::new(StreamBody::new(frames).boxed_unsync());
    r.headers_mut().insert(
        header::CONTENT_TYPE,
        header::HeaderValue::from_static("text/event-stream; charset=utf-8"),
    );
    r
}
