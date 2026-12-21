//! Desktop-only administration of the gateway, keys and model sources, reached only through the
//! engine pipe. None of this is routed by the gateway.
use crate::ai::{AiService, db_error, error, optional, required};
use anyhow::Result;
use hostify_ai::{
    AiSettings, GatewayConfig,
    api_keys::ApiKeyInput,
    model_source::{
        ModelId, ModelInfo, ModelSourceError, SourceClient, SourceUrl, validate_model_name,
    },
    runtime::{OllamaAdapter, RuntimeAdapter},
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{io::Read, path::PathBuf, time::Duration};

const MAX_MODEL_FILE: u64 = 256 * 1024 * 1024 * 1024;
/// A pull or a local import can transfer a very large file, far past the normal request timeout.
pub(crate) const LONG_OP_TIMEOUT: Duration = Duration::from_secs(6 * 60 * 60);

fn source_error(e: ModelSourceError) -> anyhow::Error {
    error(e.code, e.message)
}
fn key_error(e: hostify_ai::Error) -> anyhow::Error {
    match e {
        hostify_ai::Error::InvalidInput => error(
            "invalid_input",
            "Check the name, scopes, expiry and limits.",
        ),
        other => db_error(other),
    }
}

/// Where Ollama keeps models, when that can be known: its documented setting, then its default.
fn model_directory() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("OLLAMA_MODELS").filter(|p| !p.is_empty()) {
        return Some(PathBuf::from(path));
    }
    let path = PathBuf::from(std::env::var_os("USERPROFILE")?)
        .join(".ollama")
        .join("models");
    path.exists().then_some(path)
}

async fn local_facts() -> (Option<String>, Option<u64>, Option<u64>) {
    tokio::task::spawn_blocking(|| {
        let directory = model_directory();
        let hardware = directory.as_deref().map(hostify_ai::hardware::probe);
        (
            directory.map(|d| d.display().to_string()),
            hardware.as_ref().and_then(|h| h.disk_free_bytes),
            hardware.as_ref().and_then(|h| h.ram_available_bytes),
        )
    })
    .await
    .unwrap_or((None, None, None))
}

/// Adds what is true of this computer. A source never supplies these values.
fn with_local_facts(
    info: ModelInfo,
    facts: &(Option<String>, Option<u64>, Option<u64>),
    context: u32,
) -> Value {
    let size = info.download_bytes;
    let mut value = json!(info);
    value["destination"] = json!(facts.0);
    value["diskFreeBytes"] = json!(facts.1);
    value["estRamBytes"] =
        json!(size.map(|bytes| hostify_ai::catalog::estimate_bytes(bytes, context)));
    value["compatibility"] = json!(hostify_ai::catalog::compatibility(size, facts.2, context));
    value
}

