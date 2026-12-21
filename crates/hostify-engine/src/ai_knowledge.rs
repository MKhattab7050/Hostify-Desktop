//! Knowledge import lifecycle: operations, the PDF child process and `ai_knowledge_*` IPC.
use crate::ai::{AiService, db_error, error, optional, required};
use crate::state::Store;
use anyhow::Result;
use hostify_ai::{
    AiDatabase,
    knowledge::{
        self, KnowledgeError,
        retrieve::{LexicalRetriever, Retriever},
    },
};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::sync::Semaphore;
use tokio_util::sync::CancellationToken;

const OWNER: &str = "owner";
const MAX_ACTIVE: usize = 9; // one running plus eight queued
const MAX_SOURCES: i64 = 200;
const EXTRACT_TIMEOUT: Duration = Duration::from_secs(120);
const IMPORT_TIMEOUT: Duration = Duration::from_secs(300);
const EXTRACT_MEMORY_MB: u64 = 1024;
const MAX_CHILD_OUTPUT: u64 = 16 * 1024 * 1024;
const CHUNK_BATCH: usize = 200;

type Ops = Arc<Mutex<HashMap<String, (String, CancellationToken)>>>;

#[derive(Clone)]
pub struct KnowledgeOps {
    slot: Arc<Semaphore>,
    ops: Ops,
}
impl KnowledgeOps {
    pub fn new() -> Self {
        Self {
            slot: Arc::new(Semaphore::new(1)),
            ops: Arc::new(Mutex::new(HashMap::new())),
        }
    }
    pub fn cancel(&self, op: &str) -> bool {
        self.ops
            .lock()
            .ok()
            .and_then(|ops| ops.get(op).map(|(_, token)| token.cancel()))
            .is_some()
    }
    /// True when a running job will clean up after itself.
    fn cancel_source(&self, source: &str) -> bool {
        let mut found = false;
        if let Ok(ops) = self.ops.lock() {
            for (id, token) in ops.values() {
                if id == source {
                    token.cancel();
                    found = true;
                }
            }
        }
        found
    }
    /// Takes the queue place and the source together, before any slow preparation, so two
    /// simultaneous updates cannot both pass. Dropping the result releases them.
    fn admit(&self, source: &str) -> Result<Admission> {
        let mut ops = self.ops.lock().map_err(|e| error("internal", e))?;
        if ops.len() >= MAX_ACTIVE {
            return Err(error(
                "queue_full",
                "Too many documents are being imported. Wait for one to finish.",
            ));
        }
        if ops.values().any(|(id, _)| id == source) {
            return Err(error(
                "invalid_input",
                "This source is already being updated. Wait for that to finish or cancel it.",
            ));
        }
        let op = uuid::Uuid::new_v4().to_string();
        let cancel = CancellationToken::new();
        ops.insert(op.clone(), (source.to_owned(), cancel.clone()));
        Ok(Admission {
            ops: self.ops.clone(),
            op,
            cancel,
        })
    }
}

struct Admission {
    ops: Ops,
    op: String,
    cancel: CancellationToken,
}
impl Drop for Admission {
    fn drop(&mut self) {
        if let Ok(mut ops) = self.ops.lock() {
            ops.remove(&self.op);
        }
    }
}

