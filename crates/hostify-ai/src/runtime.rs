use futures_util::StreamExt;
use serde_json::{Value, json};
use std::{future::Future, pin::Pin, time::Duration};
use tokio_util::sync::CancellationToken;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeError {
    pub code: &'static str,
    pub message: String,
}
impl std::fmt::Display for RuntimeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}
impl std::error::Error for RuntimeError {}
type RuntimeResult<T> = Result<T, RuntimeError>;
type FutureResult<'a, T> = Pin<Box<dyn Future<Output = RuntimeResult<T>> + Send + 'a>>;
fn error(code: &'static str, message: impl Into<String>) -> RuntimeError {
    RuntimeError {
        code,
        message: message.into(),
    }
}
fn classify(message: &str, status: Option<reqwest::StatusCode>) -> RuntimeError {
    let lower = message.to_ascii_lowercase();
    let code = if status == Some(reqwest::StatusCode::NOT_FOUND) || lower.contains("not found") {
        "model_missing"
    } else if lower.contains("memory") || lower.contains("out of memory") {
        "insufficient_memory"
    } else if lower.contains("failed to load")
        || lower.contains("unable to load")
        || lower.contains("runner process")
        || lower.contains("does not support chat")
    {
        "model_load_failed"
    } else {
        "internal"
    };
    error(code, message)
}
fn transport(e: reqwest::Error) -> RuntimeError {
    // Windows may time out connecting to a closed loopback port. Connect-phase
    // timeouts mean the runtime is offline; response timeouts remain distinct.
    if e.is_connect() {
        error("runtime_offline", e.to_string())
    } else if e.is_timeout() {
        error("timeout", e.to_string())
    } else {
        error("internal", e.to_string())
    }
}

