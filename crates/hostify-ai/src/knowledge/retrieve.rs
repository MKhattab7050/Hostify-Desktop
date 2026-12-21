use super::normalize::{match_expression, terms};
use crate::{AiDatabase, Error};
use rusqlite::params;
use serde_json::{Value, json};
pub trait Retriever {
    fn retrieve(
        &self,
        owner: &str,
        source_ids: &[String],
        query: &str,
        limit: usize,
    ) -> Result<Value, Error>;
}
pub struct LexicalRetriever<'a> {
    pub db: &'a AiDatabase,
}
impl Retriever for LexicalRetriever<'_> {
    fn retrieve(
        &self,
        owner: &str,
        source_ids: &[String],
        query: &str,
        limit: usize,
    ) -> Result<Value, Error> {
        if limit == 0 {
            return Ok(json!({"mode":"keyword","evidence":"none","passages":[]}));
        }
        let mut passages = Vec::new();
        let mut seen: Vec<String> = Vec::new();
        let mut best_coverage = 0;
        let query_terms = terms(query);
        if let Some(expr) = match_expression(query) {
            let mut stmt = self.db.0.prepare("SELECT s.id,s.name,r.id,r.number,c.text,c.page,c.heading,c.line_start,c.line_end,c.normalized FROM knowledge_fts f JOIN knowledge_chunks c ON c.id=f.rowid JOIN knowledge_revisions r ON r.id=c.revision_id AND r.user_id=c.user_id JOIN knowledge_sources s ON s.id=r.source_id AND s.user_id=r.user_id AND s.active_revision_id=r.id WHERE knowledge_fts MATCH ?1 AND s.user_id=?2 AND r.status='ready' ORDER BY bm25(knowledge_fts)")?;
            let mut rows = stmt.query(params![expr, owner])?;
            while let Some(row) = rows.next()? {
                let id: String = row.get(0)?;
                if !source_ids.contains(&id) {
                    continue;
                }
                let text: String = row.get(4)?;
                let normalized: String = row.get(9)?;
                let normalized_text = super::normalize::normalize(&text);
                if seen.iter().any(|prior| {
                    prior == &normalized_text
                        || prior.contains(&normalized_text)
                        || normalized_text.contains(prior)
                }) {
                    continue;
                }
                seen.push(normalized_text);
                let covered = query_terms
                    .iter()
                    .filter(|term| normalized.split_whitespace().any(|t| t == term.as_str()))
                    .count();
                best_coverage = best_coverage.max(covered);
                passages.push(json!({"label":format!("S{}",passages.len()+1),"sourceId":id,"sourceName":row.get::<_,String>(1)?,"revisionId":row.get::<_,String>(2)?,"revisionNumber":row.get::<_,i64>(3)?,"excerpt":text,"page":row.get::<_,Option<i64>>(5)?,"heading":row.get::<_,Option<String>>(6)?,"lineStart":row.get::<_,Option<i64>>(7)?,"lineEnd":row.get::<_,Option<i64>>(8)?,"cited":false}));
                if passages.len() >= limit.min(6) {
                    break;
                }
            }
        }
        let evidence = if passages.is_empty() || best_coverage == 0 {
            "none"
        } else if best_coverage * 2 >= query_terms.len() {
            "matched"
        } else {
            "weak"
        };
        Ok(json!({"mode":"keyword","evidence":evidence,"passages":passages}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::knowledge::chunk::KnowledgeChunk;
    #[test]
    fn evidence_excludes_stopwords_and_uses_passage_coverage() {
        let dir = tempfile::tempdir().unwrap();
        let db = AiDatabase::open(dir.path()).unwrap();
        db.knowledge_create("owner", "s", "doc", "txt", "r", "hash", 1)
            .unwrap();
        db.knowledge_insert_chunks(
            "owner",
            "r",
            &[KnowledgeChunk {
                ordinal: 0,
                text: "you do apple".into(),
                page: None,
                heading: None,
                line_start: Some(1),
                line_end: Some(1),
            }],
        )
        .unwrap();
        db.knowledge_activate("owner", "s", "r").unwrap();
        let search = LexicalRetriever { db: &db };
        let ids = vec!["s".into()];
        assert_eq!(
            search
                .retrieve("owner", &ids, "do you ship pizza", 6)
                .unwrap()["evidence"],
            "none"
        );
        assert_eq!(
            search
                .retrieve("owner", &ids, "apple orange banana", 6)
                .unwrap()["evidence"],
            "weak"
        );
    }
}