/// Windows can hold a file briefly after a child exits. Startup sweeps anything still left.
async fn remove_source_files(root: &Path, source: &str) {
    let dir = knowledge::source_dir(root, OWNER, source);
    for _ in 0..5 {
        if std::fs::remove_dir_all(&dir).is_ok() || !dir.exists() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    tracing::warn!("a deleted knowledge source could not be removed yet");
}
impl Default for KnowledgeOps {
    fn default() -> Self {
        Self::new()
    }
}

fn knowledge_error(e: KnowledgeError) -> anyhow::Error {
    error(e.code, e.message)
}

/// `hostify-engine ai-extract-pdf <input> <output>`. Runs apart from the engine because release
/// builds abort on panic, and a parser panic in the engine would stop hosted sites.
pub fn extract_pdf_child(input: &str, output: &str) -> Result<()> {
    let result = match knowledge::extract::extract_pdf_pages(Path::new(input)) {
        Ok(pages) => json!({"pages":pages}),
        Err(e) => json!({"error":{"code":e.code,"message":e.message}}),
    };
    std::fs::write(output, serde_json::to_vec(&result)?)?;
    Ok(())
}

/// The engine binary. Test binaries live one directory below it.
fn engine_exe() -> std::io::Result<PathBuf> {
    let current = std::env::current_exe()?;
    if current
        .file_stem()
        .is_some_and(|stem| stem == "hostify-engine")
    {
        return Ok(current);
    }
    Ok(current
        .parent()
        .and_then(Path::parent)
        .map(|dir| dir.join("hostify-engine.exe"))
        .unwrap_or(current))
}

enum Stop {
    Cancelled,
    Deleted,
    Failed(KnowledgeError),
}
impl From<KnowledgeError> for Stop {
    fn from(e: KnowledgeError) -> Self {
        Stop::Failed(e)
    }
}
fn internal(message: impl ToString) -> Stop {
    tracing::warn!("knowledge import failed: {}", message.to_string());
    Stop::Failed(KnowledgeError::new(
        "internal",
        "The import failed unexpectedly. Try again.",
    ))
}

async fn extract_pdf(input: &Path, cancel: &CancellationToken) -> Result<Vec<String>, Stop> {
    let failed = || KnowledgeError::new("extraction_failed", "The PDF could not be read.");
    let output = input.with_file_name("pages.json");
    let mut command = tokio::process::Command::new(engine_exe().map_err(internal)?);
    command
        .arg("ai-extract-pdf")
        .arg(input)
        .arg(&output)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true);
    #[cfg(windows)]
    command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    let mut child = command.spawn().map_err(internal)?;
    // Keep the job alive for the whole wait: closing it kills the child.
    #[cfg(windows)]
    let _job = {
        let job =
            crate::windows::Job::with_memory_limit(Some(EXTRACT_MEMORY_MB)).map_err(internal)?;
        if let Some(handle) = child.raw_handle() {
            job.assign(handle).map_err(internal)?;
        }
        job
    };
    let waited = tokio::select! {
        _ = cancel.cancelled() => { let _ = child.kill().await; let _ = std::fs::remove_file(&output); return Err(Stop::Cancelled); }
        waited = tokio::time::timeout(EXTRACT_TIMEOUT, child.wait()) => waited,
    };
    let status = match waited {
        Ok(status) => status.map_err(internal)?,
        Err(_) => {
            let _ = child.kill().await;
            let _ = std::fs::remove_file(&output);
            return Err(KnowledgeError::new(
                "extraction_timeout",
                "Reading this PDF took too long and was stopped.",
            )
            .into());
        }
    };
    let read = (|| {
        if !status.success() {
            return Err(failed());
        }
        let size = std::fs::metadata(&output).map_err(|_| failed())?.len();
        if size > MAX_CHILD_OUTPUT {
            return Err(KnowledgeError::new(
                "content_too_large",
                "The extracted text is too large.",
            ));
        }
        let value: Value = serde_json::from_slice(&std::fs::read(&output).map_err(|_| failed())?)
            .map_err(|_| failed())?;
        if let Some(code) = value["error"]["code"].as_str() {
            // The child only reports codes from a fixed list; anything else is a generic failure.
            let code = [
                "encrypted_pdf",
                "no_text",
                "too_many_pages",
                "content_too_large",
                "file_too_large",
            ]
            .into_iter()
            .find(|known| *known == code)
            .unwrap_or("extraction_failed");
            return Err(KnowledgeError::new(
                code,
                value["error"]["message"]
                    .as_str()
                    .unwrap_or("The PDF could not be read."),
            ));
        }
        serde_json::from_value::<Vec<String>>(value["pages"].clone()).map_err(|_| failed())
    })();
    let _ = std::fs::remove_file(&output);
    Ok(read?)
}

