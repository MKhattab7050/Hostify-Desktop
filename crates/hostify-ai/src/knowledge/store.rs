use super::{chunk::KnowledgeChunk, normalize::index_text};
use crate::{AiDatabase, Error};
use rusqlite::{OptionalExtension, params};
impl AiDatabase {
    #[allow(clippy::too_many_arguments)]
    pub fn knowledge_create(
        &self,
        owner: &str,
        id: &str,
        name: &str,
        kind: &str,
        revision: &str,
        hash: &str,
        size: u64,
    ) -> Result<(), Error> {
        let tx = self.0.unchecked_transaction()?;
        let count: i64 = tx.query_row(
            "SELECT count(*) FROM knowledge_sources WHERE user_id=?1",
            [owner],
            |r| r.get(0),
        )?;
        if count >= 200 {
            return Err(Error::InvalidInput);
        }
        tx.execute("INSERT INTO knowledge_sources VALUES(?1,?2,?3,?4,strftime('%Y-%m-%dT%H:%M:%fZ','now'),strftime('%Y-%m-%dT%H:%M:%fZ','now'),NULL)",params![id,owner,name,kind])?;
        tx.execute("INSERT INTO knowledge_revisions(id,source_id,user_id,number,status,content_hash,byte_size,created_at) VALUES(?1,?2,?3,1,'queued',?4,?5,strftime('%Y-%m-%dT%H:%M:%fZ','now'))",params![revision,id,owner,hash,size])?;
        tx.commit()?;
        Ok(())
    }
    pub fn knowledge_create_revision(
        &self,
        owner: &str,
        source: &str,
        revision: &str,
        hash: &str,
        size: u64,
    ) -> Result<bool, Error> {
        Ok(self.0.execute("INSERT INTO knowledge_revisions(id,source_id,user_id,number,status,content_hash,byte_size,created_at) SELECT ?3,id,user_id,(SELECT coalesce(max(number),0)+1 FROM knowledge_revisions WHERE source_id=?2),'queued',?4,?5,strftime('%Y-%m-%dT%H:%M:%fZ','now') FROM knowledge_sources WHERE user_id=?1 AND id=?2",params![owner,source,revision,hash,size])? != 0)
    }
    pub fn knowledge_set_status(
        &self,
        owner: &str,
        revision: &str,
        status: &str,
        error: Option<(&str, &str)>,
    ) -> Result<bool, Error> {
        let tx = self.0.unchecked_transaction()?;
        let changed = tx.execute("UPDATE knowledge_revisions SET status=?3,error_code=?4,error_message=?5 WHERE user_id=?1 AND id=?2",params![owner,revision,status,error.map(|e|e.0),error.map(|e|e.1)])? != 0;
        // A revision that will never become active must not keep extracted text.
        if matches!(status, "failed" | "cancelled" | "interrupted") {
            tx.execute(
                "DELETE FROM knowledge_chunks WHERE user_id=?1 AND revision_id=?2",
                params![owner, revision],
            )?;
        }
        tx.commit()?;
        Ok(changed)
    }
    pub fn knowledge_set_op(&self, owner: &str, revision: &str, op: &str) -> Result<(), Error> {
        self.0.execute(
            "UPDATE knowledge_revisions SET op_id=?3 WHERE user_id=?1 AND id=?2",
            params![owner, revision, op],
        )?;
        Ok(())
    }
    pub fn knowledge_set_metrics(
        &self,
        owner: &str,
        revision: &str,
        pages: Option<usize>,
        chars: usize,
    ) -> Result<(), Error> {
        self.0.execute(
            "UPDATE knowledge_revisions SET page_count=?3,char_count=?4 WHERE user_id=?1 AND id=?2",
            params![owner, revision, pages, chars],
        )?;
        Ok(())
    }
    /// The revision to read for a reindex: the active one, otherwise the newest with a stored file.
    pub fn knowledge_reindex_base(
        &self,
        owner: &str,
        source: &str,
    ) -> Result<Option<(String, String, u64)>, Error> {
        Ok(self.0.query_row("SELECT r.id,r.content_hash,r.byte_size FROM knowledge_revisions r JOIN knowledge_sources s ON s.id=r.source_id AND s.user_id=r.user_id WHERE r.user_id=?1 AND r.source_id=?2 AND r.status<>'superseded' ORDER BY (s.active_revision_id=r.id) DESC, r.number DESC LIMIT 1",params![owner,source],|r|Ok((r.get(0)?,r.get(1)?,r.get::<_,i64>(2)? as u64))).optional()?)
    }
    pub fn knowledge_count(&self, owner: &str) -> Result<i64, Error> {
        Ok(self.0.query_row(
            "SELECT count(*) FROM knowledge_sources WHERE user_id=?1",
            [owner],
            |r| r.get(0),
        )?)
    }
    /// Selected IDs with no usable revision, with a name when the source still exists.
    pub fn knowledge_unavailable(
        &self,
        owner: &str,
        ids: &[String],
    ) -> Result<Vec<serde_json::Value>, Error> {
        let mut out = Vec::new();
        for id in ids {
            let row: Option<(String, Option<String>)> = self.0.query_row("SELECT name,active_revision_id FROM knowledge_sources WHERE user_id=?1 AND id=?2",params![owner,id],|r|Ok((r.get(0)?,r.get(1)?))).optional()?;
            match row {
                Some((_, Some(_))) => {}
                Some((name, None)) => out.push(serde_json::json!({"id":id,"name":name})),
                None => out.push(serde_json::json!({"id":id})),
            }
        }
        Ok(out)
    }
    /// Saves what a reply was given. Excerpts live only in message_references so deletion can scrub them.
    pub fn knowledge_save_references(
        &self,
        owner: &str,
        message: &str,
        source_owner: &str,
        retrieval: &serde_json::Value,
    ) -> Result<(), Error> {
        let tx = self.0.unchecked_transaction()?;
        tx.execute(
            "DELETE FROM message_references WHERE user_id=?1 AND message_id=?2",
            params![owner, message],
        )?;
        for p in retrieval["passages"].as_array().into_iter().flatten() {
            // A source deleted while the reply was generating must not get its excerpt back.
            tx.execute("INSERT INTO message_references(user_id,message_id,source_id,source_name,revision_id,revision_number,label,page,heading,line_start,line_end,excerpt,cited,deleted) SELECT ?1,id,?3,?4,?5,?6,?7,?8,?9,?10,?11,CASE WHEN EXISTS(SELECT 1 FROM knowledge_sources s WHERE s.user_id=?14 AND s.id=?3) THEN ?12 ELSE '' END,?13,NOT EXISTS(SELECT 1 FROM knowledge_sources s WHERE s.user_id=?14 AND s.id=?3) FROM messages WHERE user_id=?1 AND id=?2",params![owner,message,p["sourceId"].as_str(),p["sourceName"].as_str(),p["revisionId"].as_str(),p["revisionNumber"].as_i64(),p["label"].as_str(),p["page"].as_i64(),p["heading"].as_str(),p["lineStart"].as_i64(),p["lineEnd"].as_i64(),p["excerpt"].as_str().unwrap_or(""),p["cited"].as_bool().unwrap_or(false),source_owner])?;
        }
        let mut meta = retrieval.clone();
        if let Some(object) = meta.as_object_mut() {
            object.remove("passages");
        }
        tx.execute(
            "UPDATE messages SET retrieval_json=?3 WHERE user_id=?1 AND id=?2",
            params![owner, message, serde_json::to_string(&meta)?],
        )?;
        tx.commit()?;
        Ok(())
    }
    /// Rebuilds a saved message's retrieval, marking passages from a replaced revision as stale.
    pub fn knowledge_message_retrieval(
        &self,
        owner: &str,
        message: &str,
    ) -> Result<Option<serde_json::Value>, Error> {
        use serde_json::json;
        let meta: Option<String> = self
            .0
            .query_row(
                "SELECT retrieval_json FROM messages WHERE user_id=?1 AND id=?2",
                params![owner, message],
                |r| r.get(0),
            )
            .optional()?
            .flatten();
        let Some(meta) = meta else { return Ok(None) };
        let mut retrieval: serde_json::Value = serde_json::from_str(&meta)?;
        let mut stmt = self.0.prepare("SELECT m.label,m.source_id,m.source_name,m.revision_id,m.revision_number,m.page,m.heading,m.line_start,m.line_end,m.excerpt,m.cited,m.deleted,(SELECT s.active_revision_id FROM knowledge_sources s WHERE s.id=m.source_id AND s.user_id='owner') FROM message_references m WHERE m.user_id=?1 AND m.message_id=?2 ORDER BY m.id")?;
        let passages = stmt
            .query_map(params![owner, message], |r| {
                let revision: String = r.get(3)?;
                let active: Option<String> = r.get(12)?;
                let deleted = r.get::<_, bool>(11)?;
                Ok(json!({"label":r.get::<_,String>(0)?,"sourceId":r.get::<_,String>(1)?,"sourceName":r.get::<_,String>(2)?,"revisionId":revision,"revisionNumber":r.get::<_,i64>(4)?,"page":r.get::<_,Option<i64>>(5)?,"heading":r.get::<_,Option<String>>(6)?,"lineStart":r.get::<_,Option<i64>>(7)?,"lineEnd":r.get::<_,Option<i64>>(8)?,"excerpt":r.get::<_,String>(9)?,"cited":r.get::<_,bool>(10)?,"deleted":deleted,"stale":!deleted && active.as_deref()!=Some(revision.as_str())}))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        retrieval["passages"] = json!(passages);
        Ok(Some(retrieval))
    }
    pub fn knowledge_insert_chunks(
        &self,
        owner: &str,
        revision: &str,
        chunks: &[KnowledgeChunk],
    ) -> Result<(), Error> {
        if chunks.len() > 20_000 {
            return Err(Error::InvalidInput);
        }
        let tx = self.0.unchecked_transaction()?;
        for c in chunks {
            let changed=tx.execute("INSERT INTO knowledge_chunks(user_id,revision_id,ordinal,text,normalized,page,heading,line_start,line_end) SELECT ?1,id,?3,?4,?5,?6,?7,?8,?9 FROM knowledge_revisions WHERE user_id=?1 AND id=?2 AND status IN ('queued','extracting','indexing')",params![owner,revision,c.ordinal,c.text,index_text(&c.text),c.page,c.heading,c.line_start,c.line_end])?;
            if changed == 0 {
                return Err(Error::SourceUnavailable);
            }
        }
        tx.commit()?;
        Ok(())
    }
    pub fn knowledge_activate(
        &self,
        owner: &str,
        source: &str,
        revision: &str,
    ) -> Result<bool, Error> {
        let tx = self.0.unchecked_transaction()?;
        let changed=tx.execute("UPDATE knowledge_sources SET active_revision_id=?3,updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE user_id=?1 AND id=?2 AND EXISTS(SELECT 1 FROM knowledge_revisions WHERE user_id=?1 AND source_id=?2 AND id=?3 AND status IN ('queued','extracting','indexing'))",params![owner,source,revision])?;
        if changed == 0 {
            return Ok(false);
        }
        tx.execute("UPDATE knowledge_revisions SET status='superseded' WHERE user_id=?1 AND source_id=?2 AND id<>?3 AND status='ready'",params![owner,source,revision])?;
        tx.execute("DELETE FROM knowledge_chunks WHERE user_id=?1 AND revision_id IN (SELECT id FROM knowledge_revisions WHERE user_id=?1 AND source_id=?2 AND status='superseded')",params![owner,source])?;
        tx.execute("UPDATE knowledge_revisions SET status='ready',ready_at=strftime('%Y-%m-%dT%H:%M:%fZ','now'),chunk_count=(SELECT count(*) FROM knowledge_chunks WHERE revision_id=?3),index_version=1,retrieval_backend='lexical_fts5' WHERE user_id=?1 AND source_id=?2 AND id=?3",params![owner,source,revision])?;
        tx.commit()?;
        Ok(true)
    }
    pub fn knowledge_duplicate(&self, owner: &str, hash: &str) -> Result<Option<String>, Error> {
        Ok(self.0.query_row("SELECT s.id FROM knowledge_sources s JOIN knowledge_revisions r ON r.id=s.active_revision_id AND r.user_id=s.user_id WHERE s.user_id=?1 AND r.content_hash=?2 AND r.status='ready' LIMIT 1",params![owner,hash],|r|r.get(0)).optional()?)
    }
}
impl AiDatabase {
    pub fn knowledge_source(
        &self,
        owner: &str,
        id: &str,
    ) -> Result<Option<serde_json::Value>, Error> {
        use serde_json::json;
        let source:Option<(String,String,String,String,Option<String>)>=self.0.query_row("SELECT name,kind,created_at,updated_at,active_revision_id FROM knowledge_sources WHERE user_id=?1 AND id=?2",params![owner,id],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?))).optional()?;
        let Some((name, kind, created, updated, active)) = source else {
            return Ok(None);
        };
        let mut stmt=self.0.prepare("SELECT id,number,status,content_hash,byte_size,created_at,ready_at,page_count,char_count,chunk_count,index_version,retrieval_backend,op_id,error_code,error_message FROM knowledge_revisions WHERE user_id=?1 AND source_id=?2 ORDER BY number DESC")?;
        let revisions=stmt.query_map(params![owner,id],|r| { let code:Option<String>=r.get(13)?; let message:Option<String>=r.get(14)?; Ok(json!({"id":r.get::<_,String>(0)?,"number":r.get::<_,i64>(1)?,"status":r.get::<_,String>(2)?,"contentHash":r.get::<_,String>(3)?,"byteSize":r.get::<_,i64>(4)?,"createdAt":r.get::<_,String>(5)?,"readyAt":r.get::<_,Option<String>>(6)?,"pageCount":r.get::<_,Option<i64>>(7)?,"charCount":r.get::<_,Option<i64>>(8)?,"chunkCount":r.get::<_,Option<i64>>(9)?,"indexVersion":r.get::<_,Option<i64>>(10)?,"retrievalBackend":r.get::<_,Option<String>>(11)?,"opId":r.get::<_,Option<String>>(12)?,"error":code.map(|code|json!({"code":code,"message":message}))})) })?.collect::<Result<Vec<_>,_>>()?;
        let latest = revisions
            .first()
            .cloned()
            .unwrap_or(serde_json::Value::Null);
        let active_rev = revisions
            .iter()
            .find(|r| r["id"].as_str() == active.as_deref())
            .cloned();
        let mut used = Vec::new();
        let mut astmt = self
            .0
            .prepare("SELECT id,name,draft_json FROM assistants WHERE user_id=?1")?;
        let assistants = astmt
            .query_map([owner], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        for (aid, aname, draft) in assistants {
            let has = |s: &str| {
                serde_json::from_str::<serde_json::Value>(s)
                    .ok()
                    .and_then(|v| {
                        v.get("knowledgeSourceIds")
                            .and_then(|x| x.as_array())
                            .map(|a| a.iter().any(|x| x.as_str() == Some(id)))
                    })
                    .unwrap_or(false)
            };
            let mut vs = self.0.prepare(
                "SELECT version,config_json FROM assistant_versions WHERE assistant_id=?1",
            )?;
            let versions = vs
                .query_map([&aid], |r| {
                    Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
                })?
                .collect::<Result<Vec<_>, _>>()?
                .into_iter()
                .filter_map(|(n, c)| has(&c).then_some(n))
                .collect::<Vec<_>>();
            let in_draft = has(&draft);
            if in_draft || !versions.is_empty() {
                used.push(json!({"assistantId":aid,"assistantName":aname,"inDraft":in_draft,"publishedVersions":versions}));
            }
        }
        Ok(Some(
            json!({"id":id,"name":name,"kind":kind,"createdAt":created,"updatedAt":updated,"activeRevision":active_rev,"latestRevision":latest,"revisions":revisions,"usedBy":used}),
        ))
    }
    pub fn knowledge_sources(
        &self,
        owner: &str,
        query: Option<&str>,
    ) -> Result<Vec<serde_json::Value>, Error> {
        let mut stmt = self.0.prepare(
            "SELECT id,name FROM knowledge_sources WHERE user_id=?1 ORDER BY updated_at DESC,id",
        )?;
        let rows = stmt
            .query_map([owner], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        let mut out = Vec::new();
        for (id, name) in rows {
            if query.is_none_or(|q| name.to_lowercase().contains(&q.to_lowercase()))
                && let Some(mut s) = self.knowledge_source(owner, &id)?
            {
                s.as_object_mut().unwrap().remove("revisions");
                out.push(s)
            }
        }
        Ok(out)
    }
    pub fn knowledge_preview(
        &self,
        owner: &str,
        id: &str,
        offset: usize,
        limit: usize,
    ) -> Result<Option<serde_json::Value>, Error> {
        use serde_json::json;
        let Some(source) = self.knowledge_source(owner, id)? else {
            return Ok(None);
        };
        let Some(rev) = source["activeRevision"]["id"].as_str() else {
            return Ok(None);
        };
        let total: i64 = self.0.query_row(
            "SELECT count(*) FROM knowledge_chunks WHERE user_id=?1 AND revision_id=?2",
            params![owner, rev],
            |r| r.get(0),
        )?;
        let mut stmt=self.0.prepare("SELECT ordinal,text,page,heading,line_start,line_end FROM knowledge_chunks WHERE user_id=?1 AND revision_id=?2 ORDER BY ordinal LIMIT ?3 OFFSET ?4")?;
        let chunks=stmt.query_map(params![owner,rev,limit.min(50),offset],|r|Ok(json!({"ordinal":r.get::<_,i64>(0)?,"text":r.get::<_,String>(1)?,"page":r.get::<_,Option<i64>>(2)?,"heading":r.get::<_,Option<String>>(3)?,"lineStart":r.get::<_,Option<i64>>(4)?,"lineEnd":r.get::<_,Option<i64>>(5)?})))?.collect::<Result<Vec<_>,_>>()?;
        Ok(Some(
            json!({"revision":source["activeRevision"],"total":total,"chunks":chunks}),
        ))
    }
    pub fn knowledge_delete(
        &self,
        owner: &str,
        id: &str,
        confirm: &str,
    ) -> Result<Option<(usize, std::path::PathBuf)>, Error> {
        if id.is_empty()
            || !id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        {
            return Err(Error::InvalidInput);
        }
        let tx = self.0.unchecked_transaction()?;
        let name: Option<String> = tx
            .query_row(
                "SELECT name FROM knowledge_sources WHERE user_id=?1 AND id=?2",
                params![owner, id],
                |r| r.get(0),
            )
            .optional()?;
        let Some(name) = name else { return Ok(None) };
        if name != confirm {
            return Err(Error::InvalidInput);
        }
        tx.execute(
            "UPDATE message_references SET excerpt='',deleted=1 WHERE source_id=?1",
            params![id],
        )?;
        let rows = {
            let mut s = tx.prepare("SELECT id,draft_json FROM assistants WHERE user_id=?1")?;
            s.query_map([owner], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })?
            .collect::<Result<Vec<_>, _>>()?
        };
        let mut count = 0;
        for (aid, draft) in rows {
            let mut value: serde_json::Value = serde_json::from_str(&draft)?;
            if let Some(a) = value
                .get_mut("knowledgeSourceIds")
                .and_then(|x| x.as_array_mut())
            {
                let old = a.len();
                a.retain(|v| v.as_str() != Some(id));
                if old != a.len() {
                    tx.execute("UPDATE assistants SET draft_json=?3,draft_updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE user_id=?1 AND id=?2",params![owner,aid,serde_json::to_string(&value)?])?;
                    count += 1
                }
            }
        }
        tx.execute(
            "DELETE FROM knowledge_sources WHERE user_id=?1 AND id=?2",
            params![owner, id],
        )?;
        tx.commit()?;
        use sha2::{Digest, Sha256};
        let owner_hash = format!("{:x}", Sha256::digest(owner.as_bytes()));
        Ok(Some((
            count,
            std::path::PathBuf::from("ai")
                .join("knowledge")
                .join(owner_hash)
                .join(id),
        )))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::knowledge::{
        chunk::KnowledgeChunk,
        retrieve::{LexicalRetriever, Retriever},
    };
    #[test]
    fn cross_principal_reference_is_preserved_then_scrubbed() {
        let dir = tempfile::tempdir().unwrap();
        let db = AiDatabase::open(dir.path()).unwrap();
        db.knowledge_create("owner", "s", "doc", "txt", "r", "hash", 1).unwrap();
        db.knowledge_activate("owner", "s", "r").unwrap();
        db.0.execute("INSERT INTO conversations(id,user_id,title,updated_at) VALUES('c','apikey:x','x','now')", []).unwrap();
        db.0.execute("INSERT INTO messages(id,conversation_id,user_id,role,content,created_at,status) VALUES('m','c','apikey:x','assistant','x','now','complete')", []).unwrap();
        let retrieval = serde_json::json!({"passages":[{"sourceId":"s","sourceName":"doc","revisionId":"r","revisionNumber":1,"label":"S1","excerpt":"secret","cited":true}]});
        db.knowledge_save_references("apikey:x", "m", "owner", &retrieval).unwrap();
        let result = db.knowledge_message_retrieval("apikey:x", "m").unwrap().unwrap();
        assert_eq!(result["passages"][0]["excerpt"], "secret");
        assert_eq!(result["passages"][0]["stale"], false);
        db.knowledge_delete("owner", "s", "doc").unwrap();
        let result = db.knowledge_message_retrieval("apikey:x", "m").unwrap().unwrap();
        assert_eq!(result["passages"][0]["excerpt"], "");
        assert_eq!(result["passages"][0]["deleted"], true);
    }
    #[test]
    fn isolation_arabic_injection_atomic_replacement_and_delete_scrub() {
        let dir = tempfile::tempdir().unwrap();
        let db = AiDatabase::open(dir.path()).unwrap();
        db.knowledge_create("owner", "s", "doc", "txt", "r1", "hash", 4)
            .unwrap();
        let chunk = |text: &str| KnowledgeChunk {
            ordinal: 0,
            text: text.into(),
            page: None,
            heading: None,
            line_start: Some(1),
            line_end: Some(1),
        };
        db.knowledge_insert_chunks(
            "owner",
            "r1",
            &[chunk(
                "\u{0627}\u{0644}\u{0643}\u{0650}\u{062a}\u{0627}\u{0628} apple",
            )],
        )
        .unwrap();
        db.knowledge_activate("owner", "s", "r1").unwrap();
        let search = LexicalRetriever { db: &db };
        let ids = vec!["s".into()];
        assert_eq!(
            search
                .retrieve("owner", &ids, "\u{0643}\u{062a}\u{0627}\u{0628}", 6)
                .unwrap()["evidence"],
            "matched"
        );
        assert_eq!(
            search.retrieve("other", &ids, "apple", 6).unwrap()["evidence"],
            "none"
        );
        assert_eq!(
            search.retrieve("owner", &ids, "\" OR *", 6).unwrap()["evidence"],
            "none"
        );
        db.knowledge_create_revision("owner", "s", "r2", "hash2", 3)
            .unwrap();
        db.knowledge_insert_chunks("owner", "r2", &[chunk("orange")])
            .unwrap();
        assert_eq!(
            search.retrieve("owner", &ids, "apple", 6).unwrap()["evidence"],
            "matched"
        );
        db.0.execute(
            "INSERT INTO conversations(id,user_id,title,updated_at) VALUES('c','owner','x','now')",
            [],
        )
        .unwrap();
        db.0.execute("INSERT INTO messages(id,conversation_id,user_id,role,content,created_at,status) VALUES('m','c','owner','assistant','x','now','complete')",[]).unwrap();
        db.0.execute("INSERT INTO message_references(user_id,message_id,source_id,source_name,revision_id,revision_number,label,excerpt) VALUES('owner','m','s','doc','r1',1,'S1','secret')",[]).unwrap();
        assert_eq!(
            db.knowledge_delete("owner", "s", "doc").unwrap().unwrap().0,
            0
        );
        assert!(!db.knowledge_activate("owner", "s", "r2").unwrap());
        let reference: (String, i64) =
            db.0.query_row("SELECT excerpt,deleted FROM message_references", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .unwrap();
        assert_eq!(reference, (String::new(), 1));
        // A reply that finishes after the delete cannot bring the excerpt back.
        let late = serde_json::json!({"passages":[{"sourceId":"s","sourceName":"doc","revisionId":"r1","revisionNumber":1,"label":"S1","excerpt":"secret","cited":true}]});
        db.knowledge_save_references("owner", "m", "owner", &late).unwrap();
        let reference: (String, i64) =
            db.0.query_row("SELECT excerpt,deleted FROM message_references", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .unwrap();
        assert_eq!(reference, (String::new(), 1));
    }
}
