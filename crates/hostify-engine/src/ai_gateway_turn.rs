//! Assistant and raw turns for an API key's principal. HTTP lives in gateway.rs; this file only
//! knows about scopes, versions, conversations and the shared inference code in ai.rs.
use crate::ai::{AiService, db_error, error, retrieve_transient, run_saved_turn, run_transient};
use anyhow::Result;
use hostify_ai::{
    AiDatabase, AiSettings,
    api_keys::AuthenticatedKey,
    assistant::AssistantConfig,
    runtime::{OllamaAdapter, RuntimeAdapter, RuntimeError},
};
use serde_json::{Value, json};
use std::time::Duration;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

/// Chunks a stalled client may leave unread before its request is cancelled.
pub const TURN_CHANNEL: usize = 1024;
const MAX_EXTERNAL_ID: usize = 256;

#[derive(Debug)]
pub enum TurnEvent {
    Delta(String),
    /// The final reply. `status` is complete, stopped or failed. A failed reply has `error`.
    Done(Value),
}

/// Stateless compatible request, already checked for unsupported fields by the HTTP layer.
pub struct CompletionRequest {
    pub target: CompletionTarget,
    pub messages: Vec<Value>,
    /// Only for `Raw`.
    pub max_tokens: Option<u32>,
    pub temperature: Option<f64>,
}
pub enum CompletionTarget {
    Assistant(String),
    Raw(String),
}

/// Never blocks: the sender runs inside `block_on`, where a blocking send would panic.
fn push(tx: &mpsc::Sender<TurnEvent>, cancel: &CancellationToken, event: TurnEvent) {
    if tx.try_send(event).is_err() {
        cancel.cancel();
    }
}

/// Fixed text for callers. Runtime messages can hold paths and other internal details.
pub fn public_error(code: &str) -> Value {
    let message = match code {
        "runtime_offline" => "The model runtime is not reachable.",
        "model_missing" => "The assistant's model is not installed on this computer.",
        "model_load_failed" => "The model could not be loaded.",
        "insufficient_memory" => "There is not enough memory to run the model.",
        "context_overflow" => "The conversation is too long for this assistant's context.",
        "input_too_large" => "The input is too long.",
        "queue_full" => "Too many requests are waiting. Try again later.",
        "timeout" => "The request timed out.",
        "stream_stalled" => "The client read the reply too slowly, so the request was stopped.",
        _ => "The request failed.",
    };
    json!({"code":code,"message":message})
}

/// Reference fields for API callers. Internal source and revision IDs stay inside Hostify.
pub(crate) fn references(retrieval: Option<&Value>) -> Value {
    let passages = retrieval.and_then(|r| r["passages"].as_array());
    json!(passages.into_iter().flatten().map(|p| json!({
        "label":p["label"],"sourceName":p["sourceName"],"revisionNumber":p["revisionNumber"],"page":p.get("page"),
        "heading":p.get("heading"),"lineStart":p.get("lineStart"),"lineEnd":p.get("lineEnd"),"excerpt":p["excerpt"],
        "cited":p["cited"],"deleted":p.get("deleted"),"stale":p.get("stale"),
    })).collect::<Vec<_>>())
}

fn permitted(key: &AuthenticatedKey, assistant: &str) -> Result<()> {
    if key.assistant_ids.iter().any(|id| id == assistant) {
        Ok(())
    } else {
        Err(error(
            "assistant_not_permitted",
            "This key cannot use this assistant.",
        ))
    }
}

impl AiService {
    pub(crate) async fn gateway_settings(&self) -> Result<AiSettings> {
        let settings: AiSettings = serde_json::from_value(
            self.work(|db| Ok(json!(db.settings().map_err(db_error)?)))
                .await?,
        )
        .map_err(|e| error("internal", e))?;
        if !settings.enabled {
            return Err(error("disabled", "AI is disabled."));
        }
        Ok(settings)
    }

    /// The current published version, resolved once per request. Never falls back to plain chat.
    pub(crate) async fn published(&self, assistant: &str) -> Result<(i64, AssistantConfig)> {
        self.assistant_config(assistant.to_owned(), Value::Null)
            .await
            .map_err(|e| {
                if e.to_string().contains("\"not_found\"") {
                    error(
                        "assistant_unavailable",
                        "This assistant is deleted or not published.",
                    )
                } else {
                    e
                }
            })
    }