/// Runs a database step on a blocking thread with its own connection.
async fn with_db<T: Send + 'static>(
    root: &Path,
    step: impl FnOnce(&AiDatabase) -> Result<T, hostify_ai::Error> + Send + 'static,
) -> Result<T, Stop> {
    let root = root.to_path_buf();
    tokio::task::spawn_blocking(move || {
        let db = AiDatabase::open_existing(&root)?;
        step(&db)
    })
    .await
    .map_err(internal)?
    .map_err(|e| match e {
        hostify_ai::Error::SourceUnavailable => Stop::Deleted,
        other => internal(other),
    })
}

struct Job {
    root: PathBuf,
    store: Arc<Store>,
    slot: Arc<Semaphore>,
    source: String,
    revision: String,
    kind: String,
    op: String,
    cancel: CancellationToken,
}
impl Job {
    fn emit(&self, phase: &str, extra: Value) {
        let mut event =
            json!({"opId":self.op,"sourceId":self.source,"revisionId":self.revision,"phase":phase});
        if let (Some(event), Some(extra)) = (event.as_object_mut(), extra.as_object()) {
            event.extend(extra.clone());
        }
        self.store.emit("ai_knowledge", event);
    }
    async fn status(&self, status: &'static str) -> Result<(), Stop> {
        let revision = self.revision.clone();
        let found = with_db(&self.root, move |db| {
            db.knowledge_set_status(OWNER, &revision, status, None)
        })
        .await?;
        if found { Ok(()) } else { Err(Stop::Deleted) }
    }
    /// The child has exited by now, so nothing should still hold the files open.
    async fn finish_deleted(&self) {
        remove_source_files(&self.root, &self.source).await;
        self.emit("deleted", json!({}));
    }
    fn check(&self) -> Result<(), Stop> {
        if self.cancel.is_cancelled() {
            Err(Stop::Cancelled)
        } else {
            Ok(())
        }
    }
    async fn run(&self) -> Result<(), Stop> {
        // Stored so Cancel still works after the page reloads.
        let (revision, op) = (self.revision.clone(), self.op.clone());
        with_db(&self.root, move |db| {
            db.knowledge_set_op(OWNER, &revision, &op)
        })
        .await?;
        self.emit("queued", json!({}));
        let _permit = tokio::select! {
            _ = self.cancel.cancelled() => return Err(Stop::Cancelled),
            permit = self.slot.clone().acquire_owned() => permit.map_err(internal)?,
        };
        self.check()?;
        self.status("extracting").await?;
        self.emit("extracting", json!({}));
        let file =
            knowledge::revision_file(&self.root, OWNER, &self.source, &self.revision, &self.kind);
        let pages = if self.kind == "pdf" {
            extract_pdf(&file, &self.cancel).await?
        } else {
            let text = tokio::task::spawn_blocking(move || knowledge::extract::extract_text(&file))
                .await
                .map_err(internal)??;
            vec![text]
        };
        self.check()?;
        self.emit("chunking", json!({}));
        let is_pdf = self.kind == "pdf";
        let is_markdown = self.kind == "md";
        let page_count = is_pdf.then_some(pages.len());
        let characters = pages.iter().map(|page| page.chars().count()).sum::<usize>();
        let chunks = tokio::task::spawn_blocking(move || {
            knowledge::chunk::chunk_pages(&pages, is_markdown, is_pdf)
        })
        .await
        .map_err(internal)??;
        self.status("indexing").await?;
        let total = chunks.len();
        self.emit("indexing", json!({"chunksDone":0,"chunksTotal":total}));
        let mut done = 0;
        for batch in chunks.chunks(CHUNK_BATCH) {
            self.check()?;
            let batch = batch.to_vec();
            let revision = self.revision.clone();
            done += batch.len();
            with_db(&self.root, move |db| {
                db.knowledge_insert_chunks(OWNER, &revision, &batch)
            })
            .await?;
            self.emit("indexing", json!({"chunksDone":done,"chunksTotal":total}));
        }
        self.check()?;
        let (source, revision) = (self.source.clone(), self.revision.clone());
        let activated = with_db(&self.root, move |db| {
            db.knowledge_set_metrics(OWNER, &revision, page_count, characters)?;
            db.knowledge_activate(OWNER, &source, &revision)
        })
        .await?;
        if !activated {
            return Err(Stop::Deleted);
        }
        knowledge::remove_other_revisions(&self.root, OWNER, &self.source, &self.revision);
        Ok(())
    }
}

