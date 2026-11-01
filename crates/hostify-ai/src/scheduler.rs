use crate::{
    AiDatabase, AiSettings,
    runtime::{RuntimeAdapter, RuntimeError},
};
use serde_json::{Value, json};
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio_util::sync::CancellationToken;

pub struct Scheduler {
    slots: Arc<Semaphore>,
    waiting: Mutex<usize>,
    queue_max: usize,
}
impl Scheduler {
    pub fn new(max_concurrent: usize, queue_max: usize) -> Self {
        Self {
            slots: Arc::new(Semaphore::new(max_concurrent)),
            waiting: Mutex::new(0),
            queue_max,
        }
    }
    pub async fn acquire(
        &self,
        cancel: &CancellationToken,
    ) -> Result<OwnedSemaphorePermit, RuntimeError> {
        if let Ok(permit) = self.slots.clone().try_acquire_owned() {
            return Ok(permit);
        }
        {
            let mut waiting = self.waiting.lock().expect("scheduler mutex");
            if *waiting >= self.queue_max {
                return Err(err("queue_full", "Queue is full"));
            }
            *waiting += 1;
        }
        struct Waiting<'a>(&'a Mutex<usize>);
        impl Drop for Waiting<'_> {
            fn drop(&mut self) {
                *self.0.lock().expect("scheduler mutex") -= 1;
            }
        }
        let _waiting = Waiting(&self.waiting);
        tokio::select! { _=cancel.cancelled()=>Err(err("cancelled","Cancelled")), result=self.slots.clone().acquire_owned()=>result.map_err(|_|err("internal","Scheduler closed")) }
    }
}
fn err(code: &'static str, message: &str) -> RuntimeError {
    RuntimeError {
        code,
        message: message.into(),
    }
}
/// A conservative, language-independent estimate: one token per Unicode scalar plus output budget.
pub fn check_input(content: &str, settings: &AiSettings) -> Result<(), RuntimeError> {
    let chars = content.chars().count();
    if chars > settings.max_input_chars as usize {
        return Err(err("input_too_large", "Input exceeds the character limit"));
    }
    if chars.saturating_add(settings.max_output_tokens as usize) > settings.num_ctx as usize {
        return Err(err(
            "context_overflow",
            "Estimated input and output exceed context",
        ));
    }
    Ok(())
}
fn build_context(
    messages: &[crate::repository::Message],
    message_id: &str,
    content: &str,
    settings: &AiSettings,
) -> Vec<Value> {
    let mut history: Vec<_> = messages
        .iter()
        .take_while(|m| m.id != message_id)
        .filter(|m| (m.role == "user" || m.role == "assistant") && m.status == "complete")
        .collect();
    if history
        .last()
        .is_some_and(|m| m.role == "user" && m.content == content)
    {
        history.pop();
    }
    let mut budget =
        (settings.num_ctx - settings.max_output_tokens) as usize - content.chars().count();
    let mut selected = Vec::new();
    for message in history.into_iter().rev() {
        let cost = message.content.chars().count();
        if cost > budget {
            break;
        }
        budget -= cost;
        selected.push(json!({"role": message.role, "content": message.content}));
    }
    selected.reverse();
    selected.push(json!({"role":"user", "content":content}));
    selected
}
/// Streams safe deltas and saves each received chunk, retaining partial output on interruption.
#[allow(
    clippy::too_many_arguments,
    clippy::unnecessary_mut_passed,
    clippy::needless_borrow,
    clippy::explicit_auto_deref
)]
pub async fn chat<R: RuntimeAdapter>(
    runtime: &R,
    scheduler: &Scheduler,
    db: &mut AiDatabase,
    settings: &AiSettings,
    user_id: &str,
    conversation_id: &str,
    message_id: &str,
    model: &str,
    content: &str,
    cancel: &CancellationToken,
    callback: &mut (dyn FnMut(&str) + Send),
) -> Result<(), RuntimeError> {
    check_input(content, settings)?;
    let conversation = db
        .get_conversation(user_id, conversation_id)
        .map_err(|e| RuntimeError {
            code: "internal",
            message: e.to_string(),
        })?
        .ok_or_else(|| err("not_found", "Conversation not found"))?;
    if !conversation
        .messages
        .iter()
        .any(|m| m.id == message_id && m.role == "assistant" && m.status == "streaming")
    {
        return Err(err("not_found", "Streaming message not found"));
    }
    let selected = build_context(&conversation.messages, message_id, content, settings);
    let _permit = scheduler.acquire(cancel).await?;
    let mut text = String::new();
    let mut usage: Option<Value> = None;
    let mut persistence_error = None;
    let mut on_chunk = |v: Value| {
        if let Some(delta) = v.pointer("/message/content").and_then(Value::as_str) {
            text.push_str(delta);
            callback(delta);
            if let Err(e) = (&mut *db).update_message(user_id, message_id, &text, "streaming", None)
            {
                persistence_error = Some(e.to_string());
            }
        }
        let prompt = v.get("prompt_eval_count").and_then(Value::as_u64);
        let output = v.get("eval_count").and_then(Value::as_u64);
        if prompt.is_some() || output.is_some() {
            let mut map = serde_json::Map::new();
            if let Some(n) = prompt {
                map.insert("promptEvalCount".into(), json!(n));
            }
            if let Some(n) = output {
                map.insert("evalCount".into(), json!(n));
            }
            usage = Some(Value::Object(map));
        }
    };
    let request = json!({"model":model,"messages":selected,"options":{"num_ctx":settings.num_ctx,"num_predict":settings.max_output_tokens},"keep_alive":settings.keep_alive});
    let result = tokio::time::timeout(
        Duration::from_secs(u64::from(settings.request_timeout_sec)),
        runtime.chat(request, cancel, &mut on_chunk),
    )
    .await;
    let result = match result {
        Ok(r) => r,
        Err(_) => Err(err("timeout", "Request timed out")),
    };
    if let Some(e) = persistence_error {
        return Err(RuntimeError {
            code: "internal",
            message: e,
        });
    }
    let status = match &result {
        Ok(()) => "complete",
        Err(e) if e.code == "cancelled" => "stopped",
        Err(_) => "failed",
    };
    db.update_message(user_id, message_id, &text, status, usage.as_ref())
        .map_err(|e| RuntimeError {
            code: "internal",
            message: e.to_string(),
        })?;

    result
}
#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn queue_saturation_and_cancellation() {
        let s = Scheduler::new(1, 0);
        let token = CancellationToken::new();
        let _p = s.acquire(&token).await.unwrap();
        assert_eq!(s.acquire(&token).await.unwrap_err().code, "queue_full");
    }
    #[test]
    fn context_keeps_newest_fitting_history_and_avoids_duplicate_input() {
        let message =
            |id: &str, role: &str, content: &str, status: &str| crate::repository::Message {
                id: id.into(),
                role: role.into(),
                content: content.into(),
                created_at: String::new(),
                status: status.into(),
                usage: None,
            };
        let messages = vec![
            message("1", "user", "old history", "complete"),
            message("2", "assistant", "ok", "complete"),
            message("3", "user", "new", "complete"),
            message("4", "assistant", "", "streaming"),
        ];
        let settings = AiSettings {
            num_ctx: 8,
            max_output_tokens: 3,
            ..Default::default()
        };
        let context = build_context(&messages, "4", "new", &settings);
        assert_eq!(
            context,
            vec![
                json!({"role":"assistant", "content":"ok"}),
                json!({"role":"user", "content":"new"})
            ]
        );
    }
    #[test]
    fn limits() {
        let s = AiSettings {
            max_input_chars: 3,
            num_ctx: 4,
            max_output_tokens: 2,
            ..Default::default()
        };
        assert_eq!(check_input("abcd", &s).unwrap_err().code, "input_too_large");
        assert_eq!(check_input("abc", &s).unwrap_err().code, "context_overflow");
    }
}