    pub async fn gateway_authenticate(
        &self,
        presented: String,
    ) -> Result<Option<AuthenticatedKey>> {
        let found = self
            .work(move |db| {
                let key = db.api_key_authenticate(&presented).map_err(db_error)?;
                Ok(json!(key.map(|key| json!({
                    "id":key.id,"principal":key.principal,"assistantIds":key.assistant_ids,"rawModels":key.raw_models,
                    "ratePerMinute":key.rate_per_minute,"maxConcurrent":key.max_concurrent,
                }))))
            })
            .await?;
        if found.is_null() {
            return Ok(None);
        }
        let strings = |name: &str| -> Vec<String> {
            serde_json::from_value(found[name].clone()).unwrap_or_default()
        };
        Ok(Some(AuthenticatedKey {
            id: found["id"].as_str().unwrap_or_default().to_owned(),
            principal: found["principal"].as_str().unwrap_or_default().to_owned(),
            assistant_ids: strings("assistantIds"),
            raw_models: strings("rawModels"),
            rate_per_minute: found["ratePerMinute"].as_u64().unwrap_or(1) as u32,
            max_concurrent: found["maxConcurrent"].as_u64().unwrap_or(1) as u32,
        }))
    }

    /// Records bounded usage. A failure here must not fail the request.
    pub async fn gateway_record(
        &self,
        key_id: String,
        last_used: bool,
        requests: u64,
        errors: u64,
        rejected: u64,
        output_tokens: u64,
    ) {
        let _ = self
            .work(move |db| {
                db.api_usage_record(&key_id, requests, errors, rejected, output_tokens)
                    .map_err(db_error)?;
                if last_used {
                    db.api_key_touch(&key_id).map_err(db_error)?;
                }
                Ok(json!({}))
            })
            .await;
    }

    pub async fn gateway_assistants(&self, key: &AuthenticatedKey) -> Result<Value> {
        self.gateway_settings().await?;
        let ids = key.assistant_ids.clone();
        self.work(move |db| {
            let mut data = Vec::new();
            for id in &ids {
                if let Some(a) = db.assistant("owner", id).map_err(db_error)?
                    && a["publishedVersion"].is_number()
                {
                    data.push(json!({"id":a["id"],"name":a["name"],"description":a["description"],"publishedVersion":a["publishedVersion"]}));
                }
            }
            Ok(json!({"data":data}))
        })
        .await
    }

    pub async fn gateway_conversation_create(
        &self,
        key: &AuthenticatedKey,
        assistant: &str,
        external: Option<&str>,
    ) -> Result<Value> {
        self.gateway_settings().await?;
        permitted(key, assistant)?;
        if external.is_some_and(|id| id.chars().count() > MAX_EXTERNAL_ID) {
            return Err(error("invalid_input", "externalId is too long."));
        }
        let (version, config) = self.published(assistant).await?;
        let id = uuid::Uuid::new_v4().to_string();
        let (principal, assistant, external, task_id) = (
            key.principal.clone(),
            assistant.to_owned(),
            external.map(str::to_owned),
            id.clone(),
        );
        self.work(move |db| {
            db.create_conversation(&principal, &task_id, "API conversation", Some(&config.model)).map_err(db_error)?;
            db.set_conversation_assistant(&principal, &task_id, &assistant, version, &config.model).map_err(db_error)?;
            db.set_conversation_external_id(&principal, &task_id, external.as_deref()).map_err(db_error)?;
            let saved = db.get_conversation(&principal, &task_id).map_err(db_error)?
                .ok_or_else(|| error("internal", "Conversation was not saved"))?;
            Ok(json!({"id":task_id,"assistantId":assistant,"externalId":external,"createdAt":saved.conversation.updated_at}))
        })
        .await
    }

    /// A foreign or unknown ID is `not_found`, so callers cannot probe for other keys' conversations.
    pub async fn gateway_conversation_get(
        &self,
        key: &AuthenticatedKey,
        id: &str,
    ) -> Result<Value> {
        self.gateway_settings().await?;
        let (principal, id) = (key.principal.clone(), id.to_owned());
        self.work(move |db| {
            let detail = db.get_conversation(&principal, &id).map_err(db_error)?
                .ok_or_else(|| error("not_found", "Conversation not found."))?;
            let external = db.conversation_external_id(&principal, &id).map_err(db_error)?;
            let messages: Vec<Value> = detail.messages.iter().map(|m| {
                let mut out = json!({"id":m.id,"role":m.role,"content":m.content,"status":m.status,"createdAt":m.created_at});
                if m.role == "assistant" {
                    out["assistantVersion"] = json!(m.assistant_version);
                    out["requestId"] = json!(m.request_id);
                    out["evidence"] = m.retrieval.as_ref().map_or(Value::Null, |r| r["evidence"].clone());
                    out["references"] = references(m.retrieval.as_ref());
                    if let Some(usage) = &m.usage {
                        out["usage"] = usage.clone();
                    }
                }
                out
            }).collect();
            Ok(json!({"id":id,"assistantId":detail.conversation.assistant_id,"externalId":external,"messages":messages}))
        })
        .await
    }