async fn run_job(job: Job, admission: Admission) {
    // The timeout cancels rather than dropping `run`, so a database step in progress cannot
    // commit after this job has already been reported as failed.
    let timed_out = Arc::new(AtomicBool::new(false));
    let watchdog = tokio::spawn({
        let (timed_out, cancel) = (timed_out.clone(), job.cancel.clone());
        async move {
            tokio::time::sleep(IMPORT_TIMEOUT).await;
            timed_out.store(true, Ordering::SeqCst);
            cancel.cancel();
        }
    });
    let outcome = job.run().await;
    watchdog.abort();
    let outcome = match outcome {
        Err(Stop::Cancelled) if timed_out.load(Ordering::SeqCst) => {
            Err(Stop::Failed(KnowledgeError::new(
                "extraction_timeout",
                "This import took too long and was stopped.",
            )))
        }
        other => other,
    };
    let revision = job.revision.clone();
    match outcome {
        Ok(()) => job.emit("ready", json!({})),
        Err(Stop::Deleted) => job.finish_deleted().await,
        Err(Stop::Cancelled) => {
            let found = with_db(&job.root, move |db| {
                db.knowledge_set_status(OWNER, &revision, "cancelled", None)
            })
            .await;
            if matches!(found, Ok(false)) {
                job.finish_deleted().await;
            } else {
                job.emit("cancelled", json!({}));
            }
        }
        Err(Stop::Failed(e)) => {
            let (code, message) = (e.code, e.message.clone());
            let found = with_db(&job.root, move |db| {
                db.knowledge_set_status(OWNER, &revision, "failed", Some((code, &message)))
            })
            .await;
            if matches!(found, Ok(false)) {
                job.finish_deleted().await;
            } else {
                job.emit(
                    "failed",
                    json!({"error":{"code":e.code,"message":e.message}}),
                );
            }
        }
    }
    drop(admission);
}

impl AiService {
    fn spawn_job(
        &self,
        admission: Admission,
        source: String,
        revision: String,
        kind: String,
    ) -> Value {
        let result = json!({"opId":admission.op,"sourceId":source,"revisionId":revision});
        tokio::spawn(run_job(
            Job {
                root: self.root.clone(),
                store: self.store.clone(),
                slot: self.knowledge.slot.clone(),
                source,
                revision,
                kind,
                op: admission.op.clone(),
                cancel: admission.cancel.clone(),
            },
            admission,
        ));
        result
    }

