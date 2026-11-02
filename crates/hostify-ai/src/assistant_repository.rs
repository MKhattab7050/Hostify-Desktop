use crate::{AiDatabase, Error, assistant::AssistantConfig};
use rusqlite::{OptionalExtension, params};
use serde_json::{Value, json};

fn source_ready(db: &rusqlite::Connection, user: &str, source: &str) -> Result<bool, Error> {
    Ok(db.query_row("SELECT EXISTS(SELECT 1 FROM knowledge_sources s JOIN knowledge_revisions r ON r.id=s.active_revision_id AND r.source_id=s.id AND r.user_id=s.user_id WHERE s.user_id=?1 AND s.id=?2 AND r.status='ready')", params![user,source], |r| r.get(0))?)
}

type AssistantRow = (String, String, Option<String>, String, String, Option<i64>);

impl AiDatabase {
    pub fn assistant(&self, user: &str, id: &str) -> Result<Option<Value>, Error> {
        let row: Option<AssistantRow> = self.0.query_row(
            "SELECT name,description,template,draft_json,draft_updated_at,published_version FROM assistants WHERE user_id=?1 AND id=?2",
            params![user, id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)),
        ).optional()?;
        let Some((name, description, template, draft, updated, published)) = row else {
            return Ok(None);
        };
        let mut stmt = self.0.prepare("SELECT version,created_at,note FROM assistant_versions WHERE assistant_id=?1 ORDER BY version DESC")?;
        let versions = stmt.query_map([id], |r| Ok(json!({"version":r.get::<_,i64>(0)?,"createdAt":r.get::<_,String>(1)?,"note":r.get::<_,Option<String>>(2)?})))?.collect::<Result<Vec<_>,_>>()?;
        let draft: Value = serde_json::from_str(&draft)?;
        let draft_has_changes = if let Some(version) = published {
            let config: String = self.0.query_row(
                "SELECT config_json FROM assistant_versions WHERE assistant_id=?1 AND version=?2",
                params![id, version],
                |r| r.get(0),
            )?;
            draft != serde_json::from_str::<Value>(&config)?
        } else {
            false
        };
        Ok(Some(
            json!({"draftHasChanges":draft_has_changes,"id":id,"userId":user,"name":name,"description":description,"template":template,"draft":draft,"draftUpdatedAt":updated,"publishedVersion":published,"versions":versions}),
        ))
    }
    pub fn assistants(&self, user: &str) -> Result<Vec<Value>, Error> {
        let mut stmt = self.0.prepare(
            "SELECT id FROM assistants WHERE user_id=?1 ORDER BY draft_updated_at DESC,id",
        )?;
        let ids = stmt
            .query_map([user], |r| r.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        ids.iter()
            .map(|id| {
                self.assistant(user, id)
                    .map(|v| v.expect("selected assistant"))
            })
            .collect()
    }
    pub fn create_assistant(
        &self,
        user: &str,
        id: &str,
        name: &str,
        description: &str,
        template: Option<&str>,
        draft: &AssistantConfig,
    ) -> Result<(), Error> {
        self.0.execute("INSERT INTO assistants VALUES (?1,?2,?3,?4,?5,?6,strftime('%Y-%m-%dT%H:%M:%fZ','now'),NULL)",params![id,user,name,description,template,serde_json::to_string(draft)?])?;
        Ok(())
    }
    pub fn update_assistant_draft(
        &self,
        user: &str,
        id: &str,
        draft: &AssistantConfig,
        name: Option<&str>,
        description: Option<&str>,
    ) -> Result<bool, Error> {
        if name.is_some_and(|name| name.trim().is_empty()) {
            return Err(Error::InvalidInput);
        }
        draft.validate(&self.settings()?)?;
        let tx = self.0.unchecked_transaction()?;
        let stored: Option<String> = tx
            .query_row(
                "SELECT draft_json FROM assistants WHERE user_id=?1 AND id=?2",
                params![user, id],
                |r| r.get(0),
            )
            .optional()?;
        let Some(stored) = stored else {
            return Ok(false);
        };
        let old: AssistantConfig = serde_json::from_str(&stored)?;
        for source in &draft.knowledge_source_ids {
            if !old.knowledge_source_ids.contains(source) && !source_ready(&tx, user, source)? {
                return Err(Error::SourceUnavailable);
            }
        }
        let changed = tx.execute("UPDATE assistants SET draft_json=?3,name=COALESCE(?4,name),description=COALESCE(?5,description),draft_updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE user_id=?1 AND id=?2",params![user,id,serde_json::to_string(draft)?,name,description])? != 0;
        tx.commit()?;
        Ok(changed)
    }
    pub fn publish_assistant(
        &self,
        user: &str,
        id: &str,
        note: Option<&str>,
        expected: &Value,
    ) -> Result<Option<i64>, Error> {
        let tx = self.0.unchecked_transaction()?;
        let draft: Option<String> = tx
            .query_row(
                "SELECT draft_json FROM assistants WHERE user_id=?1 AND id=?2",
                params![user, id],
                |r| r.get(0),
            )
            .optional()?;
        let Some(draft) = draft else { return Ok(None) };
        let config: AssistantConfig = serde_json::from_str(&draft)?;
        if serde_json::to_value(&config)? != *expected {
            return Err(Error::InvalidInput);
        }
        config.validate(&self.settings()?)?;
        for source in &config.knowledge_source_ids {
            if !source_ready(&tx, user, source)? {
                return Err(Error::SourceUnavailable);
            }
        }
        let version: i64 = tx.query_row(
            "SELECT COALESCE(MAX(version),0)+1 FROM assistant_versions WHERE assistant_id=?1",
            [id],
            |r| r.get(0),
        )?;
        tx.execute("INSERT INTO assistant_versions VALUES (?1,?2,?3,strftime('%Y-%m-%dT%H:%M:%fZ','now'),?4)",params![id,version,draft,note])?;
        tx.execute(
            "UPDATE assistants SET published_version=?3 WHERE user_id=?1 AND id=?2",
            params![user, id, version],
        )?;
        tx.commit()?;
        Ok(Some(version))
    }
    pub fn assistant_version(
        &self,
        user: &str,
        id: &str,
        version: i64,
    ) -> Result<Option<Value>, Error> {
        let row:Option<(String,String,Option<String>)>=self.0.query_row("SELECT v.config_json,v.created_at,v.note FROM assistant_versions v JOIN assistants a ON a.id=v.assistant_id WHERE a.user_id=?1 AND a.id=?2 AND v.version=?3",params![user,id,version],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).optional()?;
        row.map(|(config,created,note)| Ok(json!({"version":version,"config":serde_json::from_str::<Value>(&config)?,"createdAt":created,"note":note}))).transpose()
    }
    pub fn restore_assistant(&self, user: &str, id: &str, version: i64) -> Result<bool, Error> {
        Ok(self.0.execute("UPDATE assistants SET draft_json=(SELECT config_json FROM assistant_versions WHERE assistant_id=?2 AND version=?3),draft_updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE user_id=?1 AND id=?2 AND EXISTS(SELECT 1 FROM assistant_versions WHERE assistant_id=?2 AND version=?3)",params![user,id,version])? != 0)
    }
    pub fn delete_assistant(
        &self,
        user: &str,
        id: &str,
        name: &str,
    ) -> Result<Option<bool>, Error> {
        let actual: Option<String> = self
            .0
            .query_row(
                "SELECT name FROM assistants WHERE user_id=?1 AND id=?2",
                params![user, id],
                |r| r.get(0),
            )
            .optional()?;
        let Some(actual) = actual else {
            return Ok(None);
        };
        if actual != name {
            return Ok(Some(false));
        }
        self.0.execute(
            "DELETE FROM assistants WHERE user_id=?1 AND id=?2",
            params![user, id],
        )?;
        Ok(Some(true))
    }
    pub fn eval_cases(&self, user: &str, id: &str) -> Result<Option<Vec<Value>>, Error> {
        if self.assistant(user, id)?.is_none() {
            return Ok(None);
        }
        let mut stmt=self.0.prepare("SELECT id,input,expect_json FROM eval_cases WHERE user_id=?1 AND assistant_id=?2 ORDER BY rowid")?;
        let rows = stmt
            .query_map(params![user, id], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Some(rows.into_iter().map(|(id,input,expect)| Ok(json!({"id":id,"input":input,"expect":serde_json::from_str::<Value>(&expect)?}))).collect::<Result<Vec<_>,Error>>()?))
    }
    pub fn upsert_eval_case(
        &self,
        user: &str,
        assistant: &str,
        id: &str,
        input: &str,
        expect: &Value,
    ) -> Result<bool, Error> {
        if self.assistant(user, assistant)?.is_none() {
            return Ok(false);
        }
        let changed=self.0.execute("INSERT INTO eval_cases(id,assistant_id,user_id,input,expect_json) VALUES (?1,?2,?3,?4,?5) ON CONFLICT(id) DO UPDATE SET input=excluded.input,expect_json=excluded.expect_json WHERE user_id=excluded.user_id AND assistant_id=excluded.assistant_id",params![id,assistant,user,input,serde_json::to_string(expect)?])?;
        Ok(changed != 0)
    }
    pub fn delete_eval_case(&self, user: &str, assistant: &str, id: &str) -> Result<bool, Error> {
        Ok(self.0.execute(
            "DELETE FROM eval_cases WHERE user_id=?1 AND assistant_id=?2 AND id=?3",
            params![user, assistant, id],
        )? != 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn assistant_and_eval_cases_are_isolated_by_user() {
        let dir = tempfile::tempdir().unwrap();
        let db = AiDatabase::open(dir.path()).unwrap();
        let draft = AssistantConfig::template(None, &db.settings().unwrap()).unwrap();
        let expected = serde_json::to_value(&draft).unwrap();
        db.create_assistant("owner", "a", "Name", "", None, &draft)
            .unwrap();
        db.publish_assistant("owner", "a", None, &expected).unwrap();
        db.upsert_eval_case("owner", "a", "case", "input", &json!({}))
            .unwrap();
        assert!(db.assistant("other", "a").unwrap().is_none());
        assert!(db.assistant_version("other", "a", 1).unwrap().is_none());
        assert!(
            !db.update_assistant_draft("other", "a", &draft, Some("Changed"), None)
                .unwrap()
        );
        assert!(
            db.publish_assistant("other", "a", None, &expected)
                .unwrap()
                .is_none()
        );
        assert!(!db.restore_assistant("other", "a", 1).unwrap());
        assert!(db.delete_assistant("other", "a", "Name").unwrap().is_none());
        assert!(db.eval_cases("other", "a").unwrap().is_none());
        assert!(
            !db.upsert_eval_case("other", "a", "case", "changed", &json!({}))
                .unwrap()
        );
        assert!(!db.delete_eval_case("other", "a", "case").unwrap());
        assert_eq!(db.eval_cases("owner", "a").unwrap().unwrap().len(), 1);
        assert_eq!(db.assistant("owner", "a").unwrap().unwrap()["name"], "Name");
    }
}