    /// Starts a saved turn. Errors returned here happen before any work starts. Afterwards the
    /// outcome arrives as `TurnEvent::Done`. Returns the `start` data.
    pub async fn gateway_send(
        &self,
        key: &AuthenticatedKey,
        conversation: &str,
        content: String,
        request_id: &str,
        cancel: CancellationToken,
        tx: mpsc::Sender<TurnEvent>,
    ) -> Result<Value> {
        let settings = self.gateway_settings().await?;
        let (principal, lookup) = (key.principal.clone(), conversation.to_owned());
        let assistant = self
            .work(move |db| {
                let detail = db
                    .get_conversation(&principal, &lookup)
                    .map_err(db_error)?
                    .ok_or_else(|| error("not_found", "Conversation not found."))?;
                Ok(json!(detail.conversation.assistant_id))
            })
            .await?;
        let assistant = assistant
            .as_str()
            .ok_or_else(|| error("not_found", "Conversation not found."))?
            .to_owned();
        permitted(key, &assistant)?;
        let (version, config) = self.published(&assistant).await?;
        if config.model.trim().is_empty() {
            return Err(error("model_missing", "This assistant has no model."));
        }
        hostify_ai::scheduler::check_input_reserved(
            &content,
            &config.effective_settings(&settings),
            config.prompt_chars(),
        )
        .map_err(|e| error(e.code, e.message))?;
        let claim = self.claim_turn(&key.principal, conversation, request_id).map_err(|_| error("conversation_busy", "Conversation is busy"))?;
        let op = uuid::Uuid::new_v4().to_string();
        let scheduler = self.admit(&settings, &op, &cancel)?;
        let (user_message, reply) = (
            uuid::Uuid::new_v4().to_string(),
            uuid::Uuid::new_v4().to_string(),
        );
        let prepared = {
            let (principal, cid, assistant, model, text, reply, user_message, request) = (
                key.principal.clone(),
                conversation.to_owned(),
                assistant.clone(),
                config.model.clone(),
                content.clone(),
                reply.clone(),
                user_message.clone(),
                request_id.to_owned(),
            );
            self.work(move |db| {
                db.set_conversation_assistant(&principal, &cid, &assistant, version, &model)
                    .map_err(db_error)?;
                db.append_message(&principal, &cid, &user_message, "user", &text, "complete")
                    .map_err(db_error)?;
                db.append_message(&principal, &cid, &reply, "assistant", "", "streaming")
                    .map_err(db_error)?;
                db.set_message_answered_by(&principal, &reply, version, &request)
                    .map_err(db_error)?;
                Ok(json!({}))
            })
            .await
        };
        if let Err(e) = prepared {
            if let Ok(mut ops) = self.operations.lock() {
                ops.remove(&op);
            }
            return Err(e);
        }
        let start = json!({"requestId":request_id,"conversationId":conversation,"assistantVersion":version});
        let (root, handle, operations, principal, cid, request) = (
            self.root.clone(),
            tokio::runtime::Handle::current(),
            self.operations.clone(),
            key.principal.clone(),
            conversation.to_owned(),
            request_id.to_owned(),
        );
        tokio::task::spawn_blocking(move || {
            let _claim = claim;
            let (delta_tx, delta_cancel) = (tx.clone(), cancel.clone());
            let turn = run_saved_turn(
                &root,
                &handle,
                &scheduler,
                &settings,
                &principal,
                &cid,
                &reply,
                &config.model,
                &content,
                Some(&config),
                &cancel,
                &mut |_| {},
                &mut move |delta| {
                    push(&delta_tx, &delta_cancel, TurnEvent::Delta(delta.to_owned()))
                },
            );
            if let Ok(mut ops) = operations.lock() {
                ops.remove(&op);
            }
            // Read back what was saved: a source deleted during the reply has already lost its excerpt.
            let saved = AiDatabase::open_existing(&root).ok().and_then(|db| {
                db.knowledge_message_retrieval(&principal, &reply)
                    .ok()
                    .flatten()
            });
            let retrieval = saved.or(turn.retrieval);
            let mut done = json!({
                "requestId":request,"conversationId":cid,"messageId":reply,"assistantId":assistant,"assistantVersion":version,
                "model":config.model,"status":turn.status,"content":turn.content,"evidence":retrieval.as_ref().map_or(Value::Null, |r| r["evidence"].clone()),
                "references":references(retrieval.as_ref()),
            });
            match turn.result {
                Ok(parsed) => done["result"] = json!(parsed),
                Err(e) if e.code != "cancelled" => done["error"] = public_error(e.code),
                Err(_) => {}
            }
            if let Some(usage) = turn.usage {
                done["usage"] = usage;
            }
            let _ = tx.try_send(TurnEvent::Done(done));
        });
        Ok(start)
    }

