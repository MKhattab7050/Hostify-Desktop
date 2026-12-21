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
    check_input_reserved(content, settings, 0)
}
pub fn check_input_reserved(
    content: &str,
    settings: &AiSettings,
    reserved: usize,
) -> Result<(), RuntimeError> {
    let chars = content.chars().count();
    if chars > settings.max_input_chars as usize {
        return Err(err("input_too_large", "Input exceeds the character limit"));
    }
    if chars
        .saturating_add(reserved)
        .saturating_add(settings.max_output_tokens as usize)
        > settings.num_ctx as usize
    {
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
    reserved: usize,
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
    let mut budget = (settings.num_ctx as usize)
        .saturating_sub(settings.max_output_tokens as usize)
        .saturating_sub(content.chars().count())
        .saturating_sub(reserved);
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
/// Keep the newest messages within the character budget, always retaining the last.
pub fn trim_messages(messages: &[Value], budget_chars: usize) -> Vec<Value> {
    let mut start = messages.len().saturating_sub(1);
    let mut total = messages
        .iter()
        .map(|m| {
            m.get("content")
                .and_then(Value::as_str)
                .unwrap_or("")
                .chars()
                .count()
        })
        .sum::<usize>();
    for (i, message) in messages.iter().enumerate().take(start) {
        if total <= budget_chars {
            start = i;
            break;
        }
        total = total.saturating_sub(
            message
                .get("content")
                .and_then(Value::as_str)
                .unwrap_or("")
                .chars()
                .count(),
        );
    }
    messages[start..].to_vec()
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
    chat_with_assistant(
        runtime,
        scheduler,
        db,
        settings,
        user_id,
        conversation_id,
        message_id,
        model,
        content,
        cancel,
        callback,
        None,
        None,
    )
    .await
    .map(|_| ())
}

/// Prepared knowledge for one reply: the prompt passages and the marker nonce.
pub struct KnowledgeContext {
    pub passages: Vec<Value>,
    pub nonce: String,
    pub tokens: usize,
}

#[allow(clippy::too_many_arguments, clippy::unnecessary_mut_passed, clippy::needless_borrow, clippy::explicit_auto_deref)]
pub async fn chat_with_assistant<R: RuntimeAdapter>(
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
    config: Option<&crate::assistant::AssistantConfig>,
    knowledge: Option<&KnowledgeContext>,
) -> Result<Option<crate::assistant::ChatResult>, RuntimeError> {
    let effective = config.map(|c| c.effective_settings(settings));
    let request_settings = effective.as_ref().unwrap_or(settings);
    let rule_chars = match (config, knowledge) {
        (Some(c), Some(_)) => crate::assistant::knowledge_rules(c).chars().count(),
        _ => 0,
    };
    let reserved = config.map_or(0, |c| c.prompt_chars())
        + rule_chars
        + knowledge.map_or(0, |k| k.tokens);
    check_input_reserved(content, request_settings, reserved)?;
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
    let selected = build_context(
        &conversation.messages,
        message_id,
        content,
        request_settings,
        reserved,
    );
    let selected = if let (Some(c), Some(k)) = (config, knowledge) {
        crate::assistant::assemble_knowledge_prompt(c, &selected, &k.passages, &k.nonce)
    } else if let Some(c) = config {
        crate::assistant::assemble_prompt(c, &selected)
    } else {
        selected
    };
    let _permit = scheduler.acquire(cancel).await?;
    let mut text = String::new();
    let mut marker_stream = config.map(|_| crate::assistant::MarkerStream::new());
    let mut usage: Option<Value> = None;
    let mut persistence_error = None;
    let mut on_chunk = |v: Value| {
        if let Some(delta) = v.pointer("/message/content").and_then(Value::as_str) {
            if let Some(stream) = marker_stream.as_mut() {
                if let Some(safe) = stream.push(delta) {
                    callback(&safe);
                }
                text = stream.visible().to_owned();
            } else {
                text.push_str(delta);
                callback(delta);
            }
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
    let options = if let Some(c) = config {
        json!({"num_ctx":request_settings.num_ctx,"num_predict":request_settings.max_output_tokens,"temperature":c.params.temperature,"top_p":c.params.top_p})
    } else {
        json!({"num_ctx":settings.num_ctx,"num_predict":settings.max_output_tokens})
    };
    let request = json!({"model":model,"messages":selected,"options":options,"keep_alive":settings.keep_alive});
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
    let parsed = if result.is_ok() {
        config.zip(marker_stream.as_mut()).map(|(c, stream)| {
            let (delta, visible, parsed) = stream.finish(c);
            if let Some(delta) = delta {
                callback(&delta);
            }
            text = visible;
            parsed
        })
    } else {
        None
    };
    db.update_message(user_id, message_id, &text, status, usage.as_ref())
        .map_err(|e| RuntimeError {
            code: "internal",
            message: e.to_string(),
        })?;

    result.map(|_| parsed)
}
#[cfg(test)]
mod tests {
    use super::*;
    type TestFuture<'a, T> =
        std::pin::Pin<Box<dyn std::future::Future<Output = Result<T, RuntimeError>> + Send + 'a>>;
    struct RuntimeTestDouble {
        request: Mutex<Option<Value>>,
        stop: bool,
    }
    impl RuntimeAdapter for RuntimeTestDouble {
        fn version(&self) -> TestFuture<'_, Value> {
            Box::pin(async { unreachable!() })
        }
        fn tags(&self) -> TestFuture<'_, Value> {
            Box::pin(async { unreachable!() })
        }
        fn ps(&self) -> TestFuture<'_, Value> {
            Box::pin(async { unreachable!() })
        }
        fn show<'a>(&'a self, _: &'a str) -> TestFuture<'a, Value> {
            Box::pin(async { unreachable!() })
        }
        fn delete<'a>(&'a self, _: &'a str) -> TestFuture<'a, Value> {
            Box::pin(async { unreachable!() })
        }
        fn keep_alive<'a>(&'a self, _: &'a str, _: Value) -> TestFuture<'a, Value> {
            Box::pin(async { unreachable!() })
        }
        fn pull<'a>(
            &'a self,
            _: &'a str,
            _: &'a CancellationToken,
            _: &'a mut (dyn FnMut(Value) + Send),
        ) -> TestFuture<'a, ()> {
            Box::pin(async { unreachable!() })
        }
        fn chat<'a>(
            &'a self,
            request: Value,
            _: &'a CancellationToken,
            callback: &'a mut (dyn FnMut(Value) + Send),
        ) -> TestFuture<'a, ()> {
            Box::pin(async move {
                *self.request.lock().unwrap() = Some(request);
                callback(json!({"message":{"content":"hello\n[[HAND"}}));
                if self.stop {
                    Err(err("cancelled", "Cancelled"))
                } else {
                    callback(json!({"message":{"content":"OFF: refund]]\nok"}}));
                    Ok(())
                }
            })
        }
    }
    #[tokio::test]
    async fn assistant_stream_stop_and_effective_options() {
        for stop in [true, false] {
            let dir = tempfile::tempdir().unwrap();
            let mut db = AiDatabase::open(dir.path()).unwrap();
            db.create_conversation("owner", "c", "title", None).unwrap();
            db.append_message("owner", "c", "m", "assistant", "", "streaming")
                .unwrap();
            let settings = AiSettings {
                num_ctx: 2000,
                max_output_tokens: 300,
                ..Default::default()
            };
            let mut config = crate::assistant::AssistantConfig::template(None, &settings).unwrap();
            config.params.num_ctx = 1200;
            config.params.max_output_tokens = 200;
            let runtime = RuntimeTestDouble {
                request: Mutex::new(None),
                stop,
            };
            let request_settings = if stop {
                AiSettings {
                    num_ctx: 1000,
                    max_output_tokens: 100,
                    ..settings.clone()
                }
            } else {
                settings.clone()
            };
            let overflow = chat_with_assistant(
                &runtime,
                &Scheduler::new(1, 1),
                &mut db,
                &settings,
                "owner",
                "c",
                "m",
                "model",
                &"x".repeat(1200),
                &CancellationToken::new(),
                &mut |_| {},
                Some(&config),
                None,
            )
            .await;
            assert_eq!(overflow.unwrap_err().code, "context_overflow");
            assert!(runtime.request.lock().unwrap().is_none());
            let mut emitted = String::new();
            let result = chat_with_assistant(
                &runtime,
                &Scheduler::new(1, 1),
                &mut db,
                &request_settings,
                "owner",
                "c",
                "m",
                "model",
                "hi",
                &CancellationToken::new(),
                &mut |s| emitted.push_str(s),
                Some(&config),
                None,
            )
            .await;
            let message = db
                .get_conversation("owner", "c")
                .unwrap()
                .unwrap()
                .messages
                .remove(0);
            assert_eq!(message.content, if stop { "hello\n" } else { "hello\nok" });
            assert_eq!(message.content, emitted);
            assert_eq!(message.status, if stop { "stopped" } else { "complete" });
            assert_eq!(result.is_err(), stop);
            let request = runtime.request.lock().unwrap();
            assert_eq!(
                request.as_ref().unwrap()["options"]["num_ctx"],
                if stop { 1000 } else { 1200 }
            );
            assert_eq!(
                request.as_ref().unwrap()["options"]["num_predict"],
                if stop { 100 } else { 200 }
            );
            let lowered = AiSettings {
                num_ctx: 1000,
                max_output_tokens: 100,
                ..settings.clone()
            };
            let effective = config.effective_settings(&lowered);
            assert_eq!(
                (effective.num_ctx, effective.max_output_tokens),
                (1000, 100)
            );
            assert_eq!(
                check_input_reserved(
                    &"x".repeat(1200),
                    &config.effective_settings(&settings),
                    config.prompt_chars()
                )
                .unwrap_err()
                .code,
                "context_overflow"
            );
        }
    }
    #[test]
    fn trim_keeps_newest_and_always_last() {
        let messages = vec![
            json!({"content":"old"}),
            json!({"content":"middle"}),
            json!({"content":"new"}),
        ];
        assert_eq!(trim_messages(&messages, 9), messages[1..]);
        assert_eq!(trim_messages(&messages, 0), messages[2..]);
        assert!(trim_messages(&[], 0).is_empty());
    }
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
                retrieval: None,
                assistant_version: None,
                request_id: None,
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
        let context = build_context(&messages, "4", "new", &settings, 0);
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