fn catalog_info(entry: &Value) -> ModelInfo {
    ModelInfo {
        name: entry["id"].as_str().unwrap_or_default().to_owned(),
        source: "catalog",
        runnable: Some(true),
        unsupported_reason: None,
        download_bytes: entry["downloadBytes"].as_u64(),
        format: Some("gguf".into()),
        quantization: entry["quantization"].as_str().map(str::to_owned),
        architecture: None,
        license: entry["license"]["name"].as_str().map(|name| {
            hostify_ai::model_source::ModelLicense {
                name: name.to_owned(),
                url: entry["license"]["url"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned(),
            }
        }),
        gated: Some(false),
        revision: None,
        source_url: entry["sourceUrl"].as_str().unwrap_or_default().to_owned(),
        gguf_files: None,
    }
}

impl AiService {
    fn sources(&self) -> Result<SourceClient> {
        let bases = self
            .source_bases
            .lock()
            .map_err(|e| error("internal", e))?
            .clone();
        match bases {
            Some((ollama, hf)) => SourceClient::with_bases(ollama, hf),
            None => SourceClient::new(),
        }
        .map_err(source_error)
    }
    /// Test use only: points the fixed metadata sources at a local double.
    #[doc(hidden)]
    pub fn set_source_bases(&self, ollama: SourceUrl, hf: SourceUrl) {
        if let Ok(mut bases) = self.source_bases.lock() {
            *bases = Some((ollama, hf));
        }
    }

    async fn gateway_status(&self, settings: &AiSettings) -> Result<Value> {
        let config: GatewayConfig = serde_json::from_value(
            self.work(|db| Ok(json!(db.gateway_config().map_err(db_error)?)))
                .await?,
        )
        .map_err(|e| error("internal", e))?;
        let state = self.gateway.state();
        let reachable = match OllamaAdapter::new(&settings.base_url, Duration::from_secs(2)) {
            Ok(adapter) => adapter.version().await.is_ok(),
            Err(_) => false,
        };
        let listening = if state.error.is_some() {
            "failed"
        } else if state.running {
            "running"
        } else {
            "stopped"
        };
        Ok(json!({
            "enabled":config.enabled,"port":config.port,"corsOrigins":config.cors_origins,"state":listening,
            "url":format!("http://127.0.0.1:{}", config.port),
            "error":state.error.map(|(code, message)| json!({"code":code,"message":message})),
            "activeRequests":state.active_requests,"ready":state.running && reachable,"runtimeReachable":reachable,
        }))
    }

    /// Applies the saved configuration. Called at engine startup and when AI is switched back on.
    pub async fn gateway_restore(&self) {
        let Some(service) = self.me.upgrade() else {
            return;
        };
        // Saving unrelated settings must not cut off requests that are running.
        if self.gateway.state().running {
            return;
        }
        let Ok(value) = self.work(|db| Ok(json!({"gateway":db.gateway_config().map_err(db_error)?,"enabled":db.settings().map_err(db_error)?.enabled}))).await else {
            return;
        };
        if value["enabled"] == true
            && let Ok(config) = serde_json::from_value::<GatewayConfig>(value["gateway"].clone())
            && config.enabled
        {
            self.gateway.apply(service, config).await;
        }
    }

    pub(crate) async fn admin_dispatch(
        &self,
        method: &str,
        p: Value,
        settings: &AiSettings,
    ) -> Result<Value> {
        match method {
            "ai_gateway_status" => self.gateway_status(settings).await,
            "ai_gateway_configure" => {
                let config: GatewayConfig =
                    serde_json::from_value(p).map_err(|e| error("invalid_input", e))?;
                config
                    .validate()
                    .map_err(|_| error("invalid_input", "Check the port and allowed origins."))?;
                let saved = config.clone();
                self.work(move |db| {
                    db.set_gateway_config(&saved).map_err(db_error)?;
                    Ok(json!({}))
                })
                .await?;
                let service = self
                    .me
                    .upgrade()
                    .ok_or_else(|| error("internal", "AI service stopped"))?;
                self.gateway.apply(service, config).await;
                self.gateway_status(settings).await
            }
            "ai_api_keys" => {
                self.work(|db| Ok(json!(db.api_keys_list().map_err(db_error)?)))
                    .await
            }
            "ai_api_key_create" | "ai_api_key_update" => {
                let id = if method == "ai_api_key_update" {
                    Some(required(&p, "id")?.to_owned())
                } else {
                    None
                };
                let mut fields = p;
                if let Some(object) = fields.as_object_mut() {
                    object.remove("id");
                }
                let input: ApiKeyInput =
                    serde_json::from_value(fields).map_err(|e| error("invalid_input", e))?;
                for model in input.raw_models.iter().flatten() {
                    validate_model_name(model).map_err(source_error)?;
                }
                self.work(move |db| {
                    for assistant in input.assistant_ids.iter().flatten() {
                        if db
                            .assistant("owner", assistant)
                            .map_err(db_error)?
                            .is_none()
                        {
                            return Err(error(
                                "invalid_input",
                                "A selected assistant no longer exists.",
                            ));
                        }
                    }
                    match id {
                        Some(id) => db
                            .api_key_update(&id, &input)
                            .map_err(key_error)?
                            .ok_or_else(|| error("not_found", "Key not found")),
                        None => {
                            let (key, secret) = db.api_key_create(&input).map_err(key_error)?;
                            Ok(json!({"key":key,"secret":secret}))
                        }
                    }
                })
                .await
            }
            "ai_api_key_revoke" => {
                let id = required(&p, "id")?.to_owned();
                let task = id.clone();
                let key = self
                    .work(move |db| {
                        db.api_key_revoke(&task).map_err(db_error)?;
                        db.api_key_get(&task)
                            .map_err(db_error)?
                            .ok_or_else(|| error("not_found", "Key not found"))
                    })
                    .await?;
                // After the row is revoked, so a new request cannot slip in behind the cancel.
                self.gateway.cancel_key(&id);
                Ok(key)
            }
            "ai_api_key_rotate" => {
                let id = required(&p, "id")?.to_owned();
                let grace = p["graceSeconds"].as_u64().unwrap_or(0);
                let grace = u32::try_from(grace)
                    .map_err(|_| error("invalid_input", "Invalid grace period"))?;
                let task = id.clone();
                let rotated = self
                    .work(move |db| {
                        let (key, secret) = db
                            .api_key_rotate(&task, grace)
                            .map_err(key_error)?
                            .ok_or_else(|| error("not_found", "Key not found"))?;
                        Ok(json!({"key":key,"secret":secret}))
                    })
                    .await?;
                if grace == 0 {
                    self.gateway.cancel_key(&id);
                }
                Ok(rotated)
            }
            "ai_api_usage" => {
                let id = optional(&p, "id")?.map(str::to_owned);
                let days = p["days"].as_u64().unwrap_or(30).clamp(1, 366) as u32;
                self.work(move |db| db.api_usage(id.as_deref(), days).map_err(db_error))
                    .await
            }
            "ai_model_inspect" => {
                let name = required(&p, "name")?;
                let id = validate_model_name(name).map_err(source_error)?;
                let info = self.sources()?.inspect(&id).await.map_err(source_error)?;
                Ok(with_local_facts(
                    info,
                    &local_facts().await,
                    settings.num_ctx,
                ))
            }
            "ai_model_search" => {
                let query = required(&p, "query")?.trim().to_owned();
                let lower = query.to_lowercase();
                let catalog = hostify_ai::catalog::catalog().map_err(|e| error("internal", e))?;
                let curated: Vec<ModelInfo> = catalog
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|entry| {
                        entry["id"].as_str().is_some_and(|id| id.contains(&lower))
                            || entry["name"]
                                .as_str()
                                .is_some_and(|name| name.to_lowercase().contains(&lower))
                    })
                    .map(catalog_info)
                    .collect();
                let remote = self.sources()?.search(&query, 20).await;
                // A source outage must not hide the recommended list, but with nothing to show it is the answer.
                let found = match remote {
                    Ok(found) => found,
                    Err(e) if curated.is_empty() => return Err(source_error(e)),
                    Err(_) => Vec::new(),
                };
                let facts = local_facts().await;
                Ok(json!(
                    curated
                        .into_iter()
                        .chain(found)
                        .map(|info| with_local_facts(info, &facts, settings.num_ctx))
                        .collect::<Vec<_>>()
                ))
            }
            "ai_model_import" => self.import_model(p, settings.clone()).await,
            "ai_eval_runs" => {
                let id = required(&p, "assistantId")?.to_owned();
                self.work(move |db| Ok(json!(db.eval_runs(&id).map_err(db_error)?)))
                    .await
            }
            _ => Err(error("not_found", "Unknown AI method")),
        }
    }

    /// Returns the name to hand to Ollama, after refusing a download the disk cannot hold.
    pub(crate) async fn check_pull(&self, name: &str) -> Result<String> {
        let id = validate_model_name(name).map_err(source_error)?;
        let catalog = hostify_ai::catalog::catalog().map_err(|e| error("internal", e))?;
        let curated = catalog
            .as_array()
            .into_iter()
            .flatten()
            .find(|entry| entry["id"].as_str() == Some(name));
        let info = match curated {
            Some(entry) => Some(catalog_info(entry)),
            // Size is advisory here: if the source is down, Ollama's own result still decides.
            None => match self.sources() {
                Ok(sources) => sources.inspect(&id).await.ok(),
                Err(_) => None,
            },
        };
        if let Some(info) = &info {
            if info.runnable == Some(false) {
                return Err(error(
                    "invalid_model_name",
                    info.unsupported_reason
                        .as_deref()
                        .unwrap_or("This model cannot run through Hostify."),
                ));
            }
            if let (Some(size), (_, Some(free), _)) = (info.download_bytes, local_facts().await)
                && free < size.saturating_add(size / 10)
            {
                return Err(error(
                    "insufficient_disk",
                    "There is not enough free disk space for this download.",
                ));
            }
        }
        Ok(match id {
            ModelId::Ollama { name, tag } => match tag {
                Some(tag) => format!("{name}:{tag}"),
                None => name,
            },
            ModelId::HuggingFace { owner, repo, quant } => match quant {
                Some(quant) => format!("hf.co/{owner}/{repo}:{quant}"),
                None => format!("hf.co/{owner}/{repo}"),
            },
        })
    }

    async fn import_model(&self, p: Value, settings: AiSettings) -> Result<Value> {
        let name = required(&p, "name")?.to_owned();
        if !matches!(
            validate_model_name(&name).map_err(source_error)?,
            ModelId::Ollama { .. }
        ) {
            return Err(error(
                "invalid_model_name",
                "Use a plain model name for an imported file.",
            ));
        }
        let path = PathBuf::from(required(&p, "path")?);
        let checked = path.clone();
        let size = tokio::task::spawn_blocking(move || check_model_file(&checked))
            .await
            .map_err(|e| error("internal", e))??;
        let timeout_adapter =
            OllamaAdapter::new(&settings.base_url, LONG_OP_TIMEOUT).map_err(db_error)?;
        let tags = timeout_adapter
            .tags()
            .await
            .map_err(|e| error(e.code, e.message))?;
        if tags["models"].as_array().is_some_and(|models| {
            models.iter().any(|m| {
                m["name"]
                    .as_str()
                    .is_some_and(|n| crate::ai::model_names_match(n, &name))
            })
        }) {
            return Err(error(
                "invalid_input",
                "A model with this name is already installed. Choose another name.",
            ));
        }
        if let (_, Some(free), _) = local_facts().await
            && free < size.saturating_add(size / 10)
        {
            return Err(error(
                "insufficient_disk",
                "There is not enough free disk space to copy this file.",
            ));
        }
        let op_id = uuid::Uuid::new_v4().to_string();
        let cancel = self.begin_model_op(&op_id, "import").await?;
        let (store, task_id, service) = (self.store.clone(), op_id.clone(), self.me.upgrade());
        tokio::spawn(async move {
            let emit = |extra: Value| {
                let mut event =
                    json!({"opId":task_id,"kind":"import","model":name,"state":"running"});
                if let (Some(event), Some(extra)) = (event.as_object_mut(), extra.as_object()) {
                    event.extend(extra.clone());
                }
                store.emit("ai_op", event);
            };
            emit(json!({"status":"Checking file"}));
            let result = async {
                let hash_path = path.clone();
                let hash_cancel = cancel.clone();
                let digest =
                    tokio::task::spawn_blocking(move || hash_file(&hash_path, &hash_cancel))
                        .await
                        .map_err(|e| hostify_ai::runtime::RuntimeError {
                            code: "internal",
                            message: e.to_string(),
                        })??;
                emit(json!({"status":"Copying into Ollama"}));
                timeout_adapter.push_blob(&path, &digest, &cancel).await?;
                emit(json!({"status":"Creating model"}));
                let mut callback = |progress: Value| {
                    if let Some(status) = progress.get("status").and_then(Value::as_str) {
                        emit(json!({"status":status}));
                    }
                };
                timeout_adapter
                    .create_from_blob(&name, "model.gguf", &digest, &cancel, &mut callback)
                    .await
            }
            .await;
            let state = match &result {
                Ok(()) => "done",
                Err(e) if e.code == "cancelled" => "cancelled",
                Err(_) => "failed",
            };
            if let Some(service) = service {
                service.end_model_op(&task_id, state).await;
            }
            let mut event = json!({"opId":task_id,"kind":"import","model":name,"state":state});
            if let Err(e) = result
                && e.code != "cancelled"
            {
                event["error"] = json!({"code":e.code,"message":e.message});
            }
            store.emit("ai_op", event);
        });
        Ok(json!({"opId":op_id}))
    }

    /// Hides models that cannot chat from assistants. An unknown declaration is not rejected:
    /// missing metadata is not proof of anything, and the runtime's own error still applies.
    pub(crate) async fn check_model_can_chat(
        &self,
        adapter: &OllamaAdapter,
        model: &str,
    ) -> Result<()> {
        if let Ok(shown) = adapter.show(model).await
            && let Some(declared) = shown["capabilities"].as_array()
        {
            let has = |name: &str| declared.iter().any(|c| c.as_str() == Some(name));
            if has("embedding") && !has("completion") {
                return Err(error(
                    "model_incompatible",
                    "This model only produces embeddings, so it cannot be used by an assistant.",
                ));
            }
        }
        Ok(())
    }

    /// Declared capabilities from the runtime, and chat tests Hostify really ran.
    pub(crate) async fn add_capabilities(&self, adapter: &OllamaAdapter, installed: &mut [Value]) {
        let tests = self
            .work(|db| db.model_tests().map_err(db_error))
            .await
            .unwrap_or_else(|_| json!({}));
        let names: Vec<String> = installed
            .iter()
            .filter_map(|m| m["name"].as_str().map(str::to_owned))
            .collect();
        let shown =
            futures_util::future::join_all(names.iter().map(|name| adapter.show(name))).await;
        for (model, shown) in installed.iter_mut().zip(shown) {
            let shown = shown.unwrap_or(Value::Null);
            let context = shown["model_info"].as_object().and_then(|info| {
                info.iter()
                    .find(|(key, _)| key.ends_with(".context_length"))
                    .and_then(|(_, value)| value.as_u64())
            });
            let mut tested = json!({});
            if let Some(result) = model["name"]
                .as_str()
                .map(|name| &tests[name])
                .filter(|t| t.is_object())
            {
                tested["chat"] = result.clone();
            }
            model["capabilities"] = json!({
                "declared":shown.get("capabilities"),"tested":tested,"contextLength":context,
                "family":shown.pointer("/details/family"),"format":shown.pointer("/details/format"),"quantization":shown.pointer("/details/quantization_level"),
            });
        }
    }
}