    /// Starts a stateless compatible turn. Nothing is saved.
    pub async fn gateway_completion(
        &self,
        key: &AuthenticatedKey,
        request: CompletionRequest,
        request_id: &str,
        cancel: CancellationToken,
        tx: mpsc::Sender<TurnEvent>,
    ) -> Result<Value> {
        let settings = self.gateway_settings().await?;
        let CompletionRequest {
            target,
            messages,
            max_tokens,
            temperature,
        } = request;
        let raw = matches!(target, CompletionTarget::Raw(_));
        let valid = messages.last().is_some_and(|m| m["role"] == "user")
            && messages.iter().all(|m| {
                m["content"].is_string()
                    && (matches!(m["role"].as_str(), Some("user" | "assistant"))
                        || (raw && m["role"] == "system"))
            });
        if !valid {
            return Err(error(
                "invalid_input",
                "messages must be text and end with a user message.",
            ));
        }
        let question = messages
            .last()
            .and_then(|m| m["content"].as_str())
            .unwrap_or_default()
            .to_owned();
        let op = uuid::Uuid::new_v4().to_string();
        let done_ops = self.operations.clone();
        let root = self.root.clone();
        let request_id = request_id.to_owned();
        match target {
            CompletionTarget::Assistant(assistant) => {
                permitted(key, &assistant)?;
                let (version, config) = self.published(&assistant).await?;
                if config.model.trim().is_empty() {
                    return Err(error("model_missing", "This assistant has no model."));
                }
                let effective = config.effective_settings(&settings);
                hostify_ai::scheduler::check_input_reserved(
                    &question,
                    &effective,
                    config.prompt_chars(),
                )
                .map_err(|e| error(e.code, e.message))?;
                let budget = (effective.num_ctx as usize)
                    .saturating_sub(effective.max_output_tokens as usize)
                    .saturating_sub(config.prompt_chars());
                let messages = hostify_ai::scheduler::trim_messages(&messages, budget);
                let scheduler = self.admit(&settings, &op, &cancel)?;
                let start =
                    json!({"requestId":request_id,"assistantVersion":version,"model":config.model});
                tokio::spawn(async move {
                    let mut retrieval = None;
                    let (delta_tx, delta_cancel) = (tx.clone(), cancel.clone());
                    let result =
                        match retrieve_transient(&root, &settings, &config, &question).await {
                            Ok(found) => {
                                retrieval = found;
                                run_transient(
                                    &settings,
                                    &config,
                                    messages,
                                    retrieval.as_mut(),
                                    &scheduler,
                                    &cancel,
                                    move |delta: &str| {
                                        push(
                                            &delta_tx,
                                            &delta_cancel,
                                            TurnEvent::Delta(delta.to_owned()),
                                        );
                                    },
                                )
                                .await
                            }
                            Err(e) => Err(e),
                        };
                    if let Ok(mut ops) = done_ops.lock() {
                        ops.remove(&op);
                    }
                    let mut done = json!({
                        "requestId":request_id,"assistantId":assistant,"assistantVersion":version,"model":config.model,
                        "evidence":retrieval.as_ref().map_or(Value::Null, |r| r["evidence"].clone()),"references":references(retrieval.as_ref()),
                    });
                    finish_transient(&mut done, result);
                    let _ = tx.try_send(TurnEvent::Done(done));
                });
                Ok(start)
            }
            CompletionTarget::Raw(model) => {
                if !key
                    .raw_models
                    .iter()
                    .any(|allowed| crate::ai::model_names_match(allowed, &model))
                {
                    return Err(error(
                        "model_not_permitted",
                        "This key cannot use this model.",
                    ));
                }
                let total: usize = messages
                    .iter()
                    .map(|m| m["content"].as_str().unwrap_or_default().chars().count())
                    .sum();
                if total > settings.max_input_chars as usize {
                    return Err(error("input_too_large", "The input is too long."));
                }
                let scheduler = self.admit(&settings, &op, &cancel)?;
                let start = json!({"requestId":request_id,"model":model});
                tokio::spawn(async move {
                    let (delta_tx, delta_cancel) = (tx.clone(), cancel.clone());
                    let result = raw_turn(
                        &settings,
                        &model,
                        messages,
                        max_tokens,
                        temperature,
                        &scheduler,
                        &cancel,
                        move |delta| {
                            push(&delta_tx, &delta_cancel, TurnEvent::Delta(delta.to_owned()));
                        },
                    )
                    .await;
                    if let Ok(mut ops) = done_ops.lock() {
                        ops.remove(&op);
                    }
                    let mut done = json!({"requestId":request_id,"model":model,"evidence":null,"references":[]});
                    finish_transient(&mut done, result);
                    let _ = tx.try_send(TurnEvent::Done(done));
                });
                Ok(start)
            }
        }
    }
}

