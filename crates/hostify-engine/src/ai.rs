use anyhow::{Result, anyhow};
use hostify_ai::{
    AiDatabase, AiSettings,
    runtime::{OllamaAdapter, RuntimeAdapter},
    scheduler::Scheduler,
};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};

pub(crate) fn error(code: &str, message: impl ToString) -> anyhow::Error {
    anyhow!(json!({"code":code,"message":message.to_string()}).to_string())
}
pub(crate) fn db_error(e: hostify_ai::Error) -> anyhow::Error {
    let code = match e {
        hostify_ai::Error::InvalidInput | hostify_ai::Error::InvalidUrl => "invalid_input",
        hostify_ai::Error::SourceUnavailable => "source_unavailable",
        _ => "internal",
    };
    error(code, e)
}
pub(crate) fn required<'a>(p: &'a Value, key: &str) -> Result<&'a str> {
    p.get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| error("invalid_input", format!("{key} is required")))
}
pub(crate) fn optional<'a>(p: &'a Value, key: &str) -> Result<Option<&'a str>> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s)),
        _ => Err(error("invalid_input", format!("{key} must be text"))),
    }
}

pub(crate) fn model_names_match(left: &str, right: &str) -> bool {
    fn normalized(name: &str) -> (&str, &str) {
        match name.rsplit_once(':') {
            Some((base, tag)) if !tag.contains('/') => (base, tag),
            _ => (name, "latest"),
        }
    }
    normalized(left) == normalized(right)
}

#[cfg(test)]
mod model_name_tests {
    use super::model_names_match;
    #[test]
    fn latest_tag_is_implicit() {
        assert!(model_names_match("llama3", "llama3:latest"));
        assert!(model_names_match("llama3:latest", "llama3"));
        assert!(model_names_match("llama3:8b", "llama3:8b"));
        assert!(!model_names_match("llama3:8b", "llama3"));
        assert!(model_names_match(
            "localhost:5000/llama3",
            "localhost:5000/llama3:latest"
        ));
    }
}

fn internal_runtime(message: impl ToString) -> hostify_ai::runtime::RuntimeError {
    hostify_ai::runtime::RuntimeError {
        code: "internal",
        message: message.to_string(),
    }
}

/// Reserved characters and prompt passages for a retrieval result.
fn knowledge_context(retrieval: &Value) -> hostify_ai::scheduler::KnowledgeContext {
    let passages = retrieval["passages"].as_array().cloned().unwrap_or_default();
    let tokens = passages
        .iter()
        .map(|p| hostify_ai::knowledge::estimate_tokens(p["excerpt"].as_str().unwrap_or("")) + 40)
        .sum::<usize>()
        + 60;
    hostify_ai::scheduler::KnowledgeContext {
        passages,
        nonce: uuid::Uuid::new_v4().simple().to_string(),
        tokens,
    }
}

fn retrieve_with(
    db: &AiDatabase,
    settings: &AiSettings,
    config: &hostify_ai::assistant::AssistantConfig,
    question: &str,
) -> std::result::Result<Value, hostify_ai::Error> {
    let effective = config.effective_settings(settings);
    let reserved = config.prompt_chars()
        + hostify_ai::assistant::knowledge_rules(config).chars().count();
    hostify_ai::knowledge::retrieve_for_prompt(
        db,
        "owner",
        &config.knowledge_source_ids,
        question,
        hostify_ai::knowledge::passage_budget(
            effective.num_ctx,
            effective.max_output_tokens,
            reserved,
            question,
        ),
    )
}

fn answers_without_model(
    config: &hostify_ai::assistant::AssistantConfig,
    retrieval: &Value,
) -> bool {
    config.grounding == hostify_ai::assistant::Grounding::SourcesOnly
        && retrieval["evidence"] == "none"
}

/// Retrieval for a run that saves nothing. None when the assistant has no sources.
pub(crate) async fn retrieve_transient(
    root: &std::path::Path,
    settings: &AiSettings,
    config: &hostify_ai::assistant::AssistantConfig,
    question: &str,
) -> std::result::Result<Option<Value>, hostify_ai::runtime::RuntimeError> {
    if config.knowledge_source_ids.is_empty() {
        return Ok(None);
    }
    let (root, settings, config, question) = (
        root.to_path_buf(),
        settings.clone(),
        config.clone(),
        question.to_owned(),
    );
    tokio::task::spawn_blocking(move || {
        let db = AiDatabase::open_existing(&root).map_err(internal_runtime)?;
        retrieve_with(&db, &settings, &config, &question)
            .map(Some)
            .map_err(internal_runtime)
    })
    .await
    .map_err(internal_runtime)?
}

pub(crate) async fn run_transient<F>(
    settings: &AiSettings,
    config: &hostify_ai::assistant::AssistantConfig,
    messages: Vec<Value>,
    retrieval: Option<&mut Value>,
    scheduler: &Scheduler,
    cancel: &tokio_util::sync::CancellationToken,
    mut emit: F,
) -> std::result::Result<
    (String, hostify_ai::assistant::ChatResult, Option<Value>),
    hostify_ai::runtime::RuntimeError,
>
where
    F: FnMut(&str) + Send,
{
    if let Some(found) = retrieval.as_deref()
        && answers_without_model(config, found)
    {
        let (text, parsed) = hostify_ai::assistant::no_evidence_reply(config);
        emit(&text);
        return Ok((text, parsed, None));
    }
    let effective = config.effective_settings(settings);
    let prompt = match retrieval.as_deref() {
        Some(found) => {
            let context = knowledge_context(found);
            let budget = (effective.num_ctx as usize)
                .saturating_sub(effective.max_output_tokens as usize)
                .saturating_sub(config.prompt_chars())
                .saturating_sub(hostify_ai::assistant::knowledge_rules(config).chars().count())
                .saturating_sub(context.tokens);
            let messages = hostify_ai::scheduler::trim_messages(&messages, budget);
            hostify_ai::assistant::assemble_knowledge_prompt(
                config,
                &messages,
                &context.passages,
                &context.nonce,
            )
        }
        None => hostify_ai::assistant::assemble_prompt(config, &messages),
    };
    let adapter = OllamaAdapter::new(
        &settings.base_url,
        Duration::from_secs(u64::from(settings.request_timeout_sec)),
    )
    .map_err(|e| hostify_ai::runtime::RuntimeError {
        code: "internal",
        message: e.to_string(),
    })?;
    let request = json!({"model":config.model,"messages":prompt,
        "options":{"temperature":config.params.temperature,"top_p":config.params.top_p,
        "num_predict":effective.max_output_tokens,"num_ctx":effective.num_ctx},"keep_alive":settings.keep_alive});
    let _permit = scheduler.acquire(cancel).await?;
    let mut stream = hostify_ai::assistant::MarkerStream::new();
    let mut usage = None;
    let mut callback = |chunk: Value| {
        if let Some(delta) = chunk.pointer("/message/content").and_then(Value::as_str) {
            if let Some(delta) = stream.push(delta) {
                emit(&delta);
            }
        }
        let prompt = chunk.get("prompt_eval_count").and_then(Value::as_u64);
        let output = chunk.get("eval_count").and_then(Value::as_u64);
        if prompt.is_some() || output.is_some() {
            let mut counts = serde_json::Map::new();
            if let Some(n) = prompt {
                counts.insert("promptEvalCount".into(), json!(n));
            }
            if let Some(n) = output {
                counts.insert("evalCount".into(), json!(n));
            }
            usage = Some(Value::Object(counts));
        }
    };
    tokio::time::timeout(
        Duration::from_secs(u64::from(settings.request_timeout_sec)),
        adapter.chat(request, cancel, &mut callback),
    )
    .await
    .map_err(|_| hostify_ai::runtime::RuntimeError {
        code: "timeout",
        message: "Request timed out".into(),
    })??;
    drop(callback);
    let (delta, output, parsed) = stream.finish(config);
    if let Some(delta) = delta {
        emit(&delta);
    }
    if let Some(found) = retrieval {
        hostify_ai::assistant::apply_citations(&output, found);
    }
    Ok((output, parsed, usage))
}

