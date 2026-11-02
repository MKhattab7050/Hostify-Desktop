//! API key storage for the local gateway.
use crate::{AiDatabase, Error};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ApiKeyInput {
    pub name: Option<String>,
    pub assistant_ids: Option<Vec<String>>,
    pub raw_models: Option<Vec<String>>,
    pub expires_at: Option<String>,
    pub rate_per_minute: Option<u32>,
    pub max_concurrent: Option<u32>,
}

#[derive(Debug, Clone)]
pub struct AuthenticatedKey {
    pub id: String,
    pub principal: String,
    pub assistant_ids: Vec<String>,
    pub raw_models: Vec<String>,
    pub rate_per_minute: u32,
    pub max_concurrent: u32,
}

fn random(bytes: &mut [u8]) -> Result<(), Error> {
    getrandom::getrandom(bytes).map_err(|_| std::io::Error::other("OS random source failed").into())
}
fn random_id() -> Result<String, Error> {
    let mut bytes = [0u8; 5];
    random(&mut bytes)?;
    let n = bytes.iter().fold(0u64, |n, b| (n << 8) | u64::from(*b));
    let alphabet = b"abcdefghijklmnopqrstuvwxyz234567";
    Ok((0..8)
        .rev()
        .map(|i| alphabet[((n >> (i * 5)) & 31) as usize] as char)
        .collect())
}
fn key_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Value> {
    let assistants: String = row.get(3)?;
    let models: String = row.get(4)?;
    Ok(
        json!({"id":row.get::<_,String>(0)?,"name":row.get::<_,String>(1)?,"prefix":row.get::<_,String>(2)?,
        "assistantIds":serde_json::from_str::<Value>(&assistants).unwrap_or(json!([])),"rawModels":serde_json::from_str::<Value>(&models).unwrap_or(json!([])),
        "ratePerMinute":row.get::<_,u32>(5)?,"maxConcurrent":row.get::<_,u32>(6)?,"createdAt":row.get::<_,String>(7)?,
        "expiresAt":row.get::<_,Option<String>>(8)?,"revokedAt":row.get::<_,Option<String>>(9)?,"lastUsedAt":row.get::<_,Option<String>>(10)?,"replacedBy":row.get::<_,Option<String>>(11)?,"state":row.get::<_,String>(12)?}),
    )
}
const SELECT: &str = "SELECT id,name,key_prefix,assistant_ids_json,raw_models_json,rate_per_minute,max_concurrent,created_at,expires_at,revoked_at,last_used_at,replaced_by,CASE WHEN revoked_at IS NOT NULL THEN 'revoked' WHEN expires_at IS NOT NULL AND (julianday(expires_at) IS NULL OR julianday(expires_at)<=julianday('now')) THEN 'expired' ELSE 'active' END FROM api_keys";