fn finish_transient(
    done: &mut Value,
    result: std::result::Result<
        (String, hostify_ai::assistant::ChatResult, Option<Value>),
        RuntimeError,
    >,
) {
    match result {
        Ok((text, parsed, usage)) => {
            done["status"] = json!("complete");
            done["content"] = json!(text);
            done["result"] = json!(parsed);
            if let Some(usage) = usage {
                done["usage"] = usage;
            }
        }
        Err(e) => {
            done["status"] = json!(if e.code == "cancelled" {
                "stopped"
            } else {
                "failed"
            });
            done["content"] = json!("");
            if e.code != "cancelled" {
                done["error"] = public_error(e.code);
            }
        }
    }
}

/// Raw inference: only for a key with this model in scope, and with no assistant policy to bypass.
#[allow(clippy::too_many_arguments)]
async fn raw_turn<F>(
    settings: &AiSettings,
    model: &str,
    messages: Vec<Value>,
    max_tokens: Option<u32>,
    temperature: Option<f64>,
    scheduler: &hostify_ai::scheduler::Scheduler,
    cancel: &CancellationToken,
    mut emit: F,
) -> std::result::Result<(String, hostify_ai::assistant::ChatResult, Option<Value>), RuntimeError>
where
    F: FnMut(&str) + Send,
{
    let timeout = Duration::from_secs(u64::from(settings.request_timeout_sec));
    let adapter = OllamaAdapter::new(&settings.base_url, timeout).map_err(|e| RuntimeError {
        code: "internal",
        message: e.to_string(),
    })?;
    let mut options = json!({
        "num_predict":max_tokens.unwrap_or(settings.max_output_tokens).min(settings.max_output_tokens),
        "num_ctx":settings.num_ctx,
    });
    if let Some(temperature) = temperature {
        options["temperature"] = json!(temperature);
    }
    let body = json!({"model":model,"messages":messages,"options":options,"keep_alive":settings.keep_alive});
    let _permit = scheduler.acquire(cancel).await?;
    let (mut text, mut usage) = (String::new(), None);
    let mut callback = |chunk: Value| {
        if let Some(delta) = chunk.pointer("/message/content").and_then(Value::as_str)
            && !delta.is_empty()
        {
            text.push_str(delta);
            emit(delta);
        }
        let (prompt, output) = (
            chunk.get("prompt_eval_count").and_then(Value::as_u64),
            chunk.get("eval_count").and_then(Value::as_u64),
        );
        if prompt.is_some() || output.is_some() {
            usage = Some(json!({"promptEvalCount":prompt,"evalCount":output}));
        }
    };
    tokio::time::timeout(timeout, adapter.chat(body, cancel, &mut callback))
        .await
        .map_err(|_| RuntimeError {
            code: "timeout",
            message: "Request timed out".into(),
        })??;
    let parsed =
        serde_json::from_value(json!({"kind":"answer"})).map_err(|e: serde_json::Error| {
            RuntimeError {
                code: "internal",
                message: e.to_string(),
            }
        })?;
    Ok((text, parsed, usage))
}