/// What one saved turn produced. The reply text is already stored on the message.
pub(crate) struct SavedTurn {
    pub result: std::result::Result<
        Option<hostify_ai::assistant::ChatResult>,
        hostify_ai::runtime::RuntimeError,
    >,
    pub status: &'static str,
    pub content: String,
    pub usage: Option<Value>,
    pub retrieval: Option<Value>,
}

/// Runs one assistant or plain turn for a principal and saves it. Retrieval always reads the
/// `owner` sources: a principal only decides whose conversation this is.
/// Call from a blocking thread: this uses `handle.block_on`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn run_saved_turn(
    root: &std::path::Path,
    handle: &tokio::runtime::Handle,
    scheduler: &Scheduler,
    settings: &AiSettings,
    user: &str,
    conversation_id: &str,
    message_id: &str,
    model: &str,
    content: &str,
    config: Option<&hostify_ai::assistant::AssistantConfig>,
    cancel: &tokio_util::sync::CancellationToken,
    on_retrieval: &mut (dyn FnMut(&Value) + Send),
    callback: &mut (dyn FnMut(&str) + Send),
) -> SavedTurn {
    let mut retrieval: Option<Value> = None;
    let result = (|| {
        let mut db = AiDatabase::open_existing(root).map_err(internal_runtime)?;
        let mut knowledge = None;
        if let Some(config) = config.filter(|c| !c.knowledge_source_ids.is_empty()) {
            let found = retrieve_with(&db, settings, config, content).map_err(internal_runtime)?;
            on_retrieval(&found);
            if answers_without_model(config, &found) {
                let (text, parsed) = hostify_ai::assistant::no_evidence_reply(config);
                callback(&text);
                db.update_message(user, message_id, &text, "complete", None)
                    .map_err(internal_runtime)?;
                retrieval = Some(found);
                return Ok(Some(parsed));
            }
            knowledge = Some(knowledge_context(&found));
            retrieval = Some(found);
        }
        let adapter = OllamaAdapter::new(
            &settings.base_url,
            Duration::from_secs(u64::from(settings.request_timeout_sec)),
        )
        .map_err(internal_runtime)?;
        handle.block_on(hostify_ai::scheduler::chat_with_assistant(
            &adapter,
            scheduler,
            &mut db,
            settings,
            user,
            conversation_id,
            message_id,
            model,
            content,
            cancel,
            callback,
            config,
            knowledge.as_ref(),
        ))
    })();
    let status = match &result {
        Ok(_) => "complete",
        Err(e) if e.code == "cancelled" => "stopped",
        Err(_) => "failed",
    };
    let mut usage = None;
    let mut saved = String::new();
    if let Ok(db) = AiDatabase::open_existing(root)
        && let Ok(Some(conversation)) = db.get_conversation(user, conversation_id)
        && let Some(message) = conversation.messages.iter().find(|m| m.id == message_id)
    {
        usage = message.usage.clone();
        saved = message.content.clone();
        if message.status == "streaming" {
            let _ = db.update_message(user, message_id, &message.content, status, usage.as_ref());
        }
        // Saved for stopped and failed replies too, so they can still show their evidence.
        if let Some(found) = retrieval.as_mut() {
            hostify_ai::assistant::apply_citations(&message.content, found);
            let _ = db.knowledge_save_references(user, message_id, "owner", found);
        }
    }
    SavedTurn {
        result,
        status,
        content: saved,
        usage,
        retrieval,
    }
}

pub(crate) struct TurnClaim {
    turns: Arc<Mutex<HashMap<(String, String), String>>>,
    key: (String, String),
    id: String,
}
impl Drop for TurnClaim {
    fn drop(&mut self) {
        if let Ok(mut turns) = self.turns.lock() {
            if turns.get(&self.key) == Some(&self.id) { turns.remove(&self.key); }
        }
    }
}