    async fn knowledge_import(&self, p: Value) -> Result<Value> {
        let source = uuid::Uuid::new_v4().to_string();
        let admission = self.knowledge.admit(&source)?;
        let path = PathBuf::from(required(&p, "path")?);
        let keep_both = optional(&p, "onDuplicate")? == Some("keep_both");
        let prepared = tokio::task::spawn_blocking(move || knowledge::prepare_import(&path))
            .await
            .map_err(|e| error("internal", e))?
            .map_err(knowledge_error)?;
        let revision = uuid::Uuid::new_v4().to_string();
        let root = self.root.clone();
        let kind = prepared.kind.clone();
        let (task_source, task_revision) = (source.clone(), revision.clone());
        self.work(move |db| {
            if db.knowledge_count(OWNER).map_err(db_error)? >= MAX_SOURCES {
                return Err(error(
                    "invalid_input",
                    "You have reached the limit of 200 sources. Delete one first.",
                ));
            }
            if !keep_both {
                if let Some(existing) = db
                    .knowledge_duplicate(OWNER, &prepared.hash)
                    .map_err(db_error)?
                {
                    let name = db
                        .knowledge_source(OWNER, &existing)
                        .map_err(db_error)?
                        .and_then(|source| source["name"].as_str().map(str::to_owned))
                        .unwrap_or_default();
                    return Err(error(
                        "duplicate",
                        format!("This document is already imported as {name}."),
                    ));
                }
            }
            let file = knowledge::revision_file(
                &root,
                OWNER,
                &task_source,
                &task_revision,
                &prepared.kind,
            );
            knowledge::store_original(&file, &prepared.bytes).map_err(|e| error("internal", e))?;
            db.knowledge_create(
                OWNER,
                &task_source,
                &prepared.name,
                &prepared.kind,
                &task_revision,
                &prepared.hash,
                prepared.bytes.len() as u64,
            )
            .map_err(|e| {
                let _ = std::fs::remove_dir_all(knowledge::source_dir(&root, OWNER, &task_source));
                db_error(e)
            })?;
            Ok(json!({}))
        })
        .await?;
        Ok(self.spawn_job(admission, source, revision, kind))
    }

    async fn knowledge_replace(&self, p: Value) -> Result<Value> {
        let id = required(&p, "id")?.to_owned();
        let admission = self.knowledge.admit(&id)?;
        let path = PathBuf::from(required(&p, "path")?);
        let prepared = tokio::task::spawn_blocking(move || knowledge::prepare_import(&path))
            .await
            .map_err(|e| error("internal", e))?
            .map_err(knowledge_error)?;
        let revision = uuid::Uuid::new_v4().to_string();
        let root = self.root.clone();
        let kind = prepared.kind.clone();
        let (task_id, task_revision) = (id.clone(), revision.clone());
        let unchanged = self
            .work(move |db| {
                let source = db
                    .knowledge_source(OWNER, &task_id)
                    .map_err(db_error)?
                    .ok_or_else(|| error("not_found", "Source not found"))?;
                if source["kind"].as_str() != Some(prepared.kind.as_str()) {
                    return Err(error(
                        "invalid_input",
                        "An update must be the same file type as the source.",
                    ));
                }
                if source["activeRevision"]["contentHash"].as_str() == Some(prepared.hash.as_str())
                {
                    return Ok(json!(true));
                }
                let file = knowledge::revision_file(
                    &root,
                    OWNER,
                    &task_id,
                    &task_revision,
                    &prepared.kind,
                );
                knowledge::store_original(&file, &prepared.bytes)
                    .map_err(|e| error("internal", e))?;
                db.knowledge_create_revision(
                    OWNER,
                    &task_id,
                    &task_revision,
                    &prepared.hash,
                    prepared.bytes.len() as u64,
                )
                .map_err(db_error)?;
                Ok(json!(false))
            })
            .await?;
        if unchanged == true {
            return Ok(json!({"unchanged":true}));
        }
        Ok(self.spawn_job(admission, id, revision, kind))
    }

    async fn knowledge_reindex(&self, p: Value) -> Result<Value> {
        let id = required(&p, "id")?.to_owned();
        let admission = self.knowledge.admit(&id)?;
        let revision = uuid::Uuid::new_v4().to_string();
        let root = self.root.clone();
        let (task_id, task_revision) = (id.clone(), revision.clone());
        let kind = self
            .work(move |db| {
                let source = db
                    .knowledge_source(OWNER, &task_id)
                    .map_err(db_error)?
                    .ok_or_else(|| error("not_found", "Source not found"))?;
                let kind = source["kind"].as_str().unwrap_or("").to_owned();
                let (base, hash, size) = db
                    .knowledge_reindex_base(OWNER, &task_id)
                    .map_err(db_error)?
                    .ok_or_else(|| error("not_found", "This source has no stored file"))?;
                let bytes = std::fs::read(knowledge::revision_file(
                    &root, OWNER, &task_id, &base, &kind,
                ))
                .map_err(|_| {
                    error(
                        "extraction_failed",
                        "The stored copy is missing. Use Update file to add it again.",
                    )
                })?;
                let file = knowledge::revision_file(&root, OWNER, &task_id, &task_revision, &kind);
                knowledge::store_original(&file, &bytes).map_err(|e| error("internal", e))?;
                db.knowledge_create_revision(OWNER, &task_id, &task_revision, &hash, size)
                    .map_err(db_error)?;
                Ok(json!(kind))
            })
            .await?;
        Ok(self.spawn_job(
            admission,
            id,
            revision,
            kind.as_str().unwrap_or("").to_owned(),
        ))
    }

