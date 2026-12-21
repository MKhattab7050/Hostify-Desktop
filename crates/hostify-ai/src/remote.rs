//! Storage primitives for remote access.
use crate::{AiDatabase, Error};
use argon2::{
    Algorithm, Argon2, Params, PasswordHasher, PasswordVerifier, Version,
    password_hash::{PasswordHash, SaltString},
};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};

pub fn hash_password(password: &str) -> Result<String, Error> {
    if !(12..=1024).contains(&password.len()) {
        return Err(Error::InvalidInput);
    }
    let mut bytes = [0u8; 16];
    getrandom::getrandom(&mut bytes)
        .map_err(|_| std::io::Error::other("OS random source failed"))?;
    let salt = SaltString::encode_b64(&bytes).map_err(|_| Error::InvalidInput)?;
    let params = Params::new(19456, 2, 1, None).map_err(|_| Error::InvalidInput)?;
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password(password.as_bytes(), &salt)
        .map(|h| h.to_string())
        .map_err(|_| Error::InvalidInput)
}

pub fn verify_password(hash: &str, password: &str) -> bool {
    PasswordHash::new(hash).ok().is_some_and(|h| {
        Argon2::default()
            .verify_password(password.as_bytes(), &h)
            .is_ok()
    })
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct RemoteConfig {
    pub hostname: Option<String>,
    pub port: u16,
    pub web_assistant_ids: Vec<String>,
    pub plain_chat: bool,
}
impl Default for RemoteConfig {
    fn default() -> Self {
        Self {
            hostname: None,
            port: 18435,
            web_assistant_ids: Vec::new(),
            plain_chat: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RemoteActivation {
    pub hostname: String,
    pub account_id: String,
    pub zone_id: String,
    pub tunnel_id: Option<String>,
    pub tunnel_created: bool,
    pub dns_id: Option<String>,
    pub dns_created: bool,
    pub ingress_set: bool,
    pub nonce: String,
    pub state: String,
    pub plan_json: Option<String>,
    pub verification_json: Option<String>,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IdempotentTurn {
    pub request_id: String,
    pub user_message_id: String,
    pub assistant_message_id: String,
    pub status: String,
}

impl AiDatabase {
    pub fn remote_owner_exists(&self) -> Result<bool, Error> {
        Ok(self.0.query_row(
            "SELECT EXISTS(SELECT 1 FROM remote_owner WHERE id=1)",
            [],
            |r| r.get(0),
        )?)
    }
    pub fn remote_owner_hash(&self) -> Result<Option<String>, Error> {
        Ok(self
            .0
            .query_row(
                "SELECT password_hash FROM remote_owner WHERE id=1",
                [],
                |r| r.get(0),
            )
            .optional()?)
    }
    pub fn remote_config(&self) -> Result<RemoteConfig, Error> {
        let value: Option<String> = self
            .0
            .query_row("SELECT value FROM settings WHERE key='remote'", [], |r| {
                r.get(0)
            })
            .optional()?;
        value
            .map(|v| serde_json::from_str(&v).map_err(Error::from))
            .unwrap_or_else(|| Ok(RemoteConfig::default()))
    }
    pub fn remote_config_set(&self, config: &RemoteConfig) -> Result<(), Error> {
        self.0.execute("INSERT INTO settings(key,value) VALUES('remote',?1) ON CONFLICT(key) DO UPDATE SET value=excluded.value", [serde_json::to_string(config)?])?;
        Ok(())
    }
    pub fn remote_activation(&self) -> Result<Option<RemoteActivation>, Error> {
        Ok(self.0.query_row("SELECT hostname,account_id,zone_id,tunnel_id,tunnel_created,dns_id,dns_created,ingress_set,nonce,state,plan_json,verification_json,updated_at FROM remote_activation WHERE id=1", [], |r| Ok(RemoteActivation {
            hostname:r.get(0)?, account_id:r.get(1)?, zone_id:r.get(2)?, tunnel_id:r.get(3)?, tunnel_created:r.get(4)?, dns_id:r.get(5)?, dns_created:r.get(6)?, ingress_set:r.get(7)?, nonce:r.get(8)?, state:r.get(9)?, plan_json:r.get(10)?, verification_json:r.get(11)?, updated_at:r.get(12)?
        })).optional()?)
    }
    pub fn remote_activation_save(&self, a: &RemoteActivation) -> Result<(), Error> {
        self.0.execute("INSERT INTO remote_activation(id,hostname,account_id,zone_id,tunnel_id,tunnel_created,dns_id,dns_created,ingress_set,nonce,state,plan_json,verification_json,updated_at) VALUES(1,?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13) ON CONFLICT(id) DO UPDATE SET hostname=excluded.hostname,account_id=excluded.account_id,zone_id=excluded.zone_id,tunnel_id=excluded.tunnel_id,tunnel_created=excluded.tunnel_created,dns_id=excluded.dns_id,dns_created=excluded.dns_created,ingress_set=excluded.ingress_set,nonce=excluded.nonce,state=excluded.state,plan_json=excluded.plan_json,verification_json=excluded.verification_json,updated_at=excluded.updated_at", params![a.hostname,a.account_id,a.zone_id,a.tunnel_id,a.tunnel_created,a.dns_id,a.dns_created,a.ingress_set,a.nonce,a.state,a.plan_json,a.verification_json,a.updated_at])?;
        Ok(())
    }
    pub fn remote_activation_clear(&self) -> Result<(), Error> {
        self.0
            .execute("DELETE FROM remote_activation WHERE id=1", [])?;
        Ok(())
    }
    pub fn remote_idempotency_find(
        &self,
        user: &str,
        conversation: &str,
        client_message_id: &str,
    ) -> Result<Option<IdempotentTurn>, Error> {
        Ok(self.0.query_row("SELECT i.request_id,i.user_message_id,i.assistant_message_id,coalesce(m.status,'gone') FROM remote_idempotency i LEFT JOIN messages m ON m.id=i.assistant_message_id AND m.user_id=i.user_id AND m.conversation_id=i.conversation_id WHERE i.user_id=?1 AND i.conversation_id=?2 AND i.client_message_id=?3", params![user,conversation,client_message_id], |r| Ok(IdempotentTurn {request_id:r.get(0)?,user_message_id:r.get(1)?,assistant_message_id:r.get(2)?,status:r.get(3)?})).optional()?)
    }
}

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use chrono::{DateTime, Duration, SecondsFormat, Utc};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::fmt;
use subtle::ConstantTimeEq;

fn stamp(t: DateTime<Utc>) -> String {
    t.to_rfc3339_opts(SecondsFormat::Millis, true)
}
fn random_bytes<const N: usize>() -> Result<[u8; N], Error> {
    let mut b = [0; N];
    getrandom::getrandom(&mut b).map_err(|_| std::io::Error::other("OS random source failed"))?;
    Ok(b)
}
fn uuid() -> Result<String, Error> {
    let mut b = random_bytes::<16>()?;
    b[6] = (b[6] & 15) | 0x40;
    b[8] = (b[8] & 63) | 0x80;
    Ok(format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        b[0],
        b[1],
        b[2],
        b[3],
        b[4],
        b[5],
        b[6],
        b[7],
        b[8],
        b[9],
        b[10],
        b[11],
        b[12],
        b[13],
        b[14],
        b[15]
    ))
}
const LIVE: &str = "revoked_at IS NULL AND julianday(expires_at)>julianday(?1) AND julianday(idle_expires_at)>julianday(?1)";
const EVENTS: &[&str] = &[
    "login_success",
    "login_failure",
    "login_locked",
    "session_revoked",
    "sessions_revoked_all",
    "password_changed",
    "remote_enabled",
    "remote_disabled",
    "activation_failed",
    "api_auth_failure",
    "policy_rejected",
];
fn audit(
    db: &rusqlite::Connection,
    event: &str,
    detail: &str,
    now: DateTime<Utc>,
) -> Result<(), Error> {
    if !EVENTS.contains(&event) {
        return Err(Error::InvalidInput);
    }
    let detail: String = detail.chars().take(200).collect();
    db.execute(
        "INSERT INTO remote_audit(at,event,detail) VALUES(?1,?2,?3)",
        params![stamp(now), event, detail],
    )?;
    db.execute("DELETE FROM remote_audit WHERE id NOT IN (SELECT id FROM remote_audit ORDER BY id DESC LIMIT 1000)", [])?;
    Ok(())
}
#[derive(Clone)]
pub struct NewSession {
    pub id: String,
    pub token: String,
    pub csrf_token: String,
    pub created_at: String,
    pub expires_at: String,
}
#[derive(Clone)]
pub struct SessionInfo {
    pub id: String,
    pub csrf_token: String,
    pub device_label: String,
    pub created_at: String,
    pub last_seen_at: String,
    pub expires_at: String,
}
impl fmt::Debug for NewSession {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NewSession")
            .field("id", &self.id)
            .field("created_at", &self.created_at)
            .field("expires_at", &self.expires_at)
            .finish_non_exhaustive()
    }
}
impl fmt::Debug for SessionInfo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SessionInfo")
            .field("id", &self.id)
            .field("device_label", &self.device_label)
            .field("created_at", &self.created_at)
            .field("last_seen_at", &self.last_seen_at)
            .field("expires_at", &self.expires_at)
            .finish_non_exhaustive()
    }
}
#[derive(Debug, Clone)]
pub struct PrepareTurn<'a> {
    pub user: &'a str,
    pub conversation: &'a str,
    pub client_message_id: &'a str,
    pub request_id: &'a str,
    pub user_message_id: Option<&'a str>,
    pub content: &'a str,
    pub assistant_message_id: &'a str,
    pub regenerate_message_id: Option<&'a str>,
    pub assistant: Option<(&'a str, i64, &'a str)>,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PrepareOutcome {
    NotFound,
    InvalidRegenerate,
    Duplicate(IdempotentTurn),
    Started {
        user_message_id: String,
        assistant_message_id: String,
        content: String,
    },
}
fn find_turn(
    db: &rusqlite::Connection,
    user: &str,
    conversation: &str,
    client: &str,
) -> Result<Option<IdempotentTurn>, Error> {
    Ok(db.query_row("SELECT i.request_id,i.user_message_id,i.assistant_message_id,coalesce(m.status,'gone') FROM remote_idempotency i LEFT JOIN messages m ON m.id=i.assistant_message_id AND m.user_id=i.user_id AND m.conversation_id=i.conversation_id WHERE i.user_id=?1 AND i.conversation_id=?2 AND i.client_message_id=?3", params![user,conversation,client], |r| Ok(IdempotentTurn {request_id:r.get(0)?,user_message_id:r.get(1)?,assistant_message_id:r.get(2)?,status:r.get(3)?})).optional()?)
}
impl AiDatabase {
    pub fn remote_owner_store(&self, hash: &str, now: DateTime<Utc>) -> Result<(), Error> {
        let tx = self.0.unchecked_transaction()?;
        tx.execute("INSERT INTO remote_owner(id,password_hash,updated_at) VALUES(1,?1,?2) ON CONFLICT(id) DO UPDATE SET password_hash=excluded.password_hash,updated_at=excluded.updated_at", params![hash,stamp(now)])?;
        tx.execute(
            "UPDATE remote_sessions SET revoked_at=?1 WHERE revoked_at IS NULL",
            [stamp(now)],
        )?;
        tx.execute("DELETE FROM remote_login_state", [])?;
        audit(&tx, "password_changed", "", now)?;
        tx.commit()?;
        Ok(())
    }
    pub fn remote_session_create(
        &self,
        label: &str,
        now: DateTime<Utc>,
    ) -> Result<NewSession, Error> {
        let id = uuid()?;
        let token = URL_SAFE_NO_PAD.encode(random_bytes::<32>()?);
        let csrf_token = URL_SAFE_NO_PAD.encode(random_bytes::<32>()?);
        let created_at = stamp(now);
        let expires_at = stamp(now + Duration::days(30));
        let label: String = label.chars().filter(|c| !c.is_control()).take(80).collect();
        let tx = self.0.unchecked_transaction()?;
        tx.execute("INSERT INTO remote_sessions(id,verifier,csrf_token,device_label,created_at,last_seen_at,idle_expires_at,expires_at) VALUES(?1,?2,?3,?4,?5,?5,?6,?7)",params![id,Sha256::digest(token.as_bytes()).as_slice(),csrf_token,label,created_at,stamp(now+Duration::days(7)),expires_at])?;
        loop {
            let count: u64 = tx.query_row(
                &format!("SELECT count(*) FROM remote_sessions WHERE {LIVE}"),
                [stamp(now)],
                |r| r.get(0),
            )?;
            if count <= 20 {
                break;
            }
            tx.execute(&format!("UPDATE remote_sessions SET revoked_at=?1 WHERE id=(SELECT id FROM remote_sessions WHERE {LIVE} AND id<>?2 ORDER BY julianday(last_seen_at),rowid LIMIT 1)"), params![stamp(now),id])?;
        }
        tx.commit()?;
        Ok(NewSession {
            id,
            token,
            csrf_token,
            created_at,
            expires_at,
        })
    }
    pub fn remote_session_authenticate(
        &self,
        token: &str,
        now: DateTime<Utc>,
    ) -> Result<Option<SessionInfo>, Error> {
        let digest = Sha256::digest(token.as_bytes());
        let row = self.0.query_row(&format!("SELECT id,verifier,csrf_token,device_label,created_at,last_seen_at,expires_at FROM remote_sessions WHERE {LIVE} AND verifier=?2"), params![stamp(now),digest.as_slice()], |r| Ok((SessionInfo {id:r.get(0)?,csrf_token:r.get(2)?,device_label:r.get(3)?,created_at:r.get(4)?,last_seen_at:r.get(5)?,expires_at:r.get(6)?},r.get::<_,Vec<u8>>(1)?))).optional()?;
        let Some((mut info, verifier)) = row else {
            return Ok(None);
        };
        if !bool::from(verifier.as_slice().ct_eq(digest.as_slice())) {
            return Ok(None);
        }
        let updated = self.0.execute("UPDATE remote_sessions SET last_seen_at=?1,idle_expires_at=?2 WHERE id=?3 AND revoked_at IS NULL AND julianday(expires_at)>julianday(?1) AND julianday(idle_expires_at)>julianday(?1) AND julianday(last_seen_at)<=julianday(?4)",params![stamp(now),stamp(now+Duration::days(7)),info.id,stamp(now-Duration::minutes(1))])?;
        if updated > 0 {
            info.last_seen_at = stamp(now);
        }
        Ok(Some(info))
    }
    pub fn remote_session_is_live(&self, id: &str, now: DateTime<Utc>) -> Result<bool, Error> {
        Ok(self.0.query_row(
            &format!("SELECT EXISTS(SELECT 1 FROM remote_sessions WHERE {LIVE} AND id=?2)"),
            params![stamp(now), id],
            |r| r.get(0),
        )?)
    }
    pub fn remote_sessions(&self, now: DateTime<Utc>) -> Result<Vec<Value>, Error> {
        let mut stmt = self.0.prepare(&format!("SELECT id,device_label,created_at,last_seen_at,expires_at FROM remote_sessions WHERE {LIVE} ORDER BY julianday(last_seen_at) DESC,rowid DESC"))?;
        Ok(stmt.query_map([stamp(now)],|r|Ok(json!({"id":r.get::<_,String>(0)?,"deviceLabel":r.get::<_,String>(1)?,"createdAt":r.get::<_,String>(2)?,"lastSeenAt":r.get::<_,String>(3)?,"expiresAt":r.get::<_,String>(4)?})))?.collect::<Result<Vec<_>,_>>()?)
    }
    pub fn remote_session_revoke(&self, id: &str, now: DateTime<Utc>) -> Result<bool, Error> {
        let tx = self.0.unchecked_transaction()?;
        let changed = tx.execute(
            &format!("UPDATE remote_sessions SET revoked_at=?1 WHERE {LIVE} AND id=?2"),
            params![stamp(now), id],
        )? != 0;
        if changed {
            audit(&tx, "session_revoked", "", now)?;
        }
        tx.commit()?;
        Ok(changed)
    }
    pub fn remote_sessions_revoke_all(&self, now: DateTime<Utc>) -> Result<u64, Error> {
        let tx = self.0.unchecked_transaction()?;
        let n = tx.execute(
            &format!("UPDATE remote_sessions SET revoked_at=?1 WHERE {LIVE}"),
            [stamp(now)],
        )?;
        audit(&tx, "sessions_revoked_all", "", now)?;
        tx.commit()?;
        Ok(n as u64)
    }
    pub fn remote_sessions_purge(&self, now: DateTime<Utc>) -> Result<(), Error> {
        self.0.execute("DELETE FROM remote_sessions WHERE julianday(expires_at)<=julianday(?1) OR julianday(idle_expires_at)<=julianday(?1) OR (revoked_at IS NOT NULL AND julianday(revoked_at)<julianday(?2))",params![stamp(now),stamp(now-Duration::days(30))])?;
        Ok(())
    }
    pub fn remote_login_check(&self, now: DateTime<Utc>) -> Result<Option<u64>, Error> {
        let locked: Option<String> = self
            .0
            .query_row(
                "SELECT locked_until FROM remote_login_state WHERE id=1",
                [],
                |r| r.get(0),
            )
            .optional()?
            .flatten();
        let Some(locked) = locked else {
            return Ok(None);
        };
        let until = DateTime::parse_from_rfc3339(&locked)
            .map_err(|_| Error::InvalidInput)?
            .with_timezone(&Utc);
        let ms = (until - now).num_milliseconds();
        Ok(if ms > 0 {
            Some(((ms + 999) / 1000) as u64)
        } else {
            None
        })
    }
    pub fn remote_login_failure(&self, now: DateTime<Utc>) -> Result<Option<u64>, Error> {
        let tx = self.0.unchecked_transaction()?;
        let state: Option<(String, u32, Option<String>)> = tx
            .query_row(
                "SELECT window_start,failures,locked_until FROM remote_login_state WHERE id=1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        if let Some((_, _, Some(ref locked))) = state {
            let until = DateTime::parse_from_rfc3339(locked)
                .map_err(|_| Error::InvalidInput)?
                .with_timezone(&Utc);
            let ms = (until - now).num_milliseconds();
            if ms > 0 {
                tx.commit()?;
                return Ok(Some(((ms + 999) / 1000) as u64));
            }
        }
        let (start, failures) = match state {
            Some((start, n, _)) => {
                let t = DateTime::parse_from_rfc3339(&start)
                    .map_err(|_| Error::InvalidInput)?
                    .with_timezone(&Utc);
                if now >= t && now - t < Duration::minutes(15) {
                    (start, n.saturating_add(1))
                } else {
                    (stamp(now), 1)
                }
            }
            None => (stamp(now), 1),
        };
        let locked = if failures >= 20 {
            Some(stamp(now + Duration::minutes(15)))
        } else {
            None
        };
        tx.execute("INSERT INTO remote_login_state(id,window_start,failures,locked_until) VALUES(1,?1,?2,?3) ON CONFLICT(id) DO UPDATE SET window_start=excluded.window_start,failures=excluded.failures,locked_until=excluded.locked_until",params![start,failures,locked])?;
        if locked.is_some() {
            audit(&tx, "login_locked", "", now)?;
        }
        tx.commit()?;
        Ok(locked.map(|_| 900))
    }
    pub fn remote_login_success(&self, _now: DateTime<Utc>) -> Result<(), Error> {
        self.remote_login_unlock()
    }
    pub fn remote_login_unlock(&self) -> Result<(), Error> {
        self.0.execute("DELETE FROM remote_login_state", [])?;
        Ok(())
    }
    pub fn remote_audit_add(
        &self,
        event: &str,
        detail: &str,
        now: DateTime<Utc>,
    ) -> Result<(), Error> {
        let tx = self.0.unchecked_transaction()?;
        audit(&tx, event, detail, now)?;
        tx.commit()?;
        Ok(())
    }
    pub fn remote_audit(&self, limit: u32) -> Result<Vec<Value>, Error> {
        let mut stmt = self
            .0
            .prepare("SELECT id,at,event,detail FROM remote_audit ORDER BY id DESC LIMIT ?1")?;
        Ok(stmt.query_map([limit.clamp(1,500)],|r| Ok(json!({"id":r.get::<_,i64>(0)?,"at":r.get::<_,String>(1)?,"event":r.get::<_,String>(2)?,"detail":r.get::<_,String>(3)?})))?.collect::<Result<Vec<_>,_>>()?)
    }
    pub fn remote_turn_prepare(
        &self,
        p: PrepareTurn<'_>,
        now: DateTime<Utc>,
    ) -> Result<PrepareOutcome, Error> {
        let tx = self.0.unchecked_transaction()?;
        let exists: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM conversations WHERE user_id=?1 AND id=?2)",
            params![p.user, p.conversation],
            |r| r.get(0),
        )?;
        if !exists {
            return Ok(PrepareOutcome::NotFound);
        }
        if let Some(turn) = find_turn(&tx, p.user, p.conversation, p.client_message_id)? {
            return Ok(PrepareOutcome::Duplicate(turn));
        }
        let (user_id, content) = if let Some(target) = p.regenerate_message_id {
            let mut stmt=tx.prepare("SELECT id,role,content FROM messages WHERE user_id=?1 AND conversation_id=?2 ORDER BY rowid DESC LIMIT 2")?;
            let rows = stmt
                .query_map(params![p.user, p.conversation], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                    ))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            if rows.len() != 2
                || rows[0].0 != target
                || rows[0].1 != "assistant"
                || rows[1].1 != "user"
            {
                return Ok(PrepareOutcome::InvalidRegenerate);
            }
            let result = (rows[1].0.clone(), rows[1].2.clone());
            drop(stmt);
            tx.execute(
                "DELETE FROM messages WHERE user_id=?1 AND conversation_id=?2 AND id=?3",
                params![p.user, p.conversation, target],
            )?;
            result
        } else {
            let uid = p.user_message_id.ok_or(Error::InvalidInput)?;
            tx.execute("INSERT INTO messages(id,conversation_id,user_id,role,content,created_at,status) VALUES(?1,?2,?3,'user',?4,?5,'complete')",params![uid,p.conversation,p.user,p.content,stamp(now)])?;
            (uid.to_owned(), p.content.to_owned())
        };
        let version = p.assistant.map(|(_, v, _)| v);
        if let Some((id, version, model)) = p.assistant {
            tx.execute("UPDATE conversations SET assistant_id=?3,assistant_version=?4,model=?5 WHERE user_id=?1 AND id=?2",params![p.user,p.conversation,id,version,model])?;
        }
        tx.execute("INSERT INTO messages(id,conversation_id,user_id,role,content,created_at,status,assistant_version,request_id) VALUES(?1,?2,?3,'assistant','',?4,'streaming',?5,?6)",params![p.assistant_message_id,p.conversation,p.user,stamp(now),version,p.request_id])?;
        tx.execute(
            "UPDATE conversations SET updated_at=?3 WHERE user_id=?1 AND id=?2",
            params![p.user, p.conversation, stamp(now)],
        )?;
        tx.execute("INSERT INTO remote_idempotency(user_id,conversation_id,client_message_id,request_id,user_message_id,assistant_message_id,created_at) VALUES(?1,?2,?3,?4,?5,?6,?7)",params![p.user,p.conversation,p.client_message_id,p.request_id,user_id,p.assistant_message_id,stamp(now)])?;
        tx.execute(
            "DELETE FROM remote_idempotency WHERE julianday(created_at)<julianday(?1)",
            [stamp(now - Duration::days(7))],
        )?;
        tx.commit()?;
        Ok(PrepareOutcome::Started {
            user_message_id: user_id,
            assistant_message_id: p.assistant_message_id.to_owned(),
            content,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn remote_password() {
        assert!(matches!(hash_password("short"), Err(Error::InvalidInput)));
        assert!(matches!(
            hash_password(&"x".repeat(1025)),
            Err(Error::InvalidInput)
        ));
        let password = "correct horse battery";
        let hash = hash_password(password).unwrap();
        assert!(hash.starts_with("$argon2id$"));
        assert!(!hash.contains(password));
        assert!(verify_password(&hash, password));
        assert!(!verify_password(&hash, "incorrect password"));
        assert!(!verify_password("malformed", password));
    }
    #[test]
    fn remote_migration_and_config() {
        let dir = tempfile::tempdir().unwrap();
        let db = AiDatabase::open(dir.path()).unwrap();
        assert_eq!(
            db.0.pragma_query_value(None, "user_version", |r| r.get::<_, u32>(0))
                .unwrap(),
            6
        );
        db.0.execute("INSERT INTO settings VALUES('marker','preserved')", [])
            .unwrap();
        db.0.execute_batch("DROP TABLE remote_owner; DROP TABLE remote_sessions; DROP TABLE remote_login_state; DROP TABLE remote_idempotency; DROP TABLE remote_audit; DROP TABLE remote_activation; PRAGMA user_version=5;").unwrap();
        drop(db);
        let db = AiDatabase::open(dir.path()).unwrap();
        assert_eq!(
            db.0.pragma_query_value(None, "user_version", |r| r.get::<_, u32>(0))
                .unwrap(),
            6
        );
        assert_eq!(
            db.0.query_row("SELECT value FROM settings WHERE key='marker'", [], |r| {
                r.get::<_, String>(0)
            })
            .unwrap(),
            "preserved"
        );
        assert_eq!(db.remote_config().unwrap(), RemoteConfig::default());
        let config = RemoteConfig {
            hostname: Some("example.com".into()),
            ..Default::default()
        };
        db.remote_config_set(&config).unwrap();
        assert_eq!(db.remote_config().unwrap(), config);
    }

    fn now() -> DateTime<Utc> {
        DateTime::parse_from_rfc3339("2026-01-01T00:00:00Z")
            .unwrap()
            .with_timezone(&Utc)
    }
    #[test]
    fn remote_sessions_lifecycle_and_debug() {
        let dir = tempfile::tempdir().unwrap();
        let db = AiDatabase::open(dir.path()).unwrap();
        let t = now();
        let s = db
            .remote_session_create(&format!("x\n{}", "z".repeat(100)), t)
            .unwrap();
        let stored: (Vec<u8>, String) =
            db.0.query_row(
                "SELECT verifier,device_label FROM remote_sessions WHERE id=?1",
                [&s.id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(stored.0, Sha256::digest(s.token.as_bytes()).to_vec());
        assert_ne!(stored.0, s.token.as_bytes());
        assert_eq!(stored.1.len(), 80);
        assert!(!stored.1.contains('\n'));
        let info = db
            .remote_session_authenticate(&s.token, t)
            .unwrap()
            .unwrap();
        assert!(!format!("{s:?}").contains(&s.token));
        assert!(!format!("{s:?}").contains(&s.csrf_token));
        assert!(!format!("{info:?}").contains(&s.csrf_token));
        assert!(
            db.remote_session_authenticate("wrong", t)
                .unwrap()
                .is_none()
        );
        assert_eq!(
            db.remote_session_authenticate(&s.token, t + Duration::seconds(59))
                .unwrap()
                .unwrap()
                .last_seen_at,
            stamp(t)
        );
        assert_eq!(
            db.remote_session_authenticate(&s.token, t + Duration::seconds(61))
                .unwrap()
                .unwrap()
                .last_seen_at,
            stamp(t + Duration::seconds(61))
        );
        assert!(
            db.remote_session_authenticate(&s.token, t + Duration::days(8))
                .unwrap()
                .is_none()
        );
        for day in [6, 12, 18, 24, 29] {
            assert!(
                db.remote_session_authenticate(&s.token, t + Duration::days(day))
                    .unwrap()
                    .is_some()
            );
        }
        assert!(
            db.remote_session_authenticate(&s.token, t + Duration::days(30))
                .unwrap()
                .is_none()
        );
        let revoked = db.remote_session_create("revoked", t).unwrap();
        assert!(db.remote_session_revoke(&revoked.id, t).unwrap());
        assert!(!db.remote_session_revoke(&revoked.id, t).unwrap());
        assert!(
            db.remote_session_authenticate(&revoked.token, t)
                .unwrap()
                .is_none()
        );
        let least = db.remote_session_create("least", t).unwrap();
        for i in 0..20 {
            db.remote_session_create("other", t + Duration::seconds(i + 1))
                .unwrap();
        }
        assert!(
            !db.remote_session_is_live(&least.id, t + Duration::seconds(20))
                .unwrap()
        );
        let list = db.remote_sessions(t + Duration::seconds(20)).unwrap();
        assert_eq!(list.len(), 20);
        assert!(!json!(list).to_string().contains("csrf"));
        assert!(!json!(list).to_string().contains("verifier"));
        assert_eq!(
            db.remote_sessions_revoke_all(t + Duration::seconds(20))
                .unwrap(),
            20
        );
        db.remote_sessions_purge(t + Duration::days(61)).unwrap();
        assert_eq!(
            db.0.query_row("SELECT count(*) FROM remote_sessions", [], |r| r
                .get::<_, u32>(0))
                .unwrap(),
            0
        );
    }
    #[test]
    fn remote_session_debug_redacts_secrets() {
        let dir = tempfile::tempdir().unwrap();
        let db = AiDatabase::open(dir.path()).unwrap();
        let session = db.remote_session_create("device", now()).unwrap();
        let info = db
            .remote_session_authenticate(&session.token, now())
            .unwrap()
            .unwrap();
        for output in [format!("{session:?}"), format!("{info:?}")] {
            assert!(!output.contains(&session.token));
            assert!(!output.contains(&session.csrf_token));
        }
    }
    #[test]
    fn remote_password_change_clears_sessions_and_lock() {
        let dir = tempfile::tempdir().unwrap();
        let db = AiDatabase::open(dir.path()).unwrap();
        let t = now();
        let session = db.remote_session_create("device", t).unwrap();
        for _ in 0..20 {
            db.remote_login_failure(t).unwrap();
        }
        assert_eq!(db.remote_login_check(t).unwrap(), Some(900));
        let hash = hash_password("correct horse battery").unwrap();
        db.remote_owner_store(&hash, t).unwrap();
        assert!(db.remote_owner_exists().unwrap());
        let stored = db.remote_owner_hash().unwrap().unwrap();
        assert!(stored.starts_with("$argon2id$"));
        assert!(!stored.contains("correct horse battery"));
        assert!(
            db.remote_session_authenticate(&session.token, t)
                .unwrap()
                .is_none()
        );
        assert_eq!(db.remote_login_check(t).unwrap(), None);
    }
    #[test]
    fn remote_login_limiter_persists() {
        let dir = tempfile::tempdir().unwrap();
        let t = now();
        {
            let db = AiDatabase::open(dir.path()).unwrap();
            for _ in 0..19 {
                assert_eq!(db.remote_login_failure(t).unwrap(), None);
            }
        }
        let db = AiDatabase::open(dir.path()).unwrap();
        assert_eq!(db.remote_login_failure(t).unwrap(), Some(900));
        assert_eq!(
            db.remote_login_check(t + Duration::seconds(1)).unwrap(),
            Some(899)
        );
        assert_eq!(
            db.remote_login_check(t + Duration::minutes(15)).unwrap(),
            None
        );
        assert_eq!(
            db.remote_login_failure(t + Duration::minutes(15)).unwrap(),
            None
        );
        db.remote_login_unlock().unwrap();
        for _ in 0..19 {
            db.remote_login_failure(t).unwrap();
        }
        assert_eq!(
            db.remote_login_failure(t + Duration::minutes(15)).unwrap(),
            None
        );
        for _ in 0..19 {
            db.remote_login_failure(t + Duration::minutes(15)).unwrap();
        }
        assert!(
            db.remote_login_check(t + Duration::minutes(15))
                .unwrap()
                .is_some()
        );
        db.remote_login_unlock().unwrap();
        assert_eq!(
            db.remote_login_check(t + Duration::minutes(15)).unwrap(),
            None
        );
        db.remote_login_failure(t).unwrap();
        db.remote_login_success(t).unwrap();
        assert_eq!(
            db.0.query_row("SELECT count(*) FROM remote_login_state", [], |r| r
                .get::<_, u32>(0))
                .unwrap(),
            0
        );
    }
    fn prepare<'a>(
        conversation: &'a str,
        client: &'a str,
        uid: &'a str,
        aid: &'a str,
    ) -> PrepareTurn<'a> {
        PrepareTurn {
            user: "owner",
            conversation,
            client_message_id: client,
            request_id: aid,
            user_message_id: Some(uid),
            content: "hello",
            assistant_message_id: aid,
            regenerate_message_id: None,
            assistant: Some(("assistant", 2, "model")),
        }
    }
    #[test]
    fn remote_turn_idempotency_and_regeneration() {
        let dir = tempfile::tempdir().unwrap();
        let db = AiDatabase::open(dir.path()).unwrap();
        let t = now();
        db.create_conversation("owner", "c1", "one", None).unwrap();
        db.create_conversation("owner", "c2", "two", None).unwrap();
        db.create_conversation("other", "foreign", "x", None)
            .unwrap();
        assert!(matches!(
            db.remote_turn_prepare(prepare("c1", "client", "u1", "a1"), t)
                .unwrap(),
            PrepareOutcome::Started { .. }
        ));
        assert!(
            matches!(db.remote_turn_prepare(prepare("c1","client","u2","a2"),t).unwrap(),PrepareOutcome::Duplicate(IdempotentTurn {status,..}) if status=="streaming")
        );
        assert_eq!(
            db.get_conversation("owner", "c1")
                .unwrap()
                .unwrap()
                .messages
                .len(),
            2
        );
        assert!(matches!(
            db.remote_turn_prepare(prepare("c2", "client", "u2", "a2"), t)
                .unwrap(),
            PrepareOutcome::Started { .. }
        ));
        assert_eq!(
            db.remote_turn_prepare(prepare("foreign", "client", "u3", "a3"), t)
                .unwrap(),
            PrepareOutcome::NotFound
        );
        let mut bad = prepare("c1", "new", "u3", "a3");
        bad.regenerate_message_id = Some("u1");
        assert_eq!(
            db.remote_turn_prepare(bad, t).unwrap(),
            PrepareOutcome::InvalidRegenerate
        );
        let mut regen = prepare("c1", "regen", "unused", "a3");
        regen.regenerate_message_id = Some("a1");
        assert_eq!(
            db.remote_turn_prepare(regen, t).unwrap(),
            PrepareOutcome::Started {
                user_message_id: "u1".into(),
                assistant_message_id: "a3".into(),
                content: "hello".into()
            }
        );
        let detail = db.get_conversation("owner", "c1").unwrap().unwrap();
        assert_eq!(detail.messages.len(), 2);
        assert_eq!(detail.messages[1].id, "a3");
        assert_eq!(detail.messages[1].assistant_version, Some(2));
        assert_eq!(
            db.remote_idempotency_find("owner", "c1", "client")
                .unwrap()
                .unwrap()
                .status,
            "gone"
        );
        assert!(matches!(
            db.remote_turn_prepare(prepare("c2", "later", "u4", "a4"), t + Duration::days(8))
                .unwrap(),
            PrepareOutcome::Started { .. }
        ));
        assert!(
            db.remote_idempotency_find("owner", "c1", "client")
                .unwrap()
                .is_none()
        );
    }
    #[test]
    fn remote_audit_cap_and_secrets() {
        let dir = tempfile::tempdir().unwrap();
        let db = AiDatabase::open(dir.path()).unwrap();
        let t = now();
        assert!(matches!(
            db.remote_audit_add("unknown", "", t),
            Err(Error::InvalidInput)
        ));
        let password = "correct horse battery";
        let s = db.remote_session_create("device", t).unwrap();
        db.remote_owner_store(&hash_password(password).unwrap(), t)
            .unwrap();
        let text: Vec<String> = {
            let mut q =
                db.0.prepare("SELECT at||event||detail FROM remote_audit")
                    .unwrap();
            q.query_map([], |r| r.get(0))
                .unwrap()
                .collect::<Result<_, _>>()
                .unwrap()
        };
        assert!(!text.join("").contains(password));
        assert!(!text.join("").contains(&s.token));
        assert!(!text.join("").contains(&s.csrf_token));
        for _ in 0..1001 {
            db.remote_audit_add("login_failure", &"a".repeat(220), t)
                .unwrap();
        }
        assert_eq!(
            db.0.query_row("SELECT count(*) FROM remote_audit", [], |r| r
                .get::<_, u32>(0))
                .unwrap(),
            1000
        );
        let rows = db.remote_audit(10000).unwrap();
        assert_eq!(rows.len(), 500);
        assert_eq!(rows[0]["detail"].as_str().unwrap().len(), 200);
        assert_eq!(db.remote_audit(0).unwrap().len(), 1);
    }
}