pub struct AiService {
    pub(crate) active_turns: Arc<Mutex<HashMap<(String, String), String>>>,
    pub(crate) root: PathBuf,
    db: tokio::sync::OnceCell<Arc<Mutex<AiDatabase>>>,
    scheduler: Mutex<Option<(u32, u32, Arc<Scheduler>)>>,
    pub(crate) store: Arc<crate::state::Store>,
    pub(crate) operations: Arc<Mutex<HashMap<String, tokio_util::sync::CancellationToken>>>,
    pulls: Arc<Mutex<HashMap<String, tokio_util::sync::CancellationToken>>>,
    pub(crate) knowledge: crate::ai_knowledge::KnowledgeOps,
    /// Lets the gateway hold the service without a reference cycle.
    pub(crate) me: std::sync::Weak<AiService>,
    pub(crate) gateway: Arc<crate::gateway::Gateway>,
    pub remote: Arc<crate::remote_gateway::RemoteGateway>,
    pub(crate) source_bases: Mutex<
        Option<(hostify_ai::model_source::SourceUrl, hostify_ai::model_source::SourceUrl)>,
    >,
}
impl AiService {
    pub fn new(store: Arc<crate::state::Store>) -> Arc<Self> {
        let root = store.root.clone();
        Arc::new_cyclic(|me| Self {
            root,
            active_turns: Arc::new(Mutex::new(HashMap::new())),
            db: tokio::sync::OnceCell::new(),
            scheduler: Mutex::new(None),
            store,
            operations: Arc::new(Mutex::new(HashMap::new())),
            pulls: Arc::new(Mutex::new(HashMap::new())),
            knowledge: crate::ai_knowledge::KnowledgeOps::new(),
            me: me.clone(),
            gateway: Arc::new(crate::gateway::Gateway::new()),
            remote: Arc::new(crate::remote_gateway::RemoteGateway::new()),
            source_bases: Mutex::new(None),
        })
    }
    pub(crate) fn claim_turn(&self, principal: &str, conversation: &str, request_id: &str) -> std::result::Result<TurnClaim, String> {
        let key = (principal.to_owned(), conversation.to_owned());
        let mut turns = self.active_turns.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(id) = turns.get(&key) { return Err(id.clone()); }
        turns.insert(key.clone(), request_id.to_owned());
        Ok(TurnClaim { turns: self.active_turns.clone(), key, id: request_id.to_owned() })
    }
    async fn database(&self) -> Result<Arc<Mutex<AiDatabase>>> {
        let root = self.root.clone();
        self.db
            .get_or_try_init(|| async move {
                tokio::task::spawn_blocking(move || {
                    let db = AiDatabase::open(&root).map_err(db_error)?;
                    hostify_ai::knowledge::sweep_orphans(&root, &db, "owner");
                    Ok(Arc::new(Mutex::new(db)))
                })
                .await
                .map_err(|e| error("internal", e))?
            })
            .await
            .cloned()
    }
    pub(crate) async fn work<F>(&self, f: F) -> Result<Value>
    where
        F: FnOnce(&AiDatabase) -> Result<Value> + Send + 'static,
    {
        let db = self.database().await?;
        tokio::task::spawn_blocking(move || {
            let db = db.lock().map_err(|e| error("internal", e))?;
            f(&db)
        })
        .await
        .map_err(|e| error("internal", e))?
    }
    async fn send_chat(&self, p: Value, settings: AiSettings) -> Result<Value> {
        let conversation_id = required(&p, "conversationId")?.to_owned();
        let regenerate = optional(&p, "regenerateMessageId")?.map(str::to_owned);
        let requested_assistant = optional(&p, "assistantId")?.map(str::to_owned);
        let lookup_id = conversation_id.clone();
        let conversation = self
            .work(move |db| {
                let conversation = db
                    .get_conversation("owner", &lookup_id)
                    .map_err(db_error)?
                    .ok_or_else(|| error("not_found", "Conversation not found"))?;
                Ok(json!(conversation))
            })
            .await?;
        let (content, existing_user_id) = if let Some(id) = regenerate.as_deref() {
            let messages = conversation["messages"].as_array().ok_or_else(|| error("internal", "Conversation messages unavailable"))?;
            let index = messages.iter().position(|m| m["id"] == id)
                .ok_or_else(|| error("not_found", "Message not found"))?;
            if index + 1 != messages.len() || messages[index]["role"] != "assistant" {
                return Err(error("invalid_input", "Regenerate target must be the last assistant message"));
            }
            let user = index.checked_sub(1).and_then(|i| messages.get(i))
                .filter(|m| m["role"] == "user")
                .ok_or_else(|| error("invalid_input", "Assistant message must follow a user message"))?;
            (user["content"].as_str().unwrap_or_default().to_owned(), Some(user["id"].as_str().unwrap_or_default().to_owned()))
        } else {
            (required(&p, "content")?.to_owned(), None)
        };
        let stored_assistant = conversation["assistantId"].as_str().map(str::to_owned);
        let selected_id = requested_assistant.clone().or(stored_assistant);
        let selected = if let Some(id) = selected_id.as_ref() {
            match self.assistant_config(id.clone(), Value::Null).await {
                Ok(config) => Some(config),
                Err(e)
                    if requested_assistant.is_none() && e.to_string().contains("\"not_found\"") =>
                {
                    None
                }
                Err(e) => return Err(e),
            }
        } else {
            None
        };
        let model = selected
            .as_ref()
            .map(|(_, c)| c.model.clone())
            .or_else(|| {
                optional(&p, "model")
                    .ok()
                    .flatten()
                    .filter(|s| !s.trim().is_empty())
                    .map(str::to_owned)
            })
            .or_else(|| {
                settings
                    .default_model
                    .clone()
                    .filter(|s| !s.trim().is_empty())
            })
            .ok_or_else(|| error("model_missing", "No model selected"))?;
        if let Some((_, config)) = &selected {
            if config.model.trim().is_empty() {
                return Err(error("model_missing", "No model selected"));
            }
            hostify_ai::scheduler::check_input_reserved(
                &content,
                &config.effective_settings(&settings),
                config.prompt_chars(),
            )
            .map_err(|e| error(e.code, e.message))?;
        } else {
            hostify_ai::scheduler::check_input(&content, &settings)
                .map_err(|e| error(e.code, e.message))?;
        }
        let op_id = uuid::Uuid::new_v4().to_string();
        let claim = self.claim_turn("owner", &conversation_id, &op_id).map_err(|_| error("conversation_busy", "Conversation is busy"))?;
        let user_id = existing_user_id.unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
        let assistant_id = uuid::Uuid::new_v4().to_string();
        let cancel = tokio_util::sync::CancellationToken::new();
        let scheduler = self.admit(&settings, &op_id, &cancel)?;
        let cid = conversation_id.clone();
        let uid = user_id.clone();
        let aid = assistant_id.clone();
        let text = content.clone();
        let selected_for_db = selected.clone();
        let model_for_db = model.clone();
        let prepared = self
            .work(move |db| {
                let conversation = db
                    .get_conversation("owner", &cid)
                    .map_err(db_error)?
                    .ok_or_else(|| error("not_found", "Conversation not found"))?;
                if let Some(id) = regenerate.as_deref() {
                    let index = conversation.messages.iter().position(|m| m.id == id)
                        .ok_or_else(|| error("not_found", "Message not found"))?;
                    if index + 1 != conversation.messages.len()
                        || conversation.messages[index].role != "assistant"
                        || index == 0
                        || conversation.messages[index - 1].role != "user"
                        || conversation.messages[index - 1].id != uid
                        || conversation.messages[index - 1].content != text
                    {
                        return Err(error("invalid_input", "Conversation changed before regeneration"));
                    }
                }
                if let (Some(id), Some((version, _))) = (&selected_id, &selected_for_db) {
                    db.set_conversation_assistant("owner", &cid, id, *version, &model_for_db)
                        .map_err(db_error)?;
                }
                if let Some(id) = regenerate.as_deref() {
                    db.delete_message("owner", &cid, id).map_err(db_error)?;
                } else {
                    db.append_message("owner", &cid, &uid, "user", &text, "complete")
                        .map_err(db_error)?;
                }
                db.append_message("owner", &cid, &aid, "assistant", "", "streaming")
                    .map_err(db_error)?;
                Ok(json!({}))
            })
            .await;
        if let Err(e) = prepared {
            self.operations
                .lock()
                .map_err(|e| error("internal", e))?
                .remove(&op_id);
            return Err(e);
        }
        let root = self.root.clone();
        let store = self.store.clone();
        let ops = self.operations.clone();
        let task_op = op_id.clone();
        let task_cid = conversation_id.clone();
        let task_aid = assistant_id.clone();
        let handle = tokio::runtime::Handle::current();
        tokio::task::spawn_blocking(move || {
            let _claim = claim;
            let mut pending = String::new();
            let mut last = std::time::Instant::now() - Duration::from_millis(50);
            let emit_delta = |delta: &str| {
                store.emit("ai_chat", json!({"opId":task_op,"conversationId":task_cid,"messageId":task_aid,"delta":delta}))
            };
            let mut callback = |delta: &str| {
                pending.push_str(delta);
                if last.elapsed() >= Duration::from_millis(50) {
                    emit_delta(&pending);
                    pending.clear();
                    last = std::time::Instant::now();
                }
            };
            let turn = run_saved_turn(
                &root,
                &handle,
                &scheduler,
                &settings,
                "owner",
                &task_cid,
                &task_aid,
                &model,
                &content,
                selected.as_ref().map(|(_, c)| c),
                &cancel,
                &mut |found| {
                    store.emit("ai_chat", json!({"opId":task_op,"conversationId":task_cid,"messageId":task_aid,"retrieval":found}));
                },
                &mut callback,
            );
            drop(callback);
            if !pending.is_empty() {
                std::thread::sleep(Duration::from_millis(50).saturating_sub(last.elapsed()));
                emit_delta(&pending);
            }
            if let Ok(mut map) = ops.lock() {
                map.remove(&task_op);
            }
            let mut event = json!({"opId":task_op,"conversationId":task_cid,"messageId":task_aid,"done":true,"status":turn.status});
            if let Ok(Some(ref parsed)) = turn.result {
                event["result"] = json!(parsed);
            }
            if let Err(e) = turn.result {
                if e.code != "cancelled" {
                    event["error"] = json!({"code":e.code,"message":e.message});
                }
            }
            if let Some(usage) = turn.usage {
                event["usage"] = usage;
            }
            if let Some(found) = turn.retrieval {
                event["retrieval"] = found;
            }
            store.emit("ai_chat", event);
        });
        Ok(json!({"opId":op_id,"userMessageId":user_id,"assistantMessageId":assistant_id}))
    }
    pub(crate) async fn assistant_config(
        &self,
        id: String,
        target: Value,
    ) -> Result<(i64, hostify_ai::assistant::AssistantConfig)> {
        let data = self
            .work(move |db| {
                let a = db
                    .assistant("owner", &id)
                    .map_err(db_error)?
                    .ok_or_else(|| error("not_found", "Assistant not found"))?;
                if target == "draft" {
                    return Ok(json!({"version":0,"config":a["draft"]}));
                }
                let version = if target.is_null() {
                    a["publishedVersion"]
                        .as_i64()
                        .ok_or_else(|| error("not_found", "Assistant has no published version"))?
                } else {
                    target
                        .as_i64()
                        .filter(|v| *v > 0)
                        .ok_or_else(|| error("invalid_input", "Invalid target"))?
                };
                db.assistant_version("owner", &id, version)
                    .map_err(db_error)?
                    .ok_or_else(|| error("not_found", "Assistant version not found"))
            })
            .await?;
        Ok((
            data["version"].as_i64().ok_or_else(|| error("internal", "Assistant version unavailable"))?,
            serde_json::from_value(data["config"].clone()).map_err(|e| error("internal", e))?,
        ))
    }
    pub(crate) fn admit(
        &self,
        settings: &AiSettings,
        op_id: &str,
        cancel: &tokio_util::sync::CancellationToken,
    ) -> Result<Arc<Scheduler>> {
        let mut ops = self.operations.lock().map_err(|e| error("internal", e))?;
        let mut current = self.scheduler.lock().map_err(|e| error("internal", e))?;
        if ops.is_empty()
            && current
                .as_ref()
                .is_none_or(|(c, q, _)| *c != settings.max_concurrent || *q != settings.queue_max)
        {
            *current = Some((
                settings.max_concurrent,
                settings.queue_max,
                Arc::new(Scheduler::new(
                    settings.max_concurrent as usize,
                    settings.queue_max as usize,
                )),
            ));
        }
        let (concurrent, queued, scheduler) = current.as_ref().ok_or_else(|| error("internal", "Scheduler unavailable"))?;
        if ops.len() >= (*concurrent + *queued) as usize {
            return Err(error("queue_full", "Queue is full"));
        }
        let scheduler = scheduler.clone();
        ops.insert(op_id.to_owned(), cancel.clone());
        Ok(scheduler)
    }

