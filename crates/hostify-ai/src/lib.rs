//! Isolated storage foundations for Hostify AI. No hosting or Tauri dependency.
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use std::{net::IpAddr, path::Path};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("invalid input")]
    InvalidInput,
    #[error("source unavailable")]
    SourceUnavailable,
    #[error("invalid loopback runtime URL")]
    InvalidUrl,
    #[error(transparent)]
    Database(#[from] rusqlite::Error),
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
}

/// Accept literal loopback addresses only; do not resolve DNS names.
pub fn loopback_url(value: &str) -> Result<reqwest::Url, Error> {
    let url = reqwest::Url::parse(value).map_err(|_| Error::InvalidUrl)?;
    if url.scheme() != "http"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || url.path() != "/"
    {
        return Err(Error::InvalidUrl);
    }
    let host = url
        .host_str()
        .ok_or(Error::InvalidUrl)?
        .trim_matches(['[', ']']);
    if !host
        .parse::<IpAddr>()
        .map(|ip| ip.is_loopback())
        .unwrap_or(false)
    {
        return Err(Error::InvalidUrl);
    }
    Ok(url)
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AiSettings {
    pub enabled: bool,
    pub base_url: String,
    pub default_model: Option<String>,
    pub max_concurrent: u32,
    pub queue_max: u32,
    pub max_input_chars: u32,
    pub max_output_tokens: u32,
    pub num_ctx: u32,
    pub request_timeout_sec: u32,
    pub keep_alive: String,
    pub hosting_priority: bool,
    pub content_logging: bool,
    pub conversation_retention_days: Option<u32>,
    pub log_retention_days: u32,
}
impl Default for AiSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            base_url: "http://127.0.0.1:11434".into(),
            default_model: None,
            max_concurrent: 1,
            queue_max: 4,
            max_input_chars: 32_000,
            max_output_tokens: 2048,
            num_ctx: 4096,
            request_timeout_sec: 300,
            keep_alive: "5m".into(),
            hosting_priority: true,
            content_logging: false,
            conversation_retention_days: None,
            log_retention_days: 14,
        }
    }
}