/// A regular GGUF file at a path the user picked. Links are refused, so a path cannot lead elsewhere.
fn check_model_file(path: &std::path::Path) -> Result<u64> {
    let bad = |message: &str| error("unsafe_path", message);
    if !path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("gguf"))
    {
        return Err(error(
            "unsupported_format",
            "Only .gguf files can be imported.",
        ));
    }
    let meta = std::fs::symlink_metadata(path).map_err(|_| bad("The file could not be read."))?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(bad(
                "Links and cloud placeholder files cannot be imported. Copy the file to a regular folder.",
            ));
        }
    }
    if !meta.is_file() || meta.file_type().is_symlink() {
        return Err(bad("Choose a regular file."));
    }
    if meta.len() > MAX_MODEL_FILE {
        return Err(error(
            "file_too_large",
            "This file is larger than the 256 GB limit.",
        ));
    }
    let mut magic = [0u8; 4];
    std::fs::File::open(path)
        .and_then(|mut file| file.read_exact(&mut magic))
        .map_err(|_| error("unsupported_format", "This is not a valid GGUF file."))?;
    if &magic != b"GGUF" {
        return Err(error(
            "unsupported_format",
            "This is not a valid GGUF file.",
        ));
    }
    Ok(meta.len())
}

fn hash_file(
    path: &std::path::Path,
    cancel: &tokio_util::sync::CancellationToken,
) -> std::result::Result<String, hostify_ai::runtime::RuntimeError> {
    let failed = || hostify_ai::runtime::RuntimeError {
        code: "extraction_failed",
        message: "The model file could not be read".into(),
    };
    let mut file = std::fs::File::open(path).map_err(|_| failed())?;
    let mut hash = Sha256::new();
    let mut buffer = vec![0u8; 1024 * 1024];
    loop {
        if cancel.is_cancelled() {
            return Err(hostify_ai::runtime::RuntimeError {
                code: "cancelled",
                message: "Cancelled".into(),
            });
        }
        let read = file.read(&mut buffer).map_err(|_| failed())?;
        if read == 0 {
            break;
        }
        hash.update(&buffer[..read]);
    }
    Ok(format!("sha256:{:x}", hash.finalize()))
}