    async fn transient_config(
        &self,
        p: &Value,
        id_key: &str,
        settings: &AiSettings,
    ) -> Result<(String, hostify_ai::assistant::AssistantConfig)> {
        let id = required(p, id_key)?.to_owned();
        let target = p
            .get("target")
            .filter(|v| !v.is_null())
            .cloned()
            .ok_or_else(|| error("invalid_input", "target is required"))?;
        let is_draft = target.as_str() == Some("draft");
        let (_, config) = self.assistant_config(id.clone(), target).await?;
        if config.model.trim().is_empty() {
            return Err(error("model_missing", "No model selected"));
        }
        if is_draft {
            config
                .validate(settings)
                .map_err(|e| error("invalid_input", e))?;
        }
        Ok((id, config))
    }

    async fn assistant_test(&self, p: Value, settings: AiSettings) -> Result<Value> {
        let (_, config) = self.transient_config(&p, "id", &settings).await?;
        let messages = p["messages"]
            .as_array()
            .filter(|messages| !messages.is_empty())
            .ok_or_else(|| error("invalid_input", "messages is required"))?;
        if messages.iter().any(|m| {
            !matches!(m["role"].as_str(), Some("user" | "assistant"))
                || m["content"].as_str().is_none()
        }) || messages.last().unwrap()["role"] != "user"
        {
            return Err(error("invalid_input", "Invalid messages"));
        }
        let effective = config.effective_settings(&settings);
        hostify_ai::scheduler::check_input_reserved(
            messages.last().unwrap()["content"].as_str().unwrap(),
            &effective,
            config.prompt_chars(),
        )
        .map_err(|e| error(e.code, e.message))?;
        let budget = (effective.num_ctx as usize)
            .saturating_sub(effective.max_output_tokens as usize)
            .saturating_sub(config.prompt_chars());
        let messages = hostify_ai::scheduler::trim_messages(messages, budget);
        let op_id = uuid::Uuid::new_v4().to_string();
        let cancel = tokio_util::sync::CancellationToken::new();
        let scheduler = self.admit(&settings, &op_id, &cancel)?;
        let task_id = op_id.clone();
        let store = self.store.clone();
        let ops = self.operations.clone();
        let root = self.root.clone();
        let question = messages.last().and_then(|m| m["content"].as_str()).unwrap_or("").to_owned();
        tokio::spawn(async move {
            let mut retrieval = None;
            let result = match retrieve_transient(&root, &settings, &config, &question).await {
                Ok(found) => {
                    retrieval = found;
                    if let Some(found) = &retrieval {
                        store.emit("ai_chat", json!({"opId":task_id,"conversationId":null,"messageId":null,"retrieval":found}));
                    }
                    run_transient(&settings, &config, messages, retrieval.as_mut(), &scheduler, &cancel, |delta| {
                        store.emit("ai_chat", json!({"opId":task_id,"conversationId":null,"messageId":null,"delta":delta}));
                    }).await
                }
                Err(e) => Err(e),
            };
            let mut event =
                json!({"opId":task_id,"conversationId":null,"messageId":null,"done":true});
            if let Some(found) = retrieval {
                event["retrieval"] = found;
            }
            match result {
                Ok((_, parsed, usage)) => {
                    event["status"] = json!("complete");
                    event["result"] = json!(parsed);
                    if let Some(usage) = usage {
                        event["usage"] = usage;
                    }
                }
                Err(e) => {
                    event["status"] = json!(if e.code == "cancelled" {
                        "stopped"
                    } else {
                        "failed"
                    });
                    if e.code != "cancelled" {
                        event["error"] = json!({"code":e.code,"message":e.message});
                    }
                }
            }
            if let Ok(mut map) = ops.lock() {
                map.remove(&task_id);
            }
            store.emit("ai_chat", event);
        });
        Ok(json!({"opId":op_id}))
    }