pub trait RuntimeAdapter: Send + Sync {
    fn version(&self) -> FutureResult<'_, Value>;
    fn tags(&self) -> FutureResult<'_, Value>;
    fn ps(&self) -> FutureResult<'_, Value>;
    fn show<'a>(&'a self, model: &'a str) -> FutureResult<'a, Value>;
    fn delete<'a>(&'a self, model: &'a str) -> FutureResult<'a, Value>;
    fn keep_alive<'a>(&'a self, model: &'a str, value: Value) -> FutureResult<'a, Value>;
    fn pull<'a>(
        &'a self,
        model: &'a str,
        cancel: &'a CancellationToken,
        callback: &'a mut (dyn FnMut(Value) + Send),
    ) -> FutureResult<'a, ()>;
    fn chat<'a>(
        &'a self,
        request: Value,
        cancel: &'a CancellationToken,
        callback: &'a mut (dyn FnMut(Value) + Send),
    ) -> FutureResult<'a, ()>;
}
pub struct OllamaAdapter {
    base: reqwest::Url,
    client: reqwest::Client,
}
impl OllamaAdapter {
    pub fn new(base: &str, timeout: Duration) -> Result<Self, crate::Error> {
        Ok(Self {
            base: crate::loopback_url(base)?,
            client: reqwest::Client::builder()
                .no_proxy()
                .connect_timeout((timeout / 2).min(Duration::from_millis(500)))
                .redirect(reqwest::redirect::Policy::none())
                .timeout(timeout)
                .build()
                .map_err(|_| crate::Error::InvalidInput)?,
        })
    }
    async fn request(
        &self,
        method: reqwest::Method,
        path: &str,
        body: Option<Value>,
    ) -> RuntimeResult<Value> {
        let mut request = self.client.request(
            method,
            self.base
                .join(path)
                .map_err(|e| error("internal", e.to_string()))?,
        );
        if let Some(body) = body {
            request = request.json(&body);
        }
        let response = request.send().await.map_err(transport)?;
        let status = response.status();
        let text = response.text().await.map_err(transport)?;
        if !status.is_success() {
            return Err(classify(&text, Some(status)));
        }
        if text.is_empty() {
            Ok(json!({}))
        } else {
            serde_json::from_str(&text).map_err(|e| error("internal", e.to_string()))
        }
    }
    async fn stream(
        &self,
        path: &str,
        body: Value,
        cancel: &CancellationToken,
        callback: &mut (dyn FnMut(Value) + Send),
        chat: bool,
    ) -> RuntimeResult<()> {
        let request = self
            .client
            .post(
                self.base
                    .join(path)
                    .map_err(|e| error("internal", e.to_string()))?,
            )
            .json(&body)
            .send();
        let response = tokio::select! { _=cancel.cancelled()=>return Err(error("cancelled","Cancelled")), r=request=>r.map_err(transport)? };
        let status = response.status();
        if !status.is_success() {
            let text = response.text().await.map_err(transport)?;
            return Err(classify(&text, Some(status)));
        }
        let mut stream = response.bytes_stream();
        let mut pending = Vec::new();
        let mut filter = ThinkFilter::default();
        loop {
            if cancel.is_cancelled() {
                return Err(error("cancelled", "Cancelled"));
            }
            let chunk = tokio::select! { _=cancel.cancelled()=>return Err(error("cancelled","Cancelled")), chunk=stream.next()=>chunk };
            let Some(chunk) = chunk else { break };
            pending.extend_from_slice(&chunk.map_err(transport)?);
            while let Some(index) = pending.iter().position(|&b| b == b'\n') {
                let line: Vec<u8> = pending.drain(..=index).collect();
                if line.iter().all(u8::is_ascii_whitespace) {
                    continue;
                }
                let mut value: Value =
                    serde_json::from_slice(&line).map_err(|e| error("internal", e.to_string()))?;
                if let Some(e) = value.get("error").and_then(Value::as_str) {
                    return Err(classify(e, None));
                }
                if chat
                    && let Some(message) = value.get_mut("message").and_then(Value::as_object_mut)
                {
                    message.remove("thinking");
                    if let Some(content) = message.get_mut("content")
                        && let Some(s) = content.as_str()
                    {
                        *content = Value::String(filter.push(s));
                    }
                }
                callback(value);
                if cancel.is_cancelled() {
                    return Err(error("cancelled", "Cancelled"));
                }
            }
        }
        if !pending.iter().all(u8::is_ascii_whitespace) {
            return Err(error("internal", "Incomplete runtime stream"));
        }
        Ok(())
    }
}
impl OllamaAdapter {
    /// Streams a local file to Ollama's blob store. The file itself is only read.
    pub async fn push_blob(
        &self,
        path: &std::path::Path,
        digest: &str,
        cancel: &CancellationToken,
    ) -> RuntimeResult<()> {
        let url = self
            .base
            .join(&format!("api/blobs/{digest}"))
            .map_err(|e| error("internal", e.to_string()))?;
        let exists = self.client.head(url.clone()).send().await.map_err(transport)?;
        if exists.status().is_success() {
            return Ok(());
        }
        let file = tokio::fs::File::open(path)
            .await
            .map_err(|_| error("extraction_failed", "The model file could not be read"))?;
        let body = reqwest::Body::wrap_stream(tokio_util::io::ReaderStream::new(file));
        let send = self.client.post(url).body(body).send();
        let response = tokio::select! {
            _ = cancel.cancelled() => return Err(error("cancelled", "Cancelled")),
            response = send => response.map_err(transport)?,
        };
        let status = response.status();
        if !status.is_success() {
            let text = response.text().await.map_err(transport)?;
            return Err(classify(&text, Some(status)));
        }
        Ok(())
    }
    /// Creates a named model from a blob already in Ollama's store.
    pub async fn create_from_blob(
        &self,
        name: &str,
        file_name: &str,
        digest: &str,
        cancel: &CancellationToken,
        callback: &mut (dyn FnMut(Value) + Send),
    ) -> RuntimeResult<()> {
        self.stream(
            "api/create",
            json!({"model":name,"files":{file_name:digest},"stream":true}),
            cancel,
            callback,
            false,
        )
        .await
    }
}
#[derive(Default)]
struct ThinkFilter {
    buffer: String,
    thinking: bool,
}
impl ThinkFilter {
    fn push(&mut self, text: &str) -> String {
        self.buffer.push_str(text);
        let mut output = String::new();
        loop {
            let marker = if self.thinking { "</think>" } else { "<think>" };
            if let Some(i) = self.buffer.find(marker) {
                if !self.thinking {
                    output.push_str(&self.buffer[..i]);
                }
                self.buffer.drain(..i + marker.len());
                self.thinking = !self.thinking;
            } else {
                let hold = (1..marker.len())
                    .rev()
                    .find(|&n| self.buffer.ends_with(&marker[..n]))
                    .unwrap_or(0);
                let end = self.buffer.len() - hold;
                if !self.thinking {
                    output.push_str(&self.buffer[..end]);
                }
                self.buffer.drain(..end);
                break;
            }
        }
        output
    }
}
impl RuntimeAdapter for OllamaAdapter {
    fn version(&self) -> FutureResult<'_, Value> {
        Box::pin(self.request(reqwest::Method::GET, "api/version", None))
    }
    fn tags(&self) -> FutureResult<'_, Value> {
        Box::pin(self.request(reqwest::Method::GET, "api/tags", None))
    }
    fn ps(&self) -> FutureResult<'_, Value> {
        Box::pin(self.request(reqwest::Method::GET, "api/ps", None))
    }
    fn show<'a>(&'a self, model: &'a str) -> FutureResult<'a, Value> {
        Box::pin(self.request(
            reqwest::Method::POST,
            "api/show",
            Some(json!({"model":model})),
        ))
    }
    fn delete<'a>(&'a self, model: &'a str) -> FutureResult<'a, Value> {
        Box::pin(self.request(
            reqwest::Method::DELETE,
            "api/delete",
            Some(json!({"model":model})),
        ))
    }
    fn keep_alive<'a>(&'a self, model: &'a str, value: Value) -> FutureResult<'a, Value> {
        Box::pin(self.request(
            reqwest::Method::POST,
            "api/chat",
            Some(json!({"model":model,"messages":[],"stream":false,"keep_alive":value})),
        ))
    }
    fn pull<'a>(
        &'a self,
        model: &'a str,
        cancel: &'a CancellationToken,
        callback: &'a mut (dyn FnMut(Value) + Send),
    ) -> FutureResult<'a, ()> {
        Box::pin(self.stream(
            "api/pull",
            json!({"model":model,"stream":true}),
            cancel,
            callback,
            false,
        ))
    }
    fn chat<'a>(
        &'a self,
        mut request: Value,
        cancel: &'a CancellationToken,
        callback: &'a mut (dyn FnMut(Value) + Send),
    ) -> FutureResult<'a, ()> {
        Box::pin(async move {
            request["stream"] = json!(true);
            self.stream("api/chat", request, cancel, callback, true)
                .await
        })
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn filters_split_thinking() {
        let mut f = ThinkFilter::default();
        assert_eq!(f.push("hi<th"), "hi");
        assert_eq!(f.push("ink>secret</thi"), "");
        assert_eq!(f.push("nk>bye"), "bye");
    }
}