impl AiDatabase {
    pub fn generate_key() -> Result<(String, String), Error> {
        let id = random_id()?;
        let mut secret = [0u8; 32];
        random(&mut secret)?;
        Ok((
            id.clone(),
            format!("hfy_{}_{}", id, URL_SAFE_NO_PAD.encode(secret)),
        ))
    }
    fn validate_key_input(&self, input: &ApiKeyInput) -> Result<(), Error> {
        let name = input.name.as_deref().unwrap_or("").trim();
        if name.is_empty()
            || name.chars().count() > 80
            || !(1..=6000).contains(&input.rate_per_minute.unwrap_or(60))
            || !(1..=16).contains(&input.max_concurrent.unwrap_or(2))
            || (input.assistant_ids.as_ref().is_none_or(Vec::is_empty)
                && input.raw_models.as_ref().is_none_or(Vec::is_empty))
        {
            return Err(Error::InvalidInput);
        }
        if let Some(expiry) = &input.expires_at {
            // SQLite validates calendar values and timezone offsets; require an RFC3339 shape.
            let b = expiry.as_bytes();
            if b.len() < 20
                || b.get(4) != Some(&b'-')
                || b.get(7) != Some(&b'-')
                || b.get(10) != Some(&b'T')
                || b.get(13) != Some(&b':')
                || b.get(16) != Some(&b':')
                || !(expiry.ends_with('Z')
                    || (b.len() >= 25
                        && matches!(b[b.len() - 6], b'+' | b'-')
                        && b[b.len() - 3] == b':'))
            {
                return Err(Error::InvalidInput);
            }
            let valid: bool = self.0.query_row("SELECT coalesce(julianday(?1)>julianday('now') AND date(substr(?1,1,10),'+0 days')=substr(?1,1,10),0)", [expiry], |r| r.get(0))?;
            if !valid {
                return Err(Error::InvalidInput);
            }
        }
        Ok(())
    }
    pub fn api_key_create(&self, input: &ApiKeyInput) -> Result<(Value, String), Error> {
        self.validate_key_input(input)?;
        let (id, secret) = Self::generate_key()?;
        let mut principal = [0u8; 16];
        random(&mut principal)?;
        let principal = URL_SAFE_NO_PAD.encode(principal);
        self.0.execute("INSERT INTO api_keys(id,principal_id,name,key_prefix,verifier,assistant_ids_json,raw_models_json,rate_per_minute,max_concurrent,created_at,expires_at) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,strftime('%Y-%m-%dT%H:%M:%fZ','now'),?10)",params![id,principal,input.name.as_deref().unwrap_or("").trim(),format!("hfy_{}",id),Sha256::digest(secret.as_bytes()).as_slice(),serde_json::to_string(&input.assistant_ids.clone().unwrap_or_default())?,serde_json::to_string(&input.raw_models.clone().unwrap_or_default())?,input.rate_per_minute.unwrap_or(60),input.max_concurrent.unwrap_or(2),input.expires_at])?;
        Ok((self.api_key_get(&id)?.ok_or(Error::InvalidInput)?, secret))
    }
    pub fn api_key_get(&self, id: &str) -> Result<Option<Value>, Error> {
        Ok(self
            .0
            .query_row(&format!("{SELECT} WHERE id=?1"), [id], key_row)
            .optional()?)
    }
    pub fn api_keys_list(&self) -> Result<Vec<Value>, Error> {
        let mut stmt = self
            .0
            .prepare(&format!("{SELECT} ORDER BY created_at DESC,id"))?;
        Ok(stmt
            .query_map([], key_row)?
            .collect::<Result<Vec<_>, _>>()?)
    }
    pub fn api_key_authenticate(&self, presented: &str) -> Result<Option<AuthenticatedKey>, Error> {
        let b = presented.as_bytes();
        if b.len() != 56
            || &b[..4] != b"hfy_"
            || b[12] != b'_'
            || !b[4..12].iter().all(|c| matches!(c,b'a'..=b'z'|b'2'..=b'7'))
            || !b[13..]
                .iter()
                .all(|c| matches!(c,b'A'..=b'Z'|b'a'..=b'z'|b'0'..=b'9'|b'_'|b'-'))
            || URL_SAFE_NO_PAD
                .decode(&b[13..])
                .map_or(true, |s| s.len() != 32)
        {
            return Ok(None);
        }
        let id = &presented[4..12];
        let row = self.0.query_row("SELECT verifier,principal_id,assistant_ids_json,raw_models_json,rate_per_minute,max_concurrent FROM api_keys WHERE id=?1 AND revoked_at IS NULL AND (expires_at IS NULL OR julianday(expires_at)>julianday('now'))",[id],|r| Ok((r.get::<_,Vec<u8>>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?,r.get::<_,String>(3)?,r.get::<_,u32>(4)?,r.get::<_,u32>(5)?))).optional()?;
        let Some((verifier, principal, assistants, models, rate, concurrent)) = row else {
            return Ok(None);
        };
        if !bool::from(verifier.as_slice().ct_eq(Sha256::digest(b).as_slice())) {
            return Ok(None);
        }
        Ok(Some(AuthenticatedKey {
            id: id.into(),
            principal: format!("apikey:{principal}"),
            assistant_ids: serde_json::from_str(&assistants)?,
            raw_models: serde_json::from_str(&models)?,
            rate_per_minute: rate,
            max_concurrent: concurrent,
        }))
    }
    pub fn api_key_touch(&self, id: &str) -> Result<(), Error> {
        self.0.execute(
            "UPDATE api_keys SET last_used_at=strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE id=?1",
            [id],
        )?;
        Ok(())
    }
    pub fn api_key_update(&self, id: &str, input: &ApiKeyInput) -> Result<Option<Value>, Error> {
        let Some(old) = self.api_key_get(id)? else {
            return Ok(None);
        };
        let merged = ApiKeyInput {
            name: input
                .name
                .clone()
                .or_else(|| old["name"].as_str().map(str::to_owned)),
            assistant_ids: input
                .assistant_ids
                .clone()
                .or_else(|| serde_json::from_value(old["assistantIds"].clone()).ok()),
            raw_models: input
                .raw_models
                .clone()
                .or_else(|| serde_json::from_value(old["rawModels"].clone()).ok()),
            expires_at: input
                .expires_at
                .clone()
                .or_else(|| old["expiresAt"].as_str().map(str::to_owned)),
            rate_per_minute: input
                .rate_per_minute
                .or_else(|| old["ratePerMinute"].as_u64().map(|v| v as u32)),
            max_concurrent: input
                .max_concurrent
                .or_else(|| old["maxConcurrent"].as_u64().map(|v| v as u32)),
        };
        self.validate_key_input(&merged)?;
        self.0.execute("UPDATE api_keys SET name=?2,assistant_ids_json=?3,raw_models_json=?4,rate_per_minute=?5,max_concurrent=?6,expires_at=?7 WHERE id=?1",params![id,merged.name.as_deref().unwrap_or("").trim(),serde_json::to_string(&merged.assistant_ids)?,serde_json::to_string(&merged.raw_models)?,merged.rate_per_minute,merged.max_concurrent,merged.expires_at])?;
        self.api_key_get(id)
    }
    pub fn api_key_revoke(&self, id: &str) -> Result<(), Error> {
        self.0.execute("UPDATE api_keys SET revoked_at=coalesce(revoked_at,strftime('%Y-%m-%dT%H:%M:%fZ','now')) WHERE id=?1",[id])?;
        Ok(())
    }
    pub fn api_key_rotate(
        &self,
        id: &str,
        grace_seconds: u32,
    ) -> Result<Option<(Value, String)>, Error> {
        if grace_seconds > 86400 {
            return Err(Error::InvalidInput);
        }
        let tx = self.0.unchecked_transaction()?;
        let revoked: Option<Option<String>> = tx
            .query_row("SELECT revoked_at FROM api_keys WHERE id=?1", [id], |r| {
                r.get(0)
            })
            .optional()?;
        match revoked {
            None => return Ok(None),
            Some(Some(_)) => return Err(Error::InvalidInput),
            _ => {}
        }
        let (new_id, secret) = Self::generate_key()?;
        tx.execute("INSERT INTO api_keys(id,principal_id,name,key_prefix,verifier,assistant_ids_json,raw_models_json,rate_per_minute,max_concurrent,created_at,expires_at) SELECT ?2,principal_id,name,?3,?4,assistant_ids_json,raw_models_json,rate_per_minute,max_concurrent,strftime('%Y-%m-%dT%H:%M:%fZ','now'),expires_at FROM api_keys WHERE id=?1",params![id,new_id,format!("hfy_{new_id}"),Sha256::digest(secret.as_bytes()).as_slice()])?;
        tx.execute("UPDATE api_keys SET replaced_by=?2,expires_at=strftime('%Y-%m-%dT%H:%M:%fZ','now',?3) WHERE id=?1",params![id,new_id,format!("+{grace_seconds} seconds")])?;
        tx.commit()?;
        Ok(Some((
            self.api_key_get(&new_id)?.ok_or(Error::InvalidInput)?,
            secret,
        )))
    }
    pub fn api_usage_record(
        &self,
        key_id: &str,
        requests: u64,
        errors: u64,
        rejected: u64,
        output_tokens: u64,
    ) -> Result<(), Error> {
        self.0.execute("INSERT INTO api_usage VALUES(?1,date('now'),?2,?3,?4,?5) ON CONFLICT(key_id,day) DO UPDATE SET requests=requests+excluded.requests,errors=errors+excluded.errors,rejected=rejected+excluded.rejected,output_tokens=output_tokens+excluded.output_tokens",params![key_id,requests,errors,rejected,output_tokens])?;
        Ok(())
    }
    pub fn api_usage(&self, key_id: Option<&str>, days: u32) -> Result<Value, Error> {
        let mut stmt=self.0.prepare("SELECT key_id,day,requests,errors,rejected,output_tokens FROM api_usage WHERE (?1 IS NULL OR key_id=?1) AND day>=date('now',?2) ORDER BY day DESC,key_id")?;
        let rows=stmt.query_map(params![key_id,format!("-{} days",days.saturating_sub(1))],|r|Ok(json!({"keyId":r.get::<_,String>(0)?,"day":r.get::<_,String>(1)?,"requests":r.get::<_,i64>(2)?,"errors":r.get::<_,i64>(3)?,"rejected":r.get::<_,i64>(4)?,"outputTokens":r.get::<_,i64>(5)?})))?.collect::<Result<Vec<_>,_>>()?;
        Ok(json!(rows))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn input() -> ApiKeyInput {
        ApiKeyInput {
            name: Some(" test ".into()),
            assistant_ids: Some(vec!["a".into()]),
            ..Default::default()
        }
    }
    #[test]
    fn keys_auth_rotation_and_validation() {
        let dir = tempfile::tempdir().unwrap();
        let db = AiDatabase::open(dir.path()).unwrap();
        let (key, secret) = db.api_key_create(&input()).unwrap();
        let id = key["id"].as_str().unwrap();
        assert_eq!(secret.len(), 56);
        assert!(secret.starts_with(&format!("hfy_{id}_")));
        let verifier: Vec<u8> =
            db.0.query_row("SELECT verifier FROM api_keys WHERE id=?1", [id], |r| {
                r.get(0)
            })
            .unwrap();
        assert!(!key.to_string().contains(&secret));
        assert!(
            !key.to_string()
                .contains(&format!("{:x}", Sha256::digest(secret.as_bytes())))
        );
        assert_eq!(verifier, Sha256::digest(secret.as_bytes()).to_vec());
        for value in [
            "",
            "hfy_",
            "hfy_abcdefgh_",
            "hfy_abcdefgh_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            "hfy_abcdefgh_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\u{00e9}",
        ] {
            assert!(db.api_key_authenticate(value).unwrap().is_none());
        }
        let mut wrong = secret.clone().into_bytes();
        wrong[13] = if wrong[13] == b'A' { b'B' } else { b'A' };
        assert!(
            db.api_key_authenticate(std::str::from_utf8(&wrong).unwrap())
                .unwrap()
                .is_none()
        );
        let principal = db.api_key_authenticate(&secret).unwrap().unwrap().principal;
        let (next, next_secret) = db.api_key_rotate(id, 60).unwrap().unwrap();
        assert_eq!(
            db.api_key_authenticate(&next_secret)
                .unwrap()
                .unwrap()
                .principal,
            principal
        );
        assert!(db.api_key_authenticate(&secret).unwrap().is_some());
        db.api_key_rotate(next["id"].as_str().unwrap(), 0).unwrap();
        assert!(db.api_key_authenticate(&next_secret).unwrap().is_none());
        db.api_key_revoke(id).unwrap();
        db.api_key_revoke(id).unwrap();
        assert!(db.api_key_authenticate(&secret).unwrap().is_none());
        assert!(matches!(db.api_key_rotate(id, 0), Err(Error::InvalidInput)));
        let (expired, expired_secret) = db.api_key_create(&input()).unwrap();
        db.0.execute(
            "UPDATE api_keys SET expires_at='2000-01-01T00:00:00.000Z' WHERE id=?1",
            [expired["id"].as_str().unwrap()],
        )
        .unwrap();
        assert!(db.api_key_authenticate(&expired_secret).unwrap().is_none());
        assert!(matches!(
            db.api_key_update(
                id,
                &ApiKeyInput {
                    rate_per_minute: Some(0),
                    ..Default::default()
                }
            ),
            Err(Error::InvalidInput)
        ));
        assert!(matches!(
            db.api_key_create(&ApiKeyInput {
                expires_at: Some("not a date".into()),
                ..input()
            }),
            Err(Error::InvalidInput)
        ));
    }
}