    pub(crate) async fn knowledge_dispatch(&self, method: &str, p: Value) -> Result<Value> {
        match method {
            "ai_knowledge_import" => self.knowledge_import(p).await,
            "ai_knowledge_replace" => self.knowledge_replace(p).await,
            "ai_knowledge_reindex" => self.knowledge_reindex(p).await,
            "ai_knowledge_delete" => {
                let id = required(&p, "id")?.to_owned();
                let confirm = required(&p, "confirmName")?.to_owned();
                let task_id = id.clone();
                let deleted = self
                    .work(
                        move |db| match db.knowledge_delete(OWNER, &task_id, &confirm) {
                            Ok(None) => Err(error("not_found", "Source not found")),
                            Ok(Some((drafts, _))) => Ok(json!(drafts)),
                            Err(hostify_ai::Error::InvalidInput) => Err(error(
                                "invalid_input",
                                "Confirmation must match the source name.",
                            )),
                            Err(e) => Err(db_error(e)),
                        },
                    )
                    .await?;
                // The row is gone, so a running import stops and removes the files itself once its
                // child has exited. With no import running, this removes them now.
                if !self.knowledge.cancel_source(&id) {
                    remove_source_files(&self.root, &id).await;
                }
                Ok(json!({"ok":true,"draftsUpdated":deleted}))
            }
            "ai_knowledge_sources" => {
                let query = optional(&p, "query")?.map(str::to_owned);
                self.work(move |db| {
                    Ok(json!(
                        db.knowledge_sources(OWNER, query.as_deref())
                            .map_err(db_error)?
                    ))
                })
                .await
            }
            "ai_knowledge_source" => {
                let id = required(&p, "id")?.to_owned();
                self.work(move |db| {
                    db.knowledge_source(OWNER, &id)
                        .map_err(db_error)?
                        .ok_or_else(|| error("not_found", "Source not found"))
                })
                .await
            }
            "ai_knowledge_preview" => {
                let id = required(&p, "id")?.to_owned();
                let offset = p["offset"].as_u64().unwrap_or(0) as usize;
                let limit = p["limit"].as_u64().unwrap_or(20).min(50) as usize;
                self.work(move |db| {
                    db.knowledge_preview(OWNER, &id, offset, limit)
                        .map_err(db_error)?
                        .ok_or_else(|| {
                            error("not_found", "This source has no indexed content yet.")
                        })
                })
                .await
            }
            "ai_knowledge_search" => {
                let query = required(&p, "query")?.to_owned();
                let ids: Option<Vec<String>> = p
                    .get("sourceIds")
                    .filter(|ids| !ids.is_null())
                    .map(|ids| {
                        serde_json::from_value(ids.clone()).map_err(|e| error("invalid_input", e))
                    })
                    .transpose()?;
                self.work(move |db| {
                    let ids = match ids {
                        Some(ids) => ids,
                        None => db
                            .knowledge_sources(OWNER, None)
                            .map_err(db_error)?
                            .iter()
                            .filter_map(|source| source["id"].as_str().map(str::to_owned))
                            .collect(),
                    };
                    LexicalRetriever { db }
                        .retrieve(OWNER, &ids, &query, 6)
                        .map_err(db_error)
                })
                .await
            }
            _ => Err(error("not_found", "Unknown AI method")),
        }
    }
}
