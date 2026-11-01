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

fn error(code: &str, message: impl ToString) -> anyhow::Error {
    anyhow!(json!({"code":code,"message":message.to_string()}).to_string())
}
fn db_error(e: hostify_ai::Error) -> anyhow::Error {
    let code = match e {
        hostify_ai::Error::InvalidInput | hostify_ai::Error::InvalidUrl => "invalid_input",
        _ => "internal",
    };
    error(code, e)
}
fn required<'a>(p: &'a Value, key: &str) -> Result<&'a str> {
    p.get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| error("invalid_input", format!("{key} is required")))
}
fn optional<'a>(p: &'a Value, key: &str) -> Result<Option<&'a str>> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s)),
        _ => Err(error("invalid_input", format!("{key} must be text"))),
    }
}

pub struct AiService {
    root: PathBuf,
    db: tokio::sync::OnceCell<Arc<Mutex<AiDatabase>>>,
    scheduler: Mutex<Option<(u32, u32, Arc<Scheduler>)>>,
    store: Arc<crate::state::Store>,
    operations: Arc<Mutex<HashMap<String, tokio_util::sync::CancellationToken>>>,
    pulls: Arc<Mutex<HashMap<String, tokio_util::sync::CancellationToken>>>,
}
impl AiService {
    pub fn new(store: Arc<crate::state::Store>) -> Self {
        let root = store.root.clone();
        Self {
            root,
            db: tokio::sync::OnceCell::new(),
            scheduler: Mutex::new(None),
            store,
            operations: Arc::new(Mutex::new(HashMap::new())),
            pulls: Arc::new(Mutex::new(HashMap::new())),
        }
    }
    async fn database(&self) -> Result<Arc<Mutex<AiDatabase>>> {
        let root = self.root.clone();
        self.db
            .get_or_try_init(|| async move {
                tokio::task::spawn_blocking(move || {
                    AiDatabase::open(&root)
                        .map(|db| Arc::new(Mutex::new(db)))
                        .map_err(db_error)
                })
                .await
                .map_err(|e| error("internal", e))?
            })
            .await
            .cloned()
    }
    async fn work<F>(&self, f: F) -> Result<Value>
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
        let content = required(&p, "content")?.to_owned();
        let model = optional(&p, "model")?
            .filter(|s| !s.trim().is_empty())
            .map(str::to_owned)
            .or_else(|| {
                settings
                    .default_model
                    .clone()
                    .filter(|s| !s.trim().is_empty())
            })
            .ok_or_else(|| error("model_missing", "No model selected"))?;
        let regenerate = optional(&p, "regenerateMessageId")?.map(str::to_owned);
        hostify_ai::scheduler::check_input(&content, &settings)
            .map_err(|e| error(e.code, e.message))?;
        let op_id = uuid::Uuid::new_v4().to_string();
        let user_id = uuid::Uuid::new_v4().to_string();
        let assistant_id = uuid::Uuid::new_v4().to_string();
        let cancel = tokio_util::sync::CancellationToken::new();
        let scheduler;
        {
            let mut ops = self.operations.lock().map_err(|e| error("internal", e))?;
            let mut current = self.scheduler.lock().map_err(|e| error("internal", e))?;
            if ops.is_empty()
                && current.as_ref().is_none_or(|(concurrent, queued, _)| {
                    *concurrent != settings.max_concurrent || *queued != settings.queue_max
                })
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
            let (concurrent, queued, active_scheduler) = current.as_ref().unwrap();
            if ops.len() >= (*concurrent + *queued) as usize {
                return Err(error("queue_full", "Queue is full"));
            }
            scheduler = active_scheduler.clone();
            ops.insert(op_id.clone(), cancel.clone());
        }
        let cid = conversation_id.clone();
        let uid = user_id.clone();
        let aid = assistant_id.clone();
        let text = content.clone();
        let prepared = self
            .work(move |db| {
                let conversation = db
                    .get_conversation("owner", &cid)
                    .map_err(db_error)?
                    .ok_or_else(|| error("not_found", "Conversation not found"))?;
                if let Some(id) = regenerate {
                    if !conversation
                        .messages
                        .iter()
                        .any(|m| m.id == id && m.role == "assistant")
                    {
                        return Err(error("not_found", "Message not found"));
                    }
                }
                db.append_message("owner", &cid, &uid, "user", &text, "complete")
                    .map_err(db_error)?;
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
            let result = (|| -> std::result::Result<(), hostify_ai::runtime::RuntimeError> {
                let mut db = AiDatabase::open_existing(&root).map_err(|e| {
                    hostify_ai::runtime::RuntimeError {
                        code: "internal",
                        message: e.to_string(),
                    }
                })?;
                let adapter = OllamaAdapter::new(
                    &settings.base_url,
                    Duration::from_secs(u64::from(settings.request_timeout_sec)),
                )
                .map_err(|e| hostify_ai::runtime::RuntimeError {
                    code: "internal",
                    message: e.to_string(),
                })?;
                handle.block_on(hostify_ai::scheduler::chat(
                    &adapter,
                    &scheduler,
                    &mut db,
                    &settings,
                    "owner",
                    &task_cid,
                    &task_aid,
                    &model,
                    &content,
                    &cancel,
                    &mut callback,
                ))
            })();
            drop(callback);
            if !pending.is_empty() {
                std::thread::sleep(Duration::from_millis(50).saturating_sub(last.elapsed()));
                emit_delta(&pending);
            }
            let status = match &result {
                Ok(()) => "complete",
                Err(e) if e.code == "cancelled" => "stopped",
                Err(_) => "failed",
            };
            let mut usage = None;
            if let Ok(db) = AiDatabase::open_existing(&root) {
                if let Ok(Some(conversation)) = db.get_conversation("owner", &task_cid) {
                    if let Some(message) = conversation.messages.iter().find(|m| m.id == task_aid) {
                        usage = message.usage.clone();
                        if message.status == "streaming" {
                            let _ = db.update_message(
                                "owner",
                                &task_aid,
                                &message.content,
                                status,
                                usage.as_ref(),
                            );
                        }
                    }
                }
            }
            if let Ok(mut map) = ops.lock() {
                map.remove(&task_op);
            }
            let mut event = json!({"opId":task_op,"conversationId":task_cid,"messageId":task_aid,"done":true,"status":status});
            if let Err(e) = result {
                if e.code != "cancelled" {
                    event["error"] = json!({"code":e.code,"message":e.message});
                }
            }
            if let Some(usage) = usage {
                event["usage"] = usage;
            }
            store.emit("ai_chat", event);
        });
        Ok(json!({"opId":op_id,"userMessageId":user_id,"assistantMessageId":assistant_id}))
    }
    async fn benchmark(&self, p: Value, settings: AiSettings) -> Result<Value> {
        let model = required(&p, "model")?.to_owned();
        let op_id = uuid::Uuid::new_v4().to_string();
        let task_id = op_id.clone();
        let store = self.store.clone();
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
        let model = required(&p, "name")?.to_owned();
        let catalog = hostify_ai::catalog::catalog().map_err(|e| error("internal", e))?;
        if !catalog.as_array().is_some_and(|entries| {
            entries
                .iter()
                .any(|entry| entry["id"].as_str() == Some(&model))
        }) {
            return Err(error("invalid_input", "Model is not in the catalog"));
        }
        let op_id = uuid::Uuid::new_v4().to_string();
        let id = op_id.clone();
        self.work(move |db| {
            db.create_operation("owner", &id, "pull")
                .map_err(db_error)?;
            Ok(json!({}))
        })
        .await?;
        let cancel = tokio_util::sync::CancellationToken::new();
        self.pulls
            .lock()
            .map_err(|e| error("internal", e))?
            .insert(op_id.clone(), cancel.clone());
        let pulls = self.pulls.clone();
        let store = self.store.clone();
        let root = self.root.clone();
        let task_id = op_id.clone();
        tokio::spawn(async move {
            let db_root = root.clone();
            let db_id = task_id.clone();
            let _ = tokio::task::spawn_blocking(move || {
                if let Ok(db) = AiDatabase::open_existing(&db_root) {
                    let _ = db.set_operation_state("owner", &db_id, "running");
                }
            })
            .await;
            let result = match OllamaAdapter::new(
                &settings.base_url,
                Duration::from_secs(u64::from(settings.request_timeout_sec)),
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
    pub async fn dispatch(&self, method: &str, p: Value) -> Result<Value> {
        const METHODS: &[&str] = &[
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
        if !METHODS.contains(&method) {
            return Err(error("not_found", "Unknown AI method"));
        }
        if method == "ai_settings_set" {
            let settings: AiSettings =
                serde_json::from_value(p).map_err(|e| error("invalid_input", e))?;
            return self
                .work(move |db| {
                    db.set_settings(&settings).map_err(db_error)?;
                    Ok(json!(settings))
                })
                .await;
        }
        let settings: AiSettings = serde_json::from_value(
            self.work(|db| Ok(json!(db.settings().map_err(db_error)?)))
                .await?,
        )
        .map_err(|e| error("internal", e))?;
        if method == "ai_settings_get" {
            return Ok(json!(settings));
        }
        if !settings.enabled && method != "ai_status" {
            return Err(error("disabled", "AI is disabled"));
        }
        match method {
            "ai_benchmark" => self.benchmark(p, settings).await,
            "ai_model_pull" => self.pull_model(p, settings).await,
            "ai_op_cancel" => {
                let id = required(&p, "opId")?;
                let pulls = self.pulls.lock().map_err(|e| error("internal", e))?;
                let cancelled = pulls.get(id).is_some_and(|token| {
                    token.cancel();
                    true
                });
                Ok(json!({"cancelled":cancelled}))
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
                    let installed: Vec<Value> = tags["models"].as_array().unwrap_or(&vec![]).iter().map(|m| json!({"name":m["name"],"sizeBytes":m["size"],"modifiedAt":m["modified_at"],"family":m["details"]["family"],"quantization":m["details"]["quantization_level"]})).collect();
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
