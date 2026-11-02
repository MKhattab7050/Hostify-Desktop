use crate::{AiDatabase, Error};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Conversation {
    pub id: String,
    pub title: String,
    pub model: Option<String>,
    pub assistant_id: Option<String>,
    pub assistant_version: Option<i64>,
    pub updated_at: String,
    pub message_count: u64,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Message {
    pub id: String,
    pub role: String,
    pub content: String,
    pub created_at: String,
    pub status: String,
    pub usage: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retrieval: Option<serde_json::Value>,
    /// The published version that answered, for replies made through the API.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assistant_version: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_id: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ConversationDetail {
    #[serde(flatten)]
    pub conversation: Conversation,
    pub messages: Vec<Message>,
}

impl AiDatabase {
    pub fn create_conversation(
        &self,
        user_id: &str,
        id: &str,
        title: &str,
        model: Option<&str>,
    ) -> Result<(), Error> {
        self.0.execute("INSERT INTO conversations(id,user_id,title,model,updated_at) VALUES(?1,?2,?3,?4,strftime('%Y-%m-%dT%H:%M:%fZ','now'))", params![id,user_id,title,model])?;
        Ok(())
    }
    pub fn list_conversations(
        &self,
        user_id: &str,
        query: Option<&str>,
    ) -> Result<Vec<Conversation>, Error> {
        let mut stmt = self.0.prepare("SELECT c.id,c.title,c.model,c.updated_at,(SELECT count(*) FROM messages m WHERE m.conversation_id=c.id AND m.user_id=c.user_id),c.assistant_id,c.assistant_version FROM conversations c WHERE c.user_id=?1 AND (?2 IS NULL OR instr(lower(c.title),lower(?2))>0) ORDER BY c.updated_at DESC,c.id")?;
        let rows = stmt.query_map(params![user_id, query], |r| {
            Ok(Conversation {
                id: r.get(0)?,
                title: r.get(1)?,
                model: r.get(2)?,
                updated_at: r.get(3)?,
                message_count: r.get(4)?,
                assistant_id: r.get(5)?,
                assistant_version: r.get(6)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }
    pub fn get_conversation(
        &self,
        user_id: &str,
        id: &str,
    ) -> Result<Option<ConversationDetail>, Error> {
        let conversation = self
            .list_conversations(user_id, None)?
            .into_iter()
            .find(|c| c.id == id);
        let Some(conversation) = conversation else {
            return Ok(None);
        };
        let mut stmt = self.0.prepare("SELECT id,role,content,created_at,status,usage,assistant_version,request_id FROM messages WHERE user_id=?1 AND conversation_id=?2 ORDER BY rowid")?;
        let mut messages: Vec<Message> = stmt
            .query_map(params![user_id, id], |r| {
                let usage: Option<String> = r.get(5)?;
                Ok(Message {
                    id: r.get(0)?,
                    role: r.get(1)?,
                    content: r.get(2)?,
                    created_at: r.get(3)?,
                    status: r.get(4)?,
                    usage: usage.and_then(|v| serde_json::from_str(&v).ok()),
                    retrieval: None,
                    assistant_version: r.get(6)?,
                    request_id: r.get(7)?,
                })
            })?
            .collect::<Result<_, _>>()?;
        for message in &mut messages {
            message.retrieval = self.knowledge_message_retrieval(user_id, &message.id)?;
        }
        Ok(Some(ConversationDetail {
            conversation,
            messages,
        }))
    }
    pub fn set_conversation_assistant(&self, user: &str, id: &str, assistant: &str, version: i64, model: &str) -> Result<(), Error> {
        self.0.execute("UPDATE conversations SET assistant_id=?3,assistant_version=?4,model=?5 WHERE user_id=?1 AND id=?2", params![user,id,assistant,version,model])?;
        Ok(())
    }
    pub fn set_conversation_external_id(&self, user: &str, id: &str, external: Option<&str>) -> Result<(), Error> {
        self.0.execute("UPDATE conversations SET external_id=?3 WHERE user_id=?1 AND id=?2", params![user, id, external])?;
        Ok(())
    }
    pub fn conversation_external_id(&self, user: &str, id: &str) -> Result<Option<String>, Error> {
        Ok(self
            .0
            .query_row("SELECT external_id FROM conversations WHERE user_id=?1 AND id=?2", params![user, id], |r| r.get(0))
            .optional()?
            .flatten())
    }
    pub fn set_message_answered_by(&self, user: &str, message: &str, version: i64, request: &str) -> Result<(), Error> {
        self.0.execute("UPDATE messages SET assistant_version=?3,request_id=?4 WHERE user_id=?1 AND id=?2", params![user, message, version, request])?;
        Ok(())
    }
    pub fn rename_conversation(&self, user_id: &str, id: &str, title: &str) -> Result<bool, Error> {
        Ok(self.0.execute("UPDATE conversations SET title=?3,updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE user_id=?1 AND id=?2",params![user_id,id,title])? != 0)
    }
    pub fn delete_conversation(&self, user_id: &str, id: &str) -> Result<bool, Error> {
        Ok(self.0.execute(
            "DELETE FROM conversations WHERE user_id=?1 AND id=?2",
            params![user_id, id],
        )? != 0)
    }
    pub fn delete_message(&self, user_id: &str, conversation_id: &str, id: &str) -> Result<bool, Error> {
        Ok(self.0.execute(
            "DELETE FROM messages WHERE user_id=?1 AND conversation_id=?2 AND id=?3",
            params![user_id, conversation_id, id],
        )? != 0)
    }
    pub fn append_message(
        &self,
        user_id: &str,
        conversation_id: &str,
        id: &str,
        role: &str,
        content: &str,
        status: &str,
    ) -> Result<(), Error> {
        self.0.execute("INSERT INTO messages(id,conversation_id,user_id,role,content,created_at,status) VALUES(?1,?2,?3,?4,?5,strftime('%Y-%m-%dT%H:%M:%fZ','now'),?6)",params![id,conversation_id,user_id,role,content,status])?;
        self.0.execute("UPDATE conversations SET updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE user_id=?1 AND id=?2",params![user_id,conversation_id])?;
        Ok(())
    }
    pub fn update_message(
        &self,
        user_id: &str,
        id: &str,
        content: &str,
        status: &str,
        usage: Option<&serde_json::Value>,
    ) -> Result<bool, Error> {
        let usage = usage.map(serde_json::to_string).transpose()?;
        Ok(self.0.execute(
            "UPDATE messages SET content=?3,status=?4,usage=?5 WHERE user_id=?1 AND id=?2",
            params![user_id, id, content, status, usage],
        )? != 0)
    }
    pub fn export_conversation(
        &self,
        user_id: &str,
        id: &str,
        format: &str,
    ) -> Result<Option<String>, Error> {
        let Some(detail) = self.get_conversation(user_id, id)? else {
            return Ok(None);
        };
        match format {
            "json" => Ok(Some(serde_json::to_string_pretty(&detail)?)),
            "md" => {
                let mut out = format!("# {}\n\n", detail.conversation.title);
                for message in detail.messages {
                    out.push_str(&format!("## {}\n\n{}\n\n", message.role, message.content));
                }
                Ok(Some(out))
            }
            _ => Err(Error::InvalidInput),
        }
    }
    pub fn create_operation(&self, user_id: &str, id: &str, kind: &str) -> Result<(), Error> {
        self.0.execute(
            "INSERT INTO operations VALUES(?1,?2,?3,'queued',strftime('%Y-%m-%dT%H:%M:%fZ','now'))",
            params![id, user_id, kind],
        )?;
        Ok(())
    }
    pub fn set_operation_state(&self, user_id: &str, id: &str, state: &str) -> Result<bool, Error> {
        Ok(self.0.execute(
            "UPDATE operations SET state=?3 WHERE user_id=?1 AND id=?2",
            params![user_id, id, state],
        )? != 0)
    }
    pub fn operation_state(&self, user_id: &str, id: &str) -> Result<Option<String>, Error> {
        Ok(self
            .0
            .query_row(
                "SELECT state FROM operations WHERE user_id=?1 AND id=?2",
                params![user_id, id],
                |r| r.get(0),
            )
            .optional()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn user_isolation_and_exports() {
        let dir = tempfile::tempdir().unwrap();
        let db = AiDatabase::open(dir.path()).unwrap();
        db.create_conversation("owner", "c", "Title", None).unwrap();
        db.append_message("owner", "c", "m", "user", "hello", "complete")
            .unwrap();
        assert!(db.get_conversation("other", "c").unwrap().is_none());
        assert!(!db.rename_conversation("other", "c", "bad").unwrap());
        assert!(
            !db.update_message("other", "m", "bad", "complete", None)
                .unwrap()
        );
        assert!(
            db.append_message("other", "c", "x", "user", "bad", "complete")
                .is_err()
        );
        assert!(
            db.export_conversation("owner", "c", "md")
                .unwrap()
                .unwrap()
                .contains("hello")
        );
        assert_eq!(
            db.list_conversations("owner", Some("tit")).unwrap().len(),
            1
        );
    }
}