pub struct AiDatabase(Connection);
impl AiDatabase {
    /// Open another connection without applying startup interruption recovery.
    pub fn open_existing(data_dir: &Path) -> Result<Self, Error> {
        let db = Connection::open(data_dir.join("ai").join("ai.db"))?;
        db.busy_timeout(std::time::Duration::from_secs(5))?;
        db.pragma_update(None, "journal_mode", "WAL")?;
        db.pragma_update(None, "foreign_keys", "ON")?;
        Ok(Self(db))
    }
    pub fn open(data_dir: &Path) -> Result<Self, Error> {
        let dir = data_dir.join("ai");
        std::fs::create_dir_all(&dir)?;
        let mut db = Connection::open(dir.join("ai.db"))?;
        db.busy_timeout(std::time::Duration::from_secs(5))?;
        db.pragma_update(None, "journal_mode", "WAL")?;
        db.pragma_update(None, "foreign_keys", "ON")?;
        let tx = db.transaction()?;
        let version: u32 = tx.pragma_query_value(None, "user_version", |r| r.get(0))?;
        if version == 0 {
            tx.execute_batch("CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);
                CREATE TABLE conversations (id TEXT PRIMARY KEY, user_id TEXT NOT NULL, title TEXT NOT NULL, model TEXT, updated_at TEXT NOT NULL, UNIQUE(id, user_id));
                CREATE INDEX conversations_user ON conversations(user_id, updated_at);
                CREATE TABLE messages (id TEXT PRIMARY KEY, conversation_id TEXT NOT NULL, user_id TEXT NOT NULL, role TEXT NOT NULL, content TEXT NOT NULL, created_at TEXT NOT NULL, status TEXT NOT NULL, usage TEXT, FOREIGN KEY(conversation_id, user_id) REFERENCES conversations(id, user_id) ON DELETE CASCADE);
                CREATE INDEX messages_user_conversation ON messages(user_id, conversation_id);
                CREATE TABLE operations (id TEXT PRIMARY KEY, user_id TEXT NOT NULL, kind TEXT NOT NULL, state TEXT NOT NULL, created_at TEXT NOT NULL);
                PRAGMA user_version = 1;")?;
        } else if version > 4 {
            return Err(rusqlite::Error::InvalidQuery.into());
        }
        if version < 2 {
            tx.execute_batch("CREATE TABLE assistants (id TEXT PRIMARY KEY, user_id TEXT NOT NULL, name TEXT NOT NULL, description TEXT NOT NULL, template TEXT, draft_json TEXT NOT NULL, draft_updated_at TEXT NOT NULL, published_version INTEGER, UNIQUE(id,user_id));
                CREATE INDEX assistants_user ON assistants(user_id);
                CREATE TABLE assistant_versions (assistant_id TEXT NOT NULL, version INTEGER NOT NULL, config_json TEXT NOT NULL, created_at TEXT NOT NULL, note TEXT, PRIMARY KEY(assistant_id,version), FOREIGN KEY(assistant_id) REFERENCES assistants(id) ON DELETE CASCADE);
                CREATE TABLE eval_cases (id TEXT PRIMARY KEY, assistant_id TEXT NOT NULL, user_id TEXT NOT NULL, input TEXT NOT NULL, expect_json TEXT NOT NULL, FOREIGN KEY(assistant_id,user_id) REFERENCES assistants(id,user_id) ON DELETE CASCADE);
                CREATE INDEX eval_cases_user ON eval_cases(user_id,assistant_id);
                PRAGMA user_version = 2;")?;
        }
        if version < 3 {
            tx.execute_batch("ALTER TABLE conversations ADD COLUMN assistant_id TEXT; ALTER TABLE conversations ADD COLUMN assistant_version INTEGER; PRAGMA user_version = 3;")?;
        }
        if version < 4 {
            tx.execute_batch("ALTER TABLE messages ADD COLUMN retrieval_json TEXT;
                CREATE TABLE knowledge_sources (id TEXT PRIMARY KEY, user_id TEXT NOT NULL, name TEXT NOT NULL, kind TEXT NOT NULL, created_at TEXT NOT NULL, updated_at TEXT NOT NULL, active_revision_id TEXT, UNIQUE(id,user_id));
                CREATE TABLE knowledge_revisions (id TEXT PRIMARY KEY, source_id TEXT NOT NULL, user_id TEXT NOT NULL, number INTEGER NOT NULL, status TEXT NOT NULL, content_hash TEXT NOT NULL, byte_size INTEGER NOT NULL, created_at TEXT NOT NULL, ready_at TEXT, page_count INTEGER, char_count INTEGER, chunk_count INTEGER, index_version INTEGER, retrieval_backend TEXT, op_id TEXT, error_code TEXT, error_message TEXT, FOREIGN KEY(source_id,user_id) REFERENCES knowledge_sources(id,user_id) ON DELETE CASCADE, UNIQUE(source_id,number));
                CREATE INDEX knowledge_revisions_owner ON knowledge_revisions(user_id,source_id);
                CREATE TABLE knowledge_chunks (id INTEGER PRIMARY KEY, user_id TEXT NOT NULL, revision_id TEXT NOT NULL REFERENCES knowledge_revisions(id) ON DELETE CASCADE, ordinal INTEGER NOT NULL, text TEXT NOT NULL, normalized TEXT NOT NULL, page INTEGER, heading TEXT, line_start INTEGER, line_end INTEGER, UNIQUE(revision_id,ordinal));
                CREATE VIRTUAL TABLE knowledge_fts USING fts5(normalized, content='knowledge_chunks', content_rowid='id');
                CREATE TRIGGER knowledge_chunks_ai AFTER INSERT ON knowledge_chunks BEGIN INSERT INTO knowledge_fts(rowid,normalized) VALUES(new.id,new.normalized); END;
                CREATE TRIGGER knowledge_chunks_ad AFTER DELETE ON knowledge_chunks BEGIN INSERT INTO knowledge_fts(knowledge_fts,rowid,normalized) VALUES('delete',old.id,old.normalized); END;
                CREATE TRIGGER knowledge_chunks_au AFTER UPDATE ON knowledge_chunks BEGIN INSERT INTO knowledge_fts(knowledge_fts,rowid,normalized) VALUES('delete',old.id,old.normalized); INSERT INTO knowledge_fts(rowid,normalized) VALUES(new.id,new.normalized); END;
                CREATE TABLE message_references (id INTEGER PRIMARY KEY, user_id TEXT NOT NULL, message_id TEXT NOT NULL REFERENCES messages(id) ON DELETE CASCADE, source_id TEXT NOT NULL, source_name TEXT NOT NULL, revision_id TEXT NOT NULL, revision_number INTEGER NOT NULL, label TEXT NOT NULL, page INTEGER, heading TEXT, line_start INTEGER, line_end INTEGER, excerpt TEXT NOT NULL, cited INTEGER NOT NULL DEFAULT 0, deleted INTEGER NOT NULL DEFAULT 0);
                CREATE INDEX message_references_owner_source ON message_references(user_id,source_id);
                PRAGMA user_version = 4;")?;
        }
        tx.execute("DELETE FROM knowledge_chunks WHERE revision_id IN (SELECT id FROM knowledge_revisions WHERE status IN ('queued','extracting','indexing'))", [])?;
        tx.execute("UPDATE knowledge_revisions SET status='interrupted', error_code='interrupted', error_message='Import was interrupted. Please try again.' WHERE status IN ('queued','extracting','indexing')", [])?;
        tx.execute(
            "UPDATE messages SET status='interrupted' WHERE status='streaming'",
            [],
        )?;
        tx.execute(
            "UPDATE operations SET state='interrupted' WHERE state IN ('queued','running')",
            [],
        )?;
        tx.commit()?;
        Ok(Self(db))
    }
    pub fn settings(&self) -> Result<AiSettings, Error> {
        use rusqlite::OptionalExtension;
        let value: Option<String> = self
            .0
            .query_row("SELECT value FROM settings WHERE key='settings'", [], |r| {
                r.get(0)
            })
            .optional()?;
        value
            .map(|v| serde_json::from_str(&v).map_err(Error::from))
            .unwrap_or_else(|| Ok(AiSettings::default()))
    }
    pub fn set_settings(&self, settings: &AiSettings) -> Result<(), Error> {
        loopback_url(&settings.base_url)?;
        self.0.execute("INSERT INTO settings(key,value) VALUES('settings',?1) ON CONFLICT(key) DO UPDATE SET value=excluded.value", params![serde_json::to_string(settings)?])?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn migration_v3_preserves_data_and_fts5_works() {
        let dir = tempfile::tempdir().unwrap();
        {
            let db = AiDatabase::open(dir.path()).unwrap();
            db.create_conversation("owner", "c", "kept", None).unwrap();
            db.0.execute_batch("DROP TRIGGER knowledge_chunks_ai; DROP TRIGGER knowledge_chunks_ad; DROP TRIGGER knowledge_chunks_au; DROP TABLE knowledge_fts; DROP TABLE knowledge_chunks; DROP TABLE knowledge_revisions; DROP TABLE knowledge_sources; DROP TABLE message_references; ALTER TABLE messages DROP COLUMN retrieval_json; PRAGMA user_version=3;").unwrap();
        }
        let db = AiDatabase::open(dir.path()).unwrap();
        assert_eq!(
            db.get_conversation("owner", "c")
                .unwrap()
                .unwrap()
                .conversation
                .title,
            "kept"
        );
        let version: i64 =
            db.0.pragma_query_value(None, "user_version", |r| r.get(0))
                .unwrap();
        assert_eq!(version, 4);
        db.0.execute(
            "INSERT INTO knowledge_sources VALUES('s','owner','name','txt','now','now',NULL)",
            [],
        )
        .unwrap();
        db.0.execute("INSERT INTO knowledge_revisions(id,source_id,user_id,number,status,content_hash,byte_size,created_at) VALUES('r','s','owner',1,'ready','hash',1,'now')", []).unwrap();
        db.0.execute("INSERT INTO knowledge_chunks(user_id,revision_id,ordinal,text,normalized) VALUES('owner','r',0,'hello','hello')", []).unwrap();
        let hits: i64 =
            db.0.query_row(
                "SELECT count(*) FROM knowledge_fts WHERE knowledge_fts MATCH 'hello'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(hits, 1);
    }
    #[test]
    fn rejects_non_loopback_and_unsafe_urls() {
        for url in [
            "http://example.com:11434",
            "http://localhost:11434",
            "http://127.0.0.1.evil.test",
            "http://user@127.0.0.1",
            "https://127.0.0.1",
            "http://127.0.0.1/path",
        ] {
            assert!(loopback_url(url).is_err(), "{url}");
        }
        assert!(loopback_url("http://127.0.0.1:11434").is_ok());
        assert!(loopback_url("http://[::1]:11434").is_ok());
    }
    #[test]
    fn message_cannot_reference_another_users_conversation() {
        let dir = tempfile::tempdir().unwrap();
        let db = AiDatabase::open(dir.path()).unwrap();
        db.0.execute(
            "INSERT INTO conversations (id,user_id,title,model,updated_at) VALUES ('c','owner','title',NULL,'now')",
            [],
        )
        .unwrap();
        assert!(
            db.0.execute(
                "INSERT INTO messages(id,conversation_id,user_id,role,content,created_at,status,usage) VALUES ('m','c','other','user','text','now','complete',NULL)",
                []
            )
            .is_err()
        );
    }
    #[test]
    fn restart_preserves_partial_and_marks_interrupted() {
        let dir = tempfile::tempdir().unwrap();
        {
            let db = AiDatabase::open(dir.path()).unwrap();
            db.0.execute(
                "INSERT INTO conversations (id,user_id,title,model,updated_at) VALUES ('c','owner','title',NULL,'now')",
                [],
            )
            .unwrap();
            db.0.execute("INSERT INTO messages(id,conversation_id,user_id,role,content,created_at,status,usage) VALUES ('m','c','owner','assistant','partial','now','streaming',NULL)", []).unwrap();
            let mut s = db.settings().unwrap();
            s.num_ctx = 8192;
            db.set_settings(&s).unwrap();
        }
        let db = AiDatabase::open(dir.path()).unwrap();
        let row: (String, String) =
            db.0.query_row(
                "SELECT content,status FROM messages WHERE id='m'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(row, ("partial".into(), "interrupted".into()));
        assert_eq!(db.settings().unwrap().num_ctx, 8192);
    }
}

pub mod repository;

pub mod catalog;
pub mod hardware;
pub mod redaction;
pub mod runtime;
pub mod scheduler;

pub mod assistant;

mod assistant_repository;

pub mod knowledge;