    async fn eval_run(&self, p: Value, settings: AiSettings) -> Result<Value> {
        let (id, mut config) = self.transient_config(&p, "assistantId", &settings).await?;
        let version = p["target"].as_i64().unwrap_or(0);
        let adapter = OllamaAdapter::new(&settings.base_url, Duration::from_secs(5)).map_err(db_error)?;
        // Optional comparison model. It must exist: a missing one never falls back to the assistant's.
        let tags = adapter.tags().await.map_err(|e| error(e.code, e.message))?;
        if let Some(model) = optional(&p, "model")?.filter(|m| !m.trim().is_empty()) {
            if !tags["models"].as_array().is_some_and(|models| {
                models.iter().any(|m| m["name"].as_str().is_some_and(|name| model_names_match(name, model)))
            }) {
                return Err(error("model_missing", "Model is not installed"));
            }
            config.model = model.to_owned();
        }
        let digest = tags["models"].as_array().and_then(|models| {
            models
                .iter()
                .find(|m| m["name"].as_str().is_some_and(|name| model_names_match(name, &config.model)))
                .and_then(|m| m["digest"].as_str().map(str::to_owned))
        });
        let run_assistant = id.clone();
        let cases = self
            .work(move |db| {
                Ok(json!(
                    db.eval_cases("owner", &id)
                        .map_err(db_error)?
                        .ok_or_else(|| error("not_found", "Assistant not found"))?
                ))
            })
            .await?
            .as_array()
            .cloned()
            .unwrap_or_default();
        let op_id = uuid::Uuid::new_v4().to_string();
        let cancel = tokio_util::sync::CancellationToken::new();
        let scheduler = self.admit(&settings, &op_id, &cancel)?;
        let task_id = op_id.clone();
        let store = self.store.clone();
        let ops = self.operations.clone();
        let root = self.root.clone();
        tokio::spawn(async move {
            let mut results = Vec::new();
            let mut failure = None;
            let total = cases.len();
            for (index, case) in cases.iter().enumerate() {
                if cancel.is_cancelled() {
                    failure = Some(hostify_ai::runtime::RuntimeError {
                        code: "cancelled",
                        message: "Cancelled".into(),
                    });
                    break;
                }
                let input = case["input"].as_str().unwrap_or("");
                let effective = config.effective_settings(&settings);
                let result = if let Err(e) = hostify_ai::scheduler::check_input_reserved(
                    input,
                    &effective,
                    config.prompt_chars(),
                ) {
                    json!({"caseId":case["id"],"passed":false,"checks":[{"name":"input","passed":false,"detail":e.message}],"output":""})
                } else {
                    let history = vec![json!({"role":"user","content":input})];
                    let mut retrieval = match retrieve_transient(&root, &settings, &config, input).await {
                        Ok(found) => found,
                        Err(e) => {
                            failure = Some(e);
                            break;
                        }
                    };
                    match run_transient(&settings, &config, history, retrieval.as_mut(), &scheduler, &cancel, |_| {})
                        .await
                    {
                        Ok((output, parsed, _)) => {
                            let expect = &case["expect"];
                            let expected = expect["kind"].as_str().unwrap_or("");
                            let mut checks = vec![
                                json!({"name":"kind","passed":parsed.kind == expected,"detail":format!("Expected {}, got {}", expected, parsed.kind)}),
                            ];
                            for (key, include) in [("mustInclude", true), ("mustNotInclude", false)]
                            {
                                if let Some(items) = expect[key].as_array() {
                                    for item in items {
                                        let needle = item.as_str().unwrap_or("");
                                        checks.push(json!({"name":key,"passed":output.contains(needle) == include,"detail":needle}));
                                    }
                                }
                            }
                            let mut result = json!({"caseId":case["id"],"passed":checks.iter().all(|c| c["passed"] == true),"checks":checks,"output":output});
                            if let Some(found) = retrieval {
                                result["retrieval"] = found;
                            }
                            result
                        }
                        Err(e) => {
                            failure = Some(e);
                            break;
                        }
                    }
                };
                store.emit("ai_eval", json!({"opId":task_id,"caseId":case["id"],"index":index,"total":total,"result":result}));
                results.push(result);
            }
            let mut event =
                json!({"opId":task_id,"done":true,"status":"complete","results":results});
            if let Some(e) = failure {
                event["status"] = json!(if e.code == "cancelled" {
                    "stopped"
                } else {
                    "failed"
                });
                if e.code != "cancelled" {
                    event["error"] = json!({"code":e.code,"message":e.message});
                }
            }
            let run = json!({
                "id":task_id,"assistantId":run_assistant,"assistantVersion":version,"model":config.model,"modelDigest":digest,
                "knowledgePolicy":json!({"grounding":config.grounding,"sourceIds":config.knowledge_source_ids}).to_string(),
                "status":event["status"],"results":event["results"],
            });
            let run_root = root.clone();
            let _ = tokio::task::spawn_blocking(move || {
                if let Ok(db) = AiDatabase::open_existing(&run_root) {
                    let _ = db.eval_run_save(&run);
                }
            })
            .await;
            if let Ok(mut map) = ops.lock() {
                map.remove(&task_id);
            }
            store.emit("ai_eval", event);
        });
        Ok(json!({"opId":op_id}))
    }
    async fn benchmark(&self, p: Value, settings: AiSettings) -> Result<Value> {
        let model = required(&p, "model")?.to_owned();
        let op_id = uuid::Uuid::new_v4().to_string();
        let task_id = op_id.clone();
        let store = self.store.clone();
        let root = self.root.clone();
        tokio::spawn(async move {
            let mut metrics = json!({});
            let result = match OllamaAdapter::new(
                &settings.base_url,
                Duration::from_secs(u64::from(settings.request_timeout_sec)),
            ) {
                Ok(adapter) => {
                    let mut callback = |v: Value| {
                        if v["done"] == true {
                            if let Some(n) = v.get("prompt_eval_count").and_then(Value::as_u64) {
                                metrics["promptTokens"] = json!(n);
                            }
                            if let Some(n) = v.get("eval_count").and_then(Value::as_u64) {
                                metrics["outputTokens"] = json!(n);
                            }
                            if let (Some(count), Some(duration)) = (
                                v.get("eval_count").and_then(Value::as_u64),
                                v.get("eval_duration")
                                    .and_then(Value::as_u64)
                                    .filter(|n| *n > 0),
                            ) {
                                metrics["tokensPerSecond"] =
                                    json!(count as f64 * 1_000_000_000.0 / duration as f64);
                            }
                        }
                    };
                    adapter.chat(json!({"model":model,"messages":[{"role":"user","content":"Say hello in one short sentence."}],"options":{"num_predict":32,"num_ctx":settings.num_ctx},"keep_alive":settings.keep_alive}), &tokio_util::sync::CancellationToken::new(), &mut callback).await
                }
                Err(e) => Err(hostify_ai::runtime::RuntimeError {
                    code: "internal",
                    message: e.to_string(),
                }),
            };
            // Only a real chat counts as a tested capability, whatever the runtime declares.
            let (test_root, test_model, ok) = (root.clone(), model.clone(), result.is_ok());
            let _ = tokio::task::spawn_blocking(move || {
                if let Ok(db) = AiDatabase::open_existing(&test_root) {
                    let _ = db.record_model_test(&test_model, ok, &chrono::Utc::now().to_rfc3339());
                }
            })
            .await;
            let mut event = json!({"opId":task_id,"kind":"benchmark","model":model,"state":if result.is_ok() {"done"} else {"failed"}});
            if let Err(e) = result {
                event["error"] = json!({"code":e.code,"message":e.message});
            } else if let Some(values) = metrics.as_object() {
                for (key, value) in values {
                    event[key] = value.clone();
                }
            }
            store.emit("ai_op", event);
        });
        Ok(json!({"opId":op_id}))
    }
    async fn pull_model(&self, p: Value, settings: AiSettings) -> Result<Value> {
        let model = self.check_pull(required(&p, "name")?).await?;
        let op_id = uuid::Uuid::new_v4().to_string();
        let cancel = self.begin_model_op(&op_id, "pull").await?;
        let pulls = self.pulls.clone();
        let store = self.store.clone();
        let root = self.root.clone();
        let task_id = op_id.clone();
        tokio::spawn(async move {
            let result = match OllamaAdapter::new(
                &settings.base_url,
                crate::ai_admin::LONG_OP_TIMEOUT,
            ) {
                Ok(adapter) => {
                    let mut callback = |progress: Value| {
                        let mut event =
                            json!({"opId":task_id,"kind":"pull","model":model,"state":"running"});
                        for (source, target) in
                            [("completed", "completedBytes"), ("total", "totalBytes")]
                        {
                            if let Some(number) = progress.get(source).filter(|v| v.is_number()) {
                                event[target] = number.clone();
                            }
                        }
                        if let Some(status) = progress.get("status").and_then(Value::as_str) {
                            event["status"] = json!(status);
                        }
                        store.emit("ai_op", event);
                    };
                    adapter.pull(&model, &cancel, &mut callback).await
                }
                Err(e) => Err(hostify_ai::runtime::RuntimeError {
                    code: "internal",
                    message: e.to_string(),
                }),
            };
            let state = match &result {
                Ok(()) => "done",
                Err(e) if e.code == "cancelled" => "cancelled",
                Err(_) => "failed",
            };
            let db_id = task_id.clone();
            let _ = tokio::task::spawn_blocking(move || {
                if let Ok(db) = AiDatabase::open_existing(&root) {
                    let _ = db.set_operation_state("owner", &db_id, state);
                }
            })
            .await;
            if let Ok(mut map) = pulls.lock() {
                map.remove(&task_id);
            }
            let mut event = json!({"opId":task_id,"kind":"pull","model":model,"state":state});
            if let Err(e) = result {
                if e.code != "cancelled" {
                    event["error"] = json!({"code":e.code,"message":e.message});
                }
            }
            store.emit("ai_op", event);
        });
        Ok(json!({"opId":op_id}))
    }
    /// Records a model operation that `ai_op_cancel` can stop.
    pub(crate) async fn begin_model_op(
        &self,
        op_id: &str,
        kind: &'static str,
    ) -> Result<tokio_util::sync::CancellationToken> {
        let id = op_id.to_owned();
        self.work(move |db| {
            db.create_operation("owner", &id, kind).map_err(db_error)?;
            db.set_operation_state("owner", &id, "running").map_err(db_error)?;
            Ok(json!({}))
        })
        .await?;
        let cancel = tokio_util::sync::CancellationToken::new();
        self.pulls
            .lock()
            .map_err(|e| error("internal", e))?
            .insert(op_id.to_owned(), cancel.clone());
        Ok(cancel)
    }
    pub(crate) async fn end_model_op(&self, op_id: &str, state: &'static str) {
        let id = op_id.to_owned();
        let _ = self
            .work(move |db| {
                db.set_operation_state("owner", &id, state).map_err(db_error)?;
                Ok(json!({}))
            })
            .await;
        if let Ok(mut pulls) = self.pulls.lock() {
            pulls.remove(op_id);
        }
    }
    pub async fn dispatch(&self, method: &str, p: Value) -> Result<Value> {
        const ADMIN: &[&str] = &[
            "ai_gateway_status",
            "ai_gateway_configure",
            "ai_api_keys",
            "ai_api_key_create",
            "ai_api_key_update",
            "ai_api_key_revoke",
            "ai_api_key_rotate",
            "ai_api_usage",
            "ai_model_inspect",
            "ai_model_search",
            "ai_model_import",
            "ai_eval_runs",
        ];
        const METHODS: &[&str] = &[
            "ai_knowledge_sources",
            "ai_knowledge_source",
            "ai_knowledge_import",
            "ai_knowledge_replace",
            "ai_knowledge_reindex",
            "ai_knowledge_delete",
            "ai_knowledge_preview",
            "ai_knowledge_search",
            "ai_assistants",
            "ai_assistant",
            "ai_assistant_create",
            "ai_assistant_update_draft",
            "ai_assistant_publish",
            "ai_assistant_version",
            "ai_assistant_restore",
            "ai_assistant_delete",
            "ai_eval_cases",
            "ai_eval_case_upsert",
            "ai_eval_case_delete",
            "ai_assistant_test",
            "ai_eval_run",
            "ai_benchmark",
            "ai_model_pull",
            "ai_op_cancel",
            "ai_chat_send",
            "ai_chat_stop",
            "ai_model_delete",
            "ai_model_load",
            "ai_model_unload",
            "ai_status",
            "ai_hardware",
            "ai_catalog",
            "ai_models",
            "ai_settings_get",
            "ai_settings_set",
            "ai_conversations",
            "ai_conversation",
            "ai_conversation_create",
            "ai_conversation_rename",
            "ai_conversation_delete",
            "ai_conversation_export",
        ];
        if !METHODS.contains(&method) && !ADMIN.contains(&method) {
            return Err(error("not_found", "Unknown AI method"));
        }
        if method == "ai_settings_set" {
            let settings: AiSettings =
                serde_json::from_value(p).map_err(|e| error("invalid_input", e))?;
            let enabled = settings.enabled;
            let saved = self
                .work(move |db| {
                    db.set_settings(&settings).map_err(db_error)?;
                    Ok(json!(settings))
                })
                .await?;
            // Turning AI off stops the listener and its requests. It does not touch Ollama or sites.
            if enabled {
                self.gateway_restore().await;
            } else {
                self.gateway.stop().await;
                self.remote.stop().await;
            }
            return Ok(saved);
        }
        let settings: AiSettings = serde_json::from_value(
            self.work(|db| Ok(json!(db.settings().map_err(db_error)?)))
                .await?,
        )
        .map_err(|e| error("internal", e))?;
        if method == "ai_settings_get" {
            return Ok(json!(settings));
        }
        // Revoking stays possible while AI is off: taking access away must never be blocked.
        if !settings.enabled && !matches!(method, "ai_status" | "ai_api_key_revoke") {
            return Err(error("disabled", "AI is disabled"));
        }
        if ADMIN.contains(&method) {
            return self.admin_dispatch(method, p, &settings).await;
        }
        if method.starts_with("ai_knowledge_") {
            return self.knowledge_dispatch(method, p).await;
        }
        if method == "ai_assistant_publish" {
            let user = "owner";
            let id = required(&p, "id")?.to_owned();
            let assistant = self
                .work(move |db| {
                    Ok(db
                        .assistant(user, &id)
                        .map_err(db_error)?
                        .ok_or_else(|| error("not_found", "Assistant not found"))?)
                })
                .await?;
            let model = assistant["draft"]["model"]
                .as_str()
                .filter(|m| !m.trim().is_empty())
                .ok_or_else(|| error("model_missing", "No model selected"))?;
            let adapter = OllamaAdapter::new(
                &settings.base_url,
                Duration::from_secs(u64::from(settings.request_timeout_sec)),
            )
            .map_err(db_error)?;
            let tags = adapter.tags().await.map_err(|e| error(e.code, e.message))?;
            if !tags["models"].as_array().is_some_and(|models| {
                models.iter().any(|m| {
                    m["name"]
                        .as_str()
                        .is_some_and(|name| model_names_match(name, model))
                })
            }) {
                return Err(error("model_missing", "Model is not installed"));
            }
            self.check_model_can_chat(&adapter, model).await?;
            // Reject a concurrent draft edit rather than publish an unchecked model.
            let expected = assistant["draft"].clone();
            let user = "owner";
            let id = required(&p, "id")?.to_owned();
            let note = optional(&p, "note")?.map(str::to_owned);
            return self
                .work(move |db| {
                    let current = db
                        .assistant(user, &id)
                        .map_err(db_error)?
                        .ok_or_else(|| error("not_found", "Assistant not found"))?;
                    if current["draft"] != expected {
                        return Err(error(
                            "invalid_input",
                            "Draft changed while checking the model",
                        ));
                    }
                    db.publish_assistant(user, &id, note.as_deref(), &expected)
                        .map_err(db_error)?
                        .ok_or_else(|| error("not_found", "Assistant not found"))?;
                    Ok(db
                        .assistant(user, &id)
                        .map_err(db_error)?
                        .ok_or_else(|| error("not_found", "Assistant not found"))?)
                })
                .await;
        }
        match method {
            "ai_assistant_test" => self.assistant_test(p, settings).await,
            "ai_eval_run" => self.eval_run(p, settings).await,
            "ai_benchmark" => self.benchmark(p, settings).await,
            "ai_model_pull" => self.pull_model(p, settings).await,
            "ai_op_cancel" => {
                let id = required(&p, "opId")?;
                let pulls = self.pulls.lock().map_err(|e| error("internal", e))?;
                let cancelled = pulls.get(id).is_some_and(|token| {
                    token.cancel();
                    true
                });
                drop(pulls);
                let operations = self.operations.lock().map_err(|e| error("internal", e))?;
                let cancelled_op = operations.get(id).is_some_and(|token| {
                    token.cancel();
                    true
                });
                let cancelled_knowledge = self.knowledge.cancel(id);
                Ok(json!({"cancelled":cancelled || cancelled_op || cancelled_knowledge}))
            }
            "ai_chat_stop" => {
                let id = required(&p, "opId")?;
                let operations = self.operations.lock().map_err(|e| error("internal", e))?;
                let stopped = operations.get(id).is_some_and(|token| {
                    token.cancel();
                    true
                });
                Ok(json!({"stopped": stopped}))
            }
            "ai_assistants"
            | "ai_assistant"
            | "ai_assistant_create"
            | "ai_assistant_update_draft"
            | "ai_assistant_version"
            | "ai_assistant_restore"
            | "ai_assistant_delete"
            | "ai_eval_cases"
            | "ai_eval_case_upsert"
            | "ai_eval_case_delete" => {
                let method = method.to_owned();
                self.work(move |db| {
                    let user = "owner";
                    let missing = || error("not_found", "Assistant or item not found");
                    let version = || {
                        p.get("version")
                            .and_then(Value::as_i64)
                            .filter(|v| *v > 0)
                            .ok_or_else(|| error("invalid_input", "version is required"))
                    };
                    match method.as_str() {
                        "ai_assistants" => Ok(json!(db.assistants(user).map_err(db_error)?)),
                        "ai_assistant" => Ok(db
                            .assistant(user, required(&p, "id")?)
                            .map_err(db_error)?
                            .ok_or_else(missing)?),
                        "ai_assistant_create" => {
                            let id = uuid::Uuid::new_v4().to_string();
                            let template = optional(&p, "template")?;
                            let draft = hostify_ai::assistant::AssistantConfig::template(
                                template, &settings,
                            )
                            .map_err(db_error)?;
                            db.create_assistant(
                                user,
                                &id,
                                required(&p, "name")?,
                                optional(&p, "description")?.unwrap_or(""),
                                template,
                                &draft,
                            )
                            .map_err(db_error)?;
                            Ok(db
                                .assistant(user, &id)
                                .map_err(db_error)?
                                .ok_or_else(missing)?)
                        }
                        "ai_assistant_update_draft" => {
                            let draft = serde_json::from_value(
                                p.get("draft").cloned().unwrap_or(Value::Null),
                            )
                            .map_err(|e| error("invalid_input", e))?;
                            let id = required(&p, "id")?;
                            if !db
                                .update_assistant_draft(
                                    user,
                                    id,
                                    &draft,
                                    optional(&p, "name")?,
                                    optional(&p, "description")?,
                                )
                                .map_err(db_error)?
                            {
                                return Err(missing());
                            }
                            Ok(db
                                .assistant(user, id)
                                .map_err(db_error)?
                                .ok_or_else(missing)?)
                        }
                        "ai_assistant_version" => Ok(db
                            .assistant_version(user, required(&p, "id")?, version()?)
                            .map_err(db_error)?
                            .ok_or_else(missing)?),
                        "ai_assistant_restore" => {
                            let id = required(&p, "id")?;
                            if !db
                                .restore_assistant(user, id, version()?)
                                .map_err(db_error)?
                            {
                                return Err(missing());
                            }
                            Ok(db
                                .assistant(user, id)
                                .map_err(db_error)?
                                .ok_or_else(missing)?)
                        }
                        "ai_assistant_delete" => {
                            match db
                                .delete_assistant(
                                    user,
                                    required(&p, "id")?,
                                    required(&p, "confirmName")?,
                                )
                                .map_err(db_error)?
                            {
                                None => Err(missing()),
                                Some(false) => Err(error(
                                    "invalid_input",
                                    "Confirmation must match the assistant name",
                                )),
                                Some(true) => Ok(json!({"ok":true})),
                            }
                        }
                        "ai_eval_cases" => Ok(json!(
                            db.eval_cases(user, required(&p, "assistantId")?)
                                .map_err(db_error)?
                                .ok_or_else(missing)?
                        )),
                        "ai_eval_case_upsert" => {
                            let assistant = required(&p, "assistantId")?;
                            let case = p
                                .get("case")
                                .filter(|v| v.is_object())
                                .ok_or_else(|| error("invalid_input", "case is required"))?;
                            let id = optional(case, "id")?
                                .filter(|id| !id.trim().is_empty())
                                .map(str::to_owned)
                                .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
                            let input = required(case, "input")?;
                            let expect = case
                                .get("expect")
                                .filter(|v| v.is_object())
                                .ok_or_else(|| error("invalid_input", "expect is required"))?;
                            if !matches!(
                                expect.get("kind").and_then(Value::as_str),
                                Some("answer" | "fallback" | "handoff")
                            ) || ["mustInclude", "mustNotInclude"].iter().any(|k| {
                                expect.get(*k).is_some_and(|v| {
                                    !v.as_array().is_some_and(|a| a.iter().all(Value::is_string))
                                })
                            }) {
                                return Err(error("invalid_input", "Invalid expectation"));
                            }
                            if !db
                                .upsert_eval_case(user, assistant, &id, input, expect)
                                .map_err(db_error)?
                            {
                                return Err(missing());
                            }
                            Ok(json!({"id":id,"input":input,"expect":expect}))
                        }
                        _ => {
                            if !db
                                .delete_eval_case(
                                    user,
                                    required(&p, "assistantId")?,
                                    required(&p, "id")?,
                                )
                                .map_err(db_error)?
                            {
                                return Err(missing());
                            }
                            Ok(json!({"ok":true}))
                        }
                    }
                })
                .await
            }
            "ai_chat_send" => self.send_chat(p, settings).await,
            "ai_model_delete" | "ai_model_load" | "ai_model_unload" => {
                let name = required(&p, "name")?;
                if method == "ai_model_delete" && required(&p, "confirmName")? != name {
                    return Err(error(
                        "invalid_input",
                        "Confirmation must match the model name",
                    ));
                }
                let adapter = OllamaAdapter::new(
                    &settings.base_url,
                    Duration::from_secs(u64::from(settings.request_timeout_sec)),
                )
                .map_err(db_error)?;
                match method {
                    "ai_model_delete" => {
                        adapter
                            .delete(name)
                            .await
                            .map_err(|e| error(e.code, e.message))?;
                        Ok(json!({"deleted":true}))
                    }
                    "ai_model_load" => {
                        adapter
                            .keep_alive(name, json!(settings.keep_alive))
                            .await
                            .map_err(|e| error(e.code, e.message))?;
                        Ok(json!({"ok":true}))
                    }
                    _ => {
                        adapter
                            .keep_alive(name, json!(0))
                            .await
                            .map_err(|e| error(e.code, e.message))?;
                        Ok(json!({"ok":true}))
                    }
                }
            }
            "ai_status" => {
                let mut runtime = json!({"kind":"ollama", "ownership":"external", "reachable":false,"baseUrl":settings.base_url});
                if settings.enabled {
                    let adapter = OllamaAdapter::new(&settings.base_url, Duration::from_secs(5))
                        .map_err(db_error)?;
                    match adapter.version().await {
                        Ok(v) => {
                            runtime["reachable"] = json!(true);
                            if let Some(version) = v.get("version") {
                                runtime["version"] = version.clone();
                            }
                        }
                        Err(e) => {
                            runtime["error"] = json!({"code":e.code,"message":e.message});
                        }
                    }
                }
                Ok(
                    json!({"enabled":settings.enabled,"runtime":runtime,"queue":{"running":0,"waiting":0,"maxConcurrent":settings.max_concurrent,"queueMax":settings.queue_max},"checkedAt":chrono::Utc::now().to_rfc3339()}),
                )
            }
            "ai_hardware" => {
                let path = self.root.join("ai");
                tokio::task::spawn_blocking(move || Ok(json!(hostify_ai::hardware::probe(&path))))
                    .await
                    .map_err(|e| error("internal", e))?
            }
            "ai_models" | "ai_catalog" => {
                let adapter = OllamaAdapter::new(&settings.base_url, Duration::from_secs(5))
                    .map_err(db_error)?;
                let (tags, ps) = tokio::join!(adapter.tags(), adapter.ps());
                if method == "ai_catalog" {
                    let hardware = {
                        let path = self.root.join("ai");
                        tokio::task::spawn_blocking(move || hostify_ai::hardware::probe(&path))
                            .await
                            .map_err(|e| error("internal", e))?
                    };
                    let installed = tags
                        .ok()
                        .and_then(|v| v.get("models").and_then(Value::as_array).cloned())
                        .unwrap_or_default();
                    let mut entries =
                        hostify_ai::catalog::catalog().map_err(|e| error("internal", e))?;
                    for entry in entries
                        .as_array_mut()
                        .ok_or_else(|| error("internal", "Invalid catalog"))?
                    {
                        let id = entry["id"].as_str().unwrap_or("");
                        entry["installed"] =
                            json!(installed.iter().any(|m| m["name"].as_str() == Some(id)));
                        entry["compatibility"] = json!(hostify_ai::catalog::compatibility(
                            entry["downloadBytes"].as_u64(),
                            hardware.ram_available_bytes,
                            settings.num_ctx
                        ));
                    }
                    Ok(entries)
                } else {
                    let tags = tags.map_err(|e| error(e.code, e.message))?;
                    let ps = ps.map_err(|e| error(e.code, e.message))?;
                    let mut installed: Vec<Value> = tags["models"].as_array().unwrap_or(&vec![]).iter().map(|m| json!({"name":m["name"],"sizeBytes":m["size"],"modifiedAt":m["modified_at"],"family":m["details"]["family"],"quantization":m["details"]["quantization_level"]})).collect();
                    self.add_capabilities(&adapter, &mut installed).await;
                    let loaded: Vec<Value> = ps["models"].as_array().unwrap_or(&vec![]).iter().map(|m| json!({"name":m["name"],"sizeBytes":m["size"],"vramBytes":m["size_vram"],"expiresAt":m["expires_at"]})).collect();
                    Ok(
                        json!({"installed":installed,"loaded":loaded,"defaultModel":settings.default_model}),
                    )
                }
            }
            _ => {
                let method = method.to_owned();
                self.work(move |db| {
                    let missing = || error("not_found", "Conversation not found");
                    match method.as_str() {
                        "ai_conversations" => Ok(json!(db.list_conversations("owner", optional(&p,"query")?).map_err(db_error)?)),
                        "ai_conversation" => Ok(json!(db.get_conversation("owner", required(&p,"id")?).map_err(db_error)?.ok_or_else(missing)?)),
                        "ai_conversation_create" => { let title = optional(&p,"title")?.unwrap_or("New conversation"); let model = optional(&p,"model")?; let id = uuid::Uuid::new_v4().to_string(); db.create_conversation("owner", &id, title, model).map_err(db_error)?; Ok(json!(db.get_conversation("owner", &id).map_err(db_error)?.ok_or_else(missing)?)) },
                        "ai_conversation_rename" => { if !db.rename_conversation("owner", required(&p,"id")?, required(&p,"title")?).map_err(db_error)? { return Err(missing()); } Ok(json!({"ok":true})) },
                        "ai_conversation_delete" => { if !db.delete_conversation("owner", required(&p,"id")?).map_err(db_error)? { return Err(missing()); } Ok(json!({"ok":true})) },
                        "ai_conversation_export" => { let id = required(&p,"id")?; let format = required(&p,"format")?; if !matches!(format,"md"|"json") { return Err(error("invalid_input","Invalid export format")); } let content = db.export_conversation("owner",id,format).map_err(db_error)?.ok_or_else(missing)?; Ok(json!({"content":content,"filename":format!("conversation-{id}.{format}")})) },
                        _ => Err(error("not_found", "Unknown AI method")),
                    }
                }).await
            }
        }
    }
}
