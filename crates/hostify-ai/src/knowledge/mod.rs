pub mod chunk;
pub mod extract;
pub mod normalize;
pub mod retrieve;
pub mod store;

const MAX_SOURCE_BYTES: u64 = 25 * 1024 * 1024;

/// A checked file read into memory, ready to store as a revision.
pub struct PreparedImport {
    pub bytes: Vec<u8>,
    pub hash: String,
    pub kind: String,
    pub name: String,
}

pub fn prepare_import(path: &std::path::Path) -> Result<PreparedImport, KnowledgeError> {
    use sha2::{Digest, Sha256};
    use std::io::Read;
    let canonical = extract::check_import_path(path)?;
    let mut bytes = Vec::new();
    std::fs::File::open(&canonical)
        .and_then(|file| file.take(MAX_SOURCE_BYTES + 1).read_to_end(&mut bytes))
        .map_err(|_| KnowledgeError::new("extraction_failed", "The file could not be read."))?;
    if bytes.len() as u64 > MAX_SOURCE_BYTES {
        return Err(KnowledgeError::new("file_too_large", "The file exceeds 25 MiB."));
    }
    Ok(PreparedImport {
        hash: format!("{:x}", Sha256::digest(&bytes)),
        kind: canonical
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase(),
        name: extract::safe_display_name(path),
        bytes,
    })
}

pub fn source_dir(root: &std::path::Path, owner: &str, source: &str) -> std::path::PathBuf {
    use sha2::{Digest, Sha256};
    root.join("ai")
        .join("knowledge")
        .join(format!("{:x}", Sha256::digest(owner.as_bytes())))
        .join(source)
}

pub fn revision_file(
    root: &std::path::Path,
    owner: &str,
    source: &str,
    revision: &str,
    kind: &str,
) -> std::path::PathBuf {
    source_dir(root, owner, source)
        .join(revision)
        .join(format!("original.{kind}"))
}

/// Writes through a temporary name so a crash never leaves a partial file under the final name.
pub fn store_original(file: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    std::fs::create_dir_all(file.parent().expect("revision directory"))?;
    let temporary = file.with_extension("tmp");
    std::fs::write(&temporary, bytes)?;
    std::fs::rename(&temporary, file)
}

/// Removes every revision directory of a source except the one to keep.
pub fn remove_other_revisions(root: &std::path::Path, owner: &str, source: &str, keep: &str) {
    let Ok(entries) = std::fs::read_dir(source_dir(root, owner, source)) else {
        return;
    };
    for entry in entries.flatten() {
        if entry.file_name().to_str() != Some(keep) {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

/// Startup cleanup: removes managed directories with no source row, such as after a crash during delete.
pub fn sweep_orphans(root: &std::path::Path, db: &crate::AiDatabase, owner: &str) {
    let Some(owner_dir) = source_dir(root, owner, "x").parent().map(|p| p.to_path_buf()) else {
        return;
    };
    let Ok(entries) = std::fs::read_dir(owner_dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(id) = name.to_str() else { continue };
        if matches!(db.knowledge_source(owner, id), Ok(None)) {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

/// Retrieved passages for one question, fitted to the context budget, in the shape the UI receives.
pub fn retrieve_for_prompt(
    db: &crate::AiDatabase,
    owner: &str,
    source_ids: &[String],
    query: &str,
    budget_tokens: usize,
) -> Result<serde_json::Value, crate::Error> {
    use retrieve::Retriever;
    let found = retrieve::LexicalRetriever { db }.retrieve(owner, source_ids, query, 6)?;
    let mut remaining = budget_tokens;
    let mut kept = Vec::new();
    let mut omitted = 0;
    for mut passage in found["passages"].as_array().cloned().unwrap_or_default() {
        let cost = estimate_tokens(passage["excerpt"].as_str().unwrap_or(""));
        if cost > remaining {
            omitted += 1;
            continue;
        }
        remaining -= cost;
        // Labels stay continuous so the model is only offered what it received.
        passage["label"] = serde_json::json!(format!("S{}", kept.len() + 1));
        kept.push(passage);
    }
    let evidence = if kept.is_empty() { "none" } else { found["evidence"].as_str().unwrap_or("none") };
    Ok(serde_json::json!({
        "mode": "keyword",
        "evidence": evidence,
        "passages": kept,
        "omittedPassages": omitted,
        "unavailableSources": db.knowledge_unavailable(owner, source_ids)?,
        "invalidCitations": [],
    }))
}

/// Documented estimate for passages: two characters per token, rounded up.
pub fn estimate_tokens(text: &str) -> usize {
    text.chars().count().div_ceil(2)
}

/// Tokens passages may use: at most half of what is left after output, system prompt and question.
pub fn passage_budget(num_ctx: u32, max_output: u32, reserved: usize, question: &str) -> usize {
    (num_ctx as usize)
        .saturating_sub(max_output as usize)
        .saturating_sub(reserved)
        .saturating_sub(question.chars().count())
        / 2
}

#[derive(Debug, Clone, serde::Serialize, thiserror::Error)]
#[error("{message}")]
pub struct KnowledgeError {
    pub code: &'static str,
    pub message: String,
}
impl KnowledgeError {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}
