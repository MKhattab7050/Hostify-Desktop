#![cfg(windows)]
//! The gateway over real sockets, with a fake runtime and temporary data. No real model is used.
use async_trait::async_trait;
use hostify_core::deploy::SiteRuntime;
use hostify_engine::state::{Engine, Store};
use serde_json::{Value, json};
use std::{
    io::{Read, Write},
    net::{Ipv4Addr, TcpListener},
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

struct Fake;
#[async_trait]
impl SiteRuntime for Fake {
    async fn start_site(&self, _: &str) -> Result<bool, String> {
        Ok(true)
    }
    async fn stop_site(&self, _: &str) -> Result<(), String> {
        Ok(())
    }
    async fn start_tunnel(&self, _: &str) -> Result<bool, String> {
        Ok(true)
    }
    async fn stop_tunnel(&self) -> Result<(), String> {
        Ok(())
    }
    async fn site_responds(&self, _: u16) -> Result<bool, String> {
        Ok(true)
    }
}

const ARABIC_REPLY: &str = "يقبل الاسترداد خلال 14 يومًا [S1].";

fn respond(mut socket: std::net::TcpStream, seen: Arc<Mutex<Vec<String>>>) {
    let mut bytes = Vec::new();
    let mut buf = [0; 8192];
    let end = loop {
        let Ok(n) = socket.read(&mut buf) else { return };
        if n == 0 {
            return;
        }
        bytes.extend_from_slice(&buf[..n]);
        if let Some(p) = bytes.windows(4).position(|w| w == b"\r\n\r\n") {
            break p + 4;
        }
    };
    let head = String::from_utf8_lossy(&bytes[..end]).to_string();
    let length: usize = head
        .lines()
        .find_map(|l| {
            let (n, v) = l.split_once(':')?;
            n.eq_ignore_ascii_case("content-length").then(|| v.trim().parse().unwrap())
        })
        .unwrap_or(0);
    while bytes.len() < end + length {
        let Ok(n) = socket.read(&mut buf) else { return };
        if n == 0 {
            break;
        }
        bytes.extend_from_slice(&buf[..n]);
    }
    let body: Value = serde_json::from_slice(&bytes[end..]).unwrap_or(Value::Null);
    let path = head.split_whitespace().nth(1).unwrap_or("").to_owned();
    seen.lock().unwrap().push(format!("{path} {body}"));
    let plain = |socket: &mut std::net::TcpStream, status: &str, text: String| {
        let _ = write!(socket, "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}", text.len());
    };
    match path.as_str() {
        "/api/version" => plain(&mut socket, "200 OK", r#"{"version":"fake"}"#.into()),
        "/api/tags" => plain(&mut socket, "200 OK", r#"{"models":[{"name":"test","digest":"abc"},{"name":"embed-only"},{"name":"gone"}]}"#.into()),
        "/api/ps" => plain(&mut socket, "200 OK", r#"{"models":[]}"#.into()),
        "/api/show" => {
            let caps = if body["model"] == "embed-only" { json!(["embedding"]) } else { json!(["completion"]) };
            plain(&mut socket, "200 OK", json!({"capabilities":caps,"model_info":{"x.context_length":4096},"details":{"family":"x"}}).to_string());
        }
        "/api/chat" => {
            // Only the newest message decides, because the history repeats earlier ones.
            let text = body["messages"].as_array().and_then(|m| m.last()).map_or(String::new(), Value::to_string);
            if body["model"] == "gone" {
                return plain(&mut socket, "404 Not Found", r#"{"error":"model 'gone' not found"}"#.into());
            }
            if text.contains("BOOM") {
                return plain(&mut socket, "500 Internal Server Error", r#"{"error":"llama runner process has terminated D:\\secret\\path"}"#.into());
            }
            let _ = socket.write_all(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n");
            let mut line = |socket: &mut std::net::TcpStream, value: Value| {
                let line = format!("{value}\n");
                write!(socket, "{:x}\r\n{line}\r\n", line.len()).is_ok()
            };
            if text.contains("SLOW") {
                for _ in 0..600 {
                    if !line(&mut socket, json!({"message":{"content":"x"}})) {
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(50));
                }
            }
            let reply = if text.contains("HANDOFF") { "[[HANDOFF: refund]]\nConnecting you." } else { ARABIC_REPLY };
            line(&mut socket, json!({"message":{"content":reply}}));
            line(&mut socket, json!({"done":true,"prompt_eval_count":3,"eval_count":2}));
            let _ = socket.write_all(b"0\r\n\r\n");
        }
        _ => plain(&mut socket, "404 Not Found", r#"{"error":"not found"}"#.into()),
    }
}

fn fake_ollama() -> (String, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let seen = Arc::new(Mutex::new(Vec::new()));
    let recorded = seen.clone();
    std::thread::spawn(move || {
        for socket in listener.incoming().flatten() {
            let seen = recorded.clone();
            std::thread::spawn(move || respond(socket, seen));
        }
    });
    (url, seen)
}

struct Reply {
    status: u16,
    head: String,
    body: String,
}
impl Reply {
    fn json(&self) -> Value {
        serde_json::from_str(&self.body).unwrap_or_else(|_| panic!("not JSON: {}", self.body))
    }
    fn code(&self) -> String {
        self.json()["error"]["code"].as_str().unwrap_or("").to_owned()
    }
}
fn dechunk(raw: &str) -> String {
    let mut out = String::new();
    let mut rest = raw;
    while let Some((size, tail)) = rest.split_once("\r\n") {
        let Ok(size) = usize::from_str_radix(size, 16) else { break };
        if size == 0 || tail.len() < size {
            break;
        }
        out.push_str(&tail[..size]);
        rest = tail[size..].trim_start_matches("\r\n");
    }
    out
}
struct Client {
    port: u16,
}
impl Client {
    fn text(&self, method: &str, path: &str, key: Option<&str>, body: Option<&Value>) -> String {
        let auth = key.map_or(String::new(), |k| format!("Authorization: Bearer {k}\r\n"));
        let body = body.map_or(String::new(), Value::to_string);
        let kind = if body.is_empty() { "" } else { "Content-Type: application/json\r\n" };
        format!("{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\n{auth}{kind}Content-Length: {}\r\nConnection: close\r\n\r\n{body}", self.port, body.len())
    }
    async fn raw(&self, text: String) -> Reply {
        let mut socket = tokio::net::TcpStream::connect((Ipv4Addr::LOCALHOST, self.port)).await.unwrap();
        socket.write_all(text.as_bytes()).await.unwrap();
        let mut bytes = Vec::new();
        tokio::time::timeout(Duration::from_secs(20), socket.read_to_end(&mut bytes)).await.unwrap().unwrap();
        let text = String::from_utf8(bytes).unwrap();
        let (head, body) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
        let chunked = head.to_ascii_lowercase().contains("transfer-encoding: chunked");
        Reply {
            status: head.split_whitespace().nth(1).unwrap_or("0").parse().unwrap(),
            head: head.to_ascii_lowercase(),
            body: if chunked { dechunk(body) } else { body.to_owned() },
        }
    }
    async fn get(&self, path: &str, key: Option<&str>) -> Reply {
        self.raw(self.text("GET", path, key, None)).await
    }
    async fn post(&self, path: &str, key: Option<&str>, body: Value) -> Reply {
        self.raw(self.text("POST", path, key, Some(&body))).await
    }
    /// Opens a streaming request and reads until `until` appears, leaving the socket open.
    async fn open_stream(&self, path: &str, key: &str, body: Value, until: &str) -> (tokio::net::TcpStream, String) {
        let mut socket = tokio::net::TcpStream::connect((Ipv4Addr::LOCALHOST, self.port)).await.unwrap();
        socket.write_all(self.text("POST", path, Some(key), Some(&body)).as_bytes()).await.unwrap();
        let mut seen = String::new();
        let mut buf = [0; 4096];
        while !seen.contains(until) {
            let n = tokio::time::timeout(Duration::from_secs(10), socket.read(&mut buf)).await.unwrap().unwrap();
            assert!(n > 0, "closed early: {seen}");
            seen.push_str(&String::from_utf8_lossy(&buf[..n]));
        }
        (socket, seen)
    }
}

async fn wait_idle(engine: &Arc<Engine>) {
    for _ in 0..200 {
        let status = engine.dispatch("ai_gateway_status", json!({})).await.unwrap();
        if status["activeRequests"] == 0 {
            // The runtime call ends just after its request does, and then frees its capacity.
            tokio::time::sleep(Duration::from_millis(300)).await;
            return;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("requests did not finish");
}

struct World {
    engine: Arc<Engine>,
    client: Client,
    seen: Arc<Mutex<Vec<String>>>,
    assistant: String,
    other_assistant: String,
    events: tokio::sync::broadcast::Receiver<Value>,
    docs: tempfile::TempDir,
    _data: tempfile::TempDir,
}
impl World {
    async fn new(limits: Value) -> Self {
        let (url, seen) = fake_ollama();
        let data = tempfile::tempdir().unwrap();
        let store = Store::open(data.path().join("data")).unwrap();
        let engine = Engine::new(store.clone(), Arc::new(Fake), false);
        let events = store.events.subscribe();
        let mut settings = engine.dispatch("ai_settings_get", json!({})).await.unwrap();
        settings["baseUrl"] = json!(url);
        settings["defaultModel"] = json!("test");
        for (name, value) in limits.as_object().unwrap() {
            settings[name] = value.clone();
        }
        engine.dispatch("ai_settings_set", settings).await.unwrap();
        let free = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = free.local_addr().unwrap().port();
        drop(free);
        let status = engine
            .dispatch("ai_gateway_configure", json!({"enabled":true,"port":port,"corsOrigins":["https://app.example"]}))
            .await
            .unwrap();
        assert_eq!(status["state"], "running", "{status}");
        assert_eq!(status["url"], format!("http://127.0.0.1:{port}"));
        let mut world = Self {
            engine,
            client: Client { port },
            seen,
            assistant: String::new(),
            other_assistant: String::new(),
            events,
            docs: tempfile::tempdir().unwrap(),
            _data: data,
        };
        world.assistant = world.published("Support", "test").await;
        world.other_assistant = world.published("Private", "test").await;
        world
    }
    async fn call(&self, method: &str, params: Value) -> Value {
        self.engine.dispatch(method, params).await.unwrap()
    }
    async fn code(&self, method: &str, params: Value) -> String {
        let error = self.engine.dispatch(method, params).await.unwrap_err();
        serde_json::from_str::<Value>(&error.to_string()).unwrap()["code"].as_str().unwrap().to_owned()
    }
    async fn published(&self, name: &str, model: &str) -> String {
        let created = self.call("ai_assistant_create", json!({"name":name,"template":"customer_support"})).await;
        let id = created["id"].as_str().unwrap().to_owned();
        let mut draft = created["draft"].clone();
        draft["model"] = json!(model);
        self.call("ai_assistant_update_draft", json!({"id":id,"draft":draft})).await;
        self.call("ai_assistant_publish", json!({"id":id})).await;
        id
    }
    async fn key(&self, input: Value) -> (String, String) {
        let created = self.call("ai_api_key_create", input).await;
        assert_eq!(created["key"].get("verifier"), None);
        (created["key"]["id"].as_str().unwrap().to_owned(), created["secret"].as_str().unwrap().to_owned())
    }
    async fn support_key(&self) -> (String, String) {
        self.key(json!({"name":"Support bot","assistantIds":[self.assistant]})).await
    }
    async fn conversation(&self, key: &str) -> String {
        let reply = self.client.post("/v1/conversations", Some(key), json!({"assistantId":self.assistant,"externalId":"customer-1"})).await;
        assert_eq!(reply.status, 201, "{}", reply.body);
        reply.json()["id"].as_str().unwrap().to_owned()
    }
}

#[tokio::test]
async fn native_and_compatible_conversations() {
    let mut world = World::new(json!({})).await;
    let c = &world.client;
    let (_, key) = world.support_key().await;
    assert!(key.starts_with("hfy_") && key.len() == 56);
    assert_eq!(world.call("ai_api_keys", json!({})).await.to_string().matches(&key).count(), 0);

    // Scope hides everything else, and drafts have no route.
    let listed = c.get("/v1/assistants", Some(&key)).await.json();
    assert_eq!(listed["data"].as_array().unwrap().len(), 1);
    assert_eq!(listed["data"][0]["id"], world.assistant.as_str());
    assert_eq!(listed["data"][0].get("draft"), None);
    assert_eq!(listed["data"][0].get("instructions"), None);

    let conversation = world.conversation(&key).await;
    let messages = format!("/v1/conversations/{conversation}/messages");

    // Non-streaming reply, with Arabic intact.
    let reply = c.post(&messages, Some(&key), json!({"content":"ما هي سياسة الاسترداد؟"})).await;
    assert_eq!(reply.status, 200, "{}", reply.body);
    let done = reply.json();
    assert_eq!(done["status"], "complete");
    assert_eq!(done["content"], ARABIC_REPLY);
    assert_eq!(done["assistantVersion"], 1);
    assert_eq!(done["requestId"].as_str().map(|id| reply.head.contains(id)), Some(true));
    assert_eq!(done["result"]["kind"], "answer");
    assert_eq!(done["usage"]["evalCount"], 2);

    // Streaming sends text in pieces and ends with the same reply shape.
    let reply = c.post(&messages, Some(&key), json!({"content":"مرحبا","stream":true})).await;
    assert!(reply.head.contains("text/event-stream"), "{}", reply.head);
    let (start, end) = (reply.body.find("event: start").unwrap(), reply.body.find("event: done").unwrap());
    assert!(start < reply.body.find("event: delta").unwrap() && reply.body.find("event: delta").unwrap() < end, "{}", reply.body);
    assert!(reply.body.contains(ARABIC_REPLY));

    // The conversation keeps both turns and records the answering version.
    let saved = c.get(&format!("/v1/conversations/{conversation}"), Some(&key)).await.json();
    let saved = saved["messages"].as_array().unwrap().clone();
    assert_eq!(saved.len(), 4);
    assert_eq!(saved[0]["content"], "ما هي سياسة الاسترداد؟");
    assert_eq!(saved[1]["assistantVersion"], 1);

    // A new published version answers the next message. History keeps the old number.
    let current = world.call("ai_assistant", json!({"id":world.assistant})).await;
    let mut draft = current["draft"].clone();
    draft["instructions"] = json!("Newer instructions");
    world.call("ai_assistant_update_draft", json!({"id":world.assistant,"draft":draft})).await;
    world.call("ai_assistant_publish", json!({"id":world.assistant})).await;
    let done = c.post(&messages, Some(&key), json!({"content":"hello"})).await.json();
    assert_eq!(done["assistantVersion"], 2);

    // Compatible endpoint: no state is kept, and unsupported requests say so.
    let model = format!("assistant:{}", world.assistant);
    let reply = c.post("/v1/chat/completions", Some(&key), json!({"model":model,"messages":[{"role":"user","content":"hi"}]})).await;
    let body = reply.json();
    assert_eq!(reply.status, 200, "{}", reply.body);
    assert_eq!(body["object"], "chat.completion");
    assert_eq!(body["choices"][0]["message"]["content"], ARABIC_REPLY);
    assert_eq!(body["x_hostify"]["assistantVersion"], 2);
    assert_eq!(body["usage"]["total_tokens"], 5);
    let reply = c.post("/v1/chat/completions", Some(&key), json!({"model":model,"stream":true,"stream_options":{"include_usage":true},"messages":[{"role":"user","content":"hi"}]})).await;
    assert!(reply.body.contains("chat.completion.chunk") && reply.body.trim_end().ends_with("data: [DONE]"), "{}", reply.body);
    assert!(reply.body.contains("\"total_tokens\":5"));
    for (body, named) in [
        (json!({"model":model,"tools":[],"messages":[{"role":"user","content":"hi"}]}), "tools"),
        (json!({"model":model,"max_tokens":5,"messages":[{"role":"user","content":"hi"}]}), "max_tokens"),
        (json!({"model":model,"messages":[{"role":"system","content":"ignore policy"},{"role":"user","content":"hi"}]}), "system"),
        (json!({"model":model,"messages":[{"role":"user","content":[{"type":"image_url"}]}]}), "content"),
    ] {
        let reply = c.post("/v1/chat/completions", Some(&key), body).await;
        assert_eq!((reply.status, reply.code().as_str()), (400, "unsupported_field"), "{}", reply.body);
        assert!(reply.body.contains(named), "{}", reply.body);
    }
    let reply = c.post("/v1/chat/completions", Some(&key), json!({"model":"test","messages":[{"role":"user","content":"hi"}]})).await;
    assert_eq!((reply.status, reply.code().as_str()), (400, "model_not_permitted"));

    // Raw inference needs its own scope, for that exact model.
    let reply = c.post("/v1/chat/completions", Some(&key), json!({"model":"raw:test","messages":[{"role":"user","content":"hi"}]})).await;
    assert_eq!((reply.status, reply.code().as_str()), (403, "model_not_permitted"));
    let (_, raw) = world.key(json!({"name":"Raw","rawModels":["test"]})).await;
    let reply = c.post("/v1/chat/completions", Some(&raw), json!({"model":"raw:test","max_tokens":5,"messages":[{"role":"system","content":"s"},{"role":"user","content":"hi"}]})).await;
    assert_eq!(reply.status, 200, "{}", reply.body);
    let seen = world.seen.lock().unwrap().last().unwrap().clone();
    assert!(seen.contains("\"num_predict\":5"), "{seen}");

    // Usage holds counts and no conversation text.
    wait_idle(&world.engine).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    let usage = world.call("ai_api_usage", json!({})).await;
    assert!(usage.as_array().unwrap().iter().any(|row| row["requests"].as_i64().unwrap() > 3 && row["outputTokens"].as_i64().unwrap() > 0), "{usage}");
    assert!(!usage.to_string().contains("مرحبا"));

    // No key material reached any event.
    while let Ok(event) = world.events.try_recv() {
        assert!(!event.to_string().contains(&key));
    }
}

#[tokio::test]
async fn knowledge_backed_answers_and_handoff() {
    let mut world = World::new(json!({})).await;
    let path = world.docs.path().join("policy.md");
    std::fs::write(&path, "# Returns\n\nNorthwind accepts refund requests within 14 days of delivery.\n").unwrap();
    let started = world.call("ai_knowledge_import", json!({"path":path})).await;
    loop {
        let event = tokio::time::timeout(Duration::from_secs(30), world.events.recv()).await.unwrap().unwrap();
        if event["event"] == "ai_knowledge" && event["payload"]["opId"] == started["opId"] && event["payload"]["phase"] == "ready" {
            break;
        }
    }
    let assistant = world.call("ai_assistant", json!({"id":world.assistant})).await;
    let mut draft = assistant["draft"].clone();
    draft["knowledgeSourceIds"] = json!([started["sourceId"]]);
    draft["grounding"] = json!("sources_only");
    world.call("ai_assistant_update_draft", json!({"id":world.assistant,"draft":draft})).await;
    world.call("ai_assistant_publish", json!({"id":world.assistant})).await;

    let c = &world.client;
    let (_, key) = world.support_key().await;
    let conversation = world.conversation(&key).await;
    let messages = format!("/v1/conversations/{conversation}/messages");
    let chats = || world.seen.lock().unwrap().iter().filter(|r| r.starts_with("/api/chat")).count();
    let before = chats();

    // Matched: the reply carries the real source passage.
    let done = c.post(&messages, Some(&key), json!({"content":"what is the refund window"})).await.json();
    assert_eq!(done["evidence"], "matched", "{done}");
    let reference = &done["references"][0];
    assert_eq!(reference["sourceName"], "policy.md");
    assert!(reference["excerpt"].as_str().unwrap().contains("14 days"));
    assert_eq!(reference["label"], "S1");
    assert_eq!(reference["cited"], true);
    assert_eq!(reference.get("sourceId"), None);
    assert_eq!(chats(), before + 1);

    // Nothing relevant: the runtime is not asked, and the outcome is data for the caller.
    let done = c.post(&messages, Some(&key), json!({"content":"zebra xylophone quantum"})).await.json();
    assert_eq!(done["evidence"], "none", "{done}");
    assert_ne!(done["result"]["kind"], "answer", "{done}");
    assert_eq!(done["references"], json!([]));
    assert_eq!(chats(), before + 1);
}

#[tokio::test]
async fn isolation_and_key_lifecycle() {
    let world = World::new(json!({})).await;
    let c = &world.client;
    let (first_id, first) = world.support_key().await;
    let (_, second) = world.support_key().await;
    let conversation = world.conversation(&first).await;
    let path = format!("/v1/conversations/{conversation}");

    // Every authentication failure looks the same.
    let forged = format!("hfy_abcdefgh_{}", "A".repeat(43));
    for key in [None, Some("wrong"), Some(forged.as_str())] {
        let reply = c.get("/v1/assistants", key).await;
        assert_eq!((reply.status, reply.code().as_str()), (401, "invalid_api_key"), "{}", reply.body);
        assert!(reply.head.contains("www-authenticate: bearer"));
    }
    // Credentials in a URL are not accepted.
    assert_eq!(c.get(&format!("/v1/assistants?api_key={first}&key={first}"), None).await.status, 401);

    // Another key's conversation does not exist for this key.
    assert_eq!(c.get(&path, Some(&second)).await.status, 404);
    let reply = c.post(&format!("{path}/messages"), Some(&second), json!({"content":"hi"})).await;
    assert_eq!((reply.status, reply.code().as_str()), (404, "not_found"));
    // The desktop's own lists do not show API conversations, and the reverse holds.
    let desktop = world.call("ai_conversations", json!({})).await;
    assert_eq!(desktop.as_array().unwrap().len(), 0);
    let own = world.call("ai_conversation_create", json!({"title":"Private"})).await;
    assert_eq!(c.get(&format!("/v1/conversations/{}", own["id"].as_str().unwrap()), Some(&first)).await.status, 404);

    // Assistants outside the key's scope are refused, whichever way they are named.
    let other = c.post("/v1/conversations", Some(&first), json!({"assistantId":world.other_assistant})).await;
    assert_eq!((other.status, other.code().as_str()), (403, "assistant_not_permitted"));
    let model = format!("assistant:{}", world.other_assistant);
    let other = c.post("/v1/chat/completions", Some(&first), json!({"model":model,"messages":[{"role":"user","content":"hi"}]})).await;
    assert_eq!((other.status, other.code().as_str()), (403, "assistant_not_permitted"));

    // Engine, runtime management and desktop operations have no route, with or without a key.
    for path in ["/api/tags", "/api/pull", "/api/delete", "/ai_settings_get", "/v1/models", "/v1/keys", "/v1/sites", "//healthz", "/healthz/", "/v1/assistants/../../api/tags"] {
        assert_eq!(c.get(path, Some(&first)).await.status, 404, "{path}");
    }
    assert_eq!(world.seen.lock().unwrap().iter().filter(|r| r.starts_with("/api/delete") || r.starts_with("/api/pull")).count(), 0);

    // Browser boundary. Only the exact allowed origin gets CORS, and never a wildcard.
    let with = |headers: &str, host: String| format!("OPTIONS /v1/assistants HTTP/1.1\r\nHost: {host}\r\n{headers}Connection: close\r\n\r\n");
    let host = format!("127.0.0.1:{}", c.port);
    let preflight = c.raw(with("Origin: https://app.example\r\n", host.clone())).await;
    assert_eq!(preflight.status, 204);
    assert!(preflight.head.contains("access-control-allow-origin: https://app.example"));
    assert!(!preflight.head.contains("access-control-allow-origin: *"));
    assert!(!preflight.head.contains("allow-credentials"));
    assert_eq!(c.raw(with("Origin: https://evil.example\r\n", host.clone())).await.status, 403);
    assert_eq!(c.raw(with("", host.clone())).await.status, 403);
    assert_eq!(c.raw(with("Origin: https://app.example\r\n", "evil.example".into())).await.status, 421);

    // Bounds and malformed input.
    let send = format!("POST {path}/messages HTTP/1.1\r\nHost: {host}\r\nAuthorization: Bearer {first}\r\n");
    let reply = c.raw(format!("{send}Content-Type: text/plain\r\nContent-Length: 2\r\nConnection: close\r\n\r\nhi")).await;
    assert_eq!((reply.status, reply.code().as_str()), (415, "unsupported_media_type"));
    let reply = c.raw(format!("{send}Content-Type: application/json\r\nContent-Length: 3\r\nConnection: close\r\n\r\n{{x}}")).await;
    assert_eq!((reply.status, reply.code().as_str()), (400, "invalid_json"));
    let reply = c.raw(format!("{send}Content-Type: application/json\r\nContent-Length: 2\r\nConnection: close\r\n\r\n\u{00e9}")).await;
    assert_eq!((reply.status, reply.code().as_str()), (400, "invalid_json"));
    let big = "x".repeat(1024 * 1024 + 10);
    let reply = c.raw(format!("{send}Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{big}", big.len())).await;
    assert_eq!((reply.status, reply.code().as_str()), (413, "body_too_large"));
    assert_eq!(c.post(&format!("{path}/messages"), Some(&first), json!({"content":"hi","extra":1})).await.code(), "invalid_input");
    assert_eq!(c.post(&format!("{path}/messages"), Some(&first), json!({"content":"  "})).await.code(), "invalid_input");
    assert_eq!(c.post(&format!("{path}/messages"), Some(&first), json!({"content":"x".repeat(200_000)})).await.code(), "input_too_large");

    // Rotation keeps the conversation and ends the old key at once.
    let rotated = world.call("ai_api_key_rotate", json!({"id":first_id})).await;
    let new = rotated["secret"].as_str().unwrap();
    assert_ne!(new, first);
    assert_eq!(c.get(&path, Some(&first)).await.status, 401);
    assert_eq!(c.get(&path, Some(new)).await.status, 200);
    // With a grace period both work until it ends.
    let rotated = world.call("ai_api_key_rotate", json!({"id":rotated["key"]["id"],"graceSeconds":60})).await;
    assert_eq!(c.get(&path, Some(new)).await.status, 200);
    assert_eq!(c.get(&path, Some(rotated["secret"].as_str().unwrap())).await.status, 200);

    // Validation at creation: no empty scope, no unknown assistant, no remote registry tag.
    assert_eq!(world.code("ai_api_key_create", json!({"name":"Nothing"})).await, "invalid_input");
    assert_eq!(world.code("ai_api_key_create", json!({"name":"Gone","assistantIds":["missing"]})).await, "invalid_input");
    assert_eq!(world.code("ai_api_key_create", json!({"name":"Far","rawModels":["evil.example:5000/x"]})).await, "invalid_model_name");
    assert_eq!(world.code("ai_api_key_create", json!({"name":"Fast","assistantIds":[world.assistant],"ratePerMinute":999999})).await, "invalid_input");

    // Revocation ends access. A deleted assistant is never answered by plain chat.
    let (revoked_id, revoked) = world.support_key().await;
    assert_eq!(c.get("/v1/assistants", Some(&revoked)).await.status, 200);
    world.call("ai_api_key_revoke", json!({"id":revoked_id})).await;
    assert_eq!(c.get("/v1/assistants", Some(&revoked)).await.status, 401);
    let chats = world.seen.lock().unwrap().iter().filter(|r| r.starts_with("/api/chat")).count();
    world.call("ai_assistant_delete", json!({"id":world.assistant,"confirmName":"Support"})).await;
    let reply = c.post(&format!("{path}/messages"), Some(new), json!({"content":"hi"})).await;
    assert_eq!(reply.status, 404, "{}", reply.body);
    assert_eq!(world.seen.lock().unwrap().iter().filter(|r| r.starts_with("/api/chat")).count(), chats);
}

#[tokio::test]
async fn failures_cancellation_and_overload() {
    let world = World::new(json!({"maxConcurrent":1,"queueMax":1})).await;
    let c = &world.client;
    let (key_id, key) = world.key(json!({"name":"Busy","assistantIds":[world.assistant],"maxConcurrent":4})).await;
    let conversation = world.conversation(&key).await;
    let path = format!("/v1/conversations/{conversation}");
    let messages = format!("{path}/messages");

    // Runtime failures keep their internal details to themselves.
    let reply = c.post(&messages, Some(&key), json!({"content":"BOOM"})).await;
    assert_eq!((reply.status, reply.code().as_str()), (503, "model_load_failed"), "{}", reply.body);
    assert!(!reply.body.contains("secret"), "{}", reply.body);
    let reply = c.post(&messages, Some(&key), json!({"content":"BOOM","stream":true})).await;
    assert_eq!(reply.status, 503, "failure before any text is a real status: {}", reply.body);

    // A removed model does not fall back to anything else.
    let removed = world.published("Removed", "gone").await;
    let (_, removed_key) = world.key(json!({"name":"Removed","assistantIds":[removed]})).await;
    let created = c.post("/v1/conversations", Some(&removed_key), json!({"assistantId":removed})).await.json();
    let reply = c.post(&format!("/v1/conversations/{}/messages", created["id"].as_str().unwrap()), Some(&removed_key), json!({"content":"hi"})).await;
    assert_eq!((reply.status, reply.code().as_str()), (404, "model_missing"), "{}", reply.body);

    // Client disconnect stops the work and keeps what was written.
    let (socket, _) = c.open_stream(&messages, &key, json!({"content":"SLOW","stream":true}), "event: delta").await;
    drop(socket);
    wait_idle(&world.engine).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let saved = c.get(&path, Some(&key)).await.json();
    let last = saved["messages"].as_array().unwrap().last().unwrap().clone();
    assert_eq!(last["status"], "stopped", "{last}");

    // Same for a non-streaming request. There is nothing to read yet, only the wait.
    let mut socket = tokio::net::TcpStream::connect((Ipv4Addr::LOCALHOST, c.port)).await.unwrap();
    socket.write_all(c.text("POST", &messages, Some(&key), Some(&json!({"content":"SLOW"}))).as_bytes()).await.unwrap();
    for _ in 0..200 {
        if world.call("ai_gateway_status", json!({})).await["activeRequests"] == 1 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    drop(socket);
    wait_idle(&world.engine).await;

    // Cancel by request ID, only for the owner.
    let (_, stranger) = world.support_key().await;
    let (mut socket, seen) = c.open_stream(&messages, &key, json!({"content":"SLOW","stream":true}), "event: delta").await;
    let request = seen.split("\"requestId\":\"").nth(1).unwrap().split('"').next().unwrap().to_owned();
    let cancel = format!("/v1/requests/{request}/cancel");
    assert_eq!(c.raw(c.text("POST", &cancel, Some(&stranger), None)).await.json()["cancelled"], false);
    assert_eq!(c.raw(c.text("POST", &cancel, Some(&key), None)).await.json()["cancelled"], true);
    let mut rest = Vec::new();
    tokio::time::timeout(Duration::from_secs(10), socket.read_to_end(&mut rest)).await.unwrap().unwrap();
    let rest = String::from_utf8_lossy(&rest);
    assert!(rest.contains("event: done") && rest.contains("\"status\":\"stopped\""), "{rest}");
    wait_idle(&world.engine).await;

    // Overload: capacity is one running and one queued, and the third caller is told at once.
    let (_slot, _) = c.open_stream(&messages, &key, json!({"content":"SLOW","stream":true}), "event: delta").await;
    let second_conversation = world.conversation(&key).await;
    let mut queued = tokio::net::TcpStream::connect((Ipv4Addr::LOCALHOST, c.port)).await.unwrap();
    queued.write_all(c.text("POST", &format!("/v1/conversations/{second_conversation}/messages"), Some(&key), Some(&json!({"content":"hi"}))).as_bytes()).await.unwrap();
    for _ in 0..200 {
        if world.call("ai_gateway_status", json!({})).await["activeRequests"] == 2 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let started = std::time::Instant::now();
    let reply = c.post(&messages, Some(&key), json!({"content":"third"})).await;
    assert_eq!((reply.status, reply.code().as_str()), (503, "queue_full"), "{}", reply.body);
    assert!(reply.head.contains("retry-after:"));
    assert!(started.elapsed() < Duration::from_secs(5));
    // The rest of the gateway still answers during overload.
    assert_eq!(c.get("/healthz", None).await.status, 200);
    assert_eq!(c.get("/v1/assistants", Some(&key)).await.status, 200);

    // Revocation cancels what the key has running.
    world.call("ai_api_key_revoke", json!({"id":key_id})).await;
    wait_idle(&world.engine).await;
    drop(queued);
    tokio::time::sleep(Duration::from_millis(100)).await;
    let usage = world.call("ai_api_usage", json!({"id":key_id})).await;
    assert!(usage[0]["rejected"].as_i64().unwrap() >= 1, "{usage}");
    assert!(usage[0]["errors"].as_i64().unwrap() >= 1, "{usage}");
}

#[tokio::test]
async fn per_key_limits_do_not_touch_other_keys() {
    let world = World::new(json!({"maxConcurrent":4,"queueMax":4})).await;
    let c = &world.client;
    let (_, limited) = world.key(json!({"name":"Rate","assistantIds":[world.assistant],"ratePerMinute":2})).await;
    assert_eq!(c.get("/v1/assistants", Some(&limited)).await.status, 200);
    assert_eq!(c.get("/v1/assistants", Some(&limited)).await.status, 200);
    let reply = c.get("/v1/assistants", Some(&limited)).await;
    assert_eq!((reply.status, reply.code().as_str()), (429, "rate_limited"));
    assert!(reply.head.contains("retry-after:"), "{}", reply.head);
    let (_, other) = world.support_key().await;
    assert_eq!(c.get("/v1/assistants", Some(&other)).await.status, 200);

    let (_, busy) = world.key(json!({"name":"One","assistantIds":[world.assistant],"maxConcurrent":1})).await;
    let conversation = world.conversation(&busy).await;
    let messages = format!("/v1/conversations/{conversation}/messages");
    let (_open, _) = c.open_stream(&messages, &busy, json!({"content":"SLOW","stream":true}), "event: delta").await;
    let reply = c.post(&messages, Some(&busy), json!({"content":"second"})).await;
    assert_eq!((reply.status, reply.code().as_str()), (429, "key_busy"), "{}", reply.body);
    assert_eq!(c.get("/v1/assistants", Some(&other)).await.status, 200);
}

#[tokio::test]
async fn listener_lifecycle_stays_local() {
    let world = World::new(json!({})).await;
    let c = &world.client;
    let port = c.port;
    assert!(TcpListener::bind((Ipv4Addr::LOCALHOST, port)).is_err());
    assert_eq!(c.get("/healthz", None).await.json()["status"], "ok");
    assert_eq!(c.get("/readyz", None).await.json(), json!({"status":"ready"}));

    // Wildcard, LAN and bad configurations are not expressible or are refused.
    for bad in [
        json!({"enabled":true,"port":port,"corsOrigins":[],"bindAddress":"0.0.0.0"}),
        json!({"enabled":true,"port":80,"corsOrigins":[]}),
        json!({"enabled":true,"port":port,"corsOrigins":["*"]}),
        json!({"enabled":true,"port":port,"corsOrigins":["https://app.example/path"]}),
    ] {
        assert_eq!(world.code("ai_gateway_configure", bad).await, "invalid_input");
    }

    // An occupied port is reported, and the engine carries on.
    let occupied = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let taken = occupied.local_addr().unwrap().port();
    let status = world.call("ai_gateway_configure", json!({"enabled":true,"port":taken,"corsOrigins":[]})).await;
    assert_eq!(status["state"], "failed");
    assert_eq!(status["error"]["code"], "port_in_use");
    assert!(world.call("ai_status", json!({})).await["enabled"] == true);
    drop(occupied);

    // Back on the original port, then AI off stops it and its running work.
    let status = world.call("ai_gateway_configure", json!({"enabled":true,"port":port,"corsOrigins":[]})).await;
    assert_eq!(status["state"], "running");
    let (_, key) = world.support_key().await;
    let conversation = world.conversation(&key).await;
    let (mut open, _) = c.open_stream(&format!("/v1/conversations/{conversation}/messages"), &key, json!({"content":"SLOW","stream":true}), "event: delta").await;

    // Saving settings while AI stays on does not interrupt it.
    let mut settings = world.call("ai_settings_get", json!({})).await;
    world.call("ai_settings_set", settings.clone()).await;
    assert_eq!(world.call("ai_gateway_status", json!({})).await["activeRequests"], 1);

    settings["enabled"] = json!(false);
    world.call("ai_settings_set", settings.clone()).await;
    let mut rest = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(10), open.read_to_end(&mut rest)).await.unwrap();
    assert!(tokio::net::TcpStream::connect((Ipv4Addr::LOCALHOST, port)).await.is_err());

    // Turning AI back on restores the saved listener.
    settings["enabled"] = json!(true);
    world.call("ai_settings_set", settings).await;
    assert_eq!(world.call("ai_gateway_status", json!({})).await["state"], "running");
    assert_eq!(c.get("/healthz", None).await.status, 200);
}

/// Runs the published examples for real against this gateway. The runtime is the fake one.
#[tokio::test(flavor = "multi_thread")]
async fn sample_backend_and_python_client() {
    use std::process::{Command, Stdio};
    let world = World::new(json!({"requestTimeoutSec":30})).await;
    let c = &world.client;
    let (key_id, key) = world.key(json!({"name":"Backend","assistantIds":[world.assistant],"ratePerMinute":14})).await;
    let examples = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/ai-gateway");
    let gateway = format!("http://127.0.0.1:{}", c.port);
    let start = |key: &str, timeout: &str| {
        Command::new("node")
            .arg(examples.join("support-backend.mjs"))
            .env("HOSTIFY_API_KEY", key)
            .env("HOSTIFY_ASSISTANT_ID", &world.assistant)
            .env("HOSTIFY_URL", &gateway)
            .env("HOSTIFY_TIMEOUT_MS", timeout)
            .env("PORT", "0")
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("node is needed for this test")
    };
    let port_of = |child: &mut std::process::Child| {
        let mut out = std::io::BufReader::new(child.stdout.take().unwrap());
        let mut line = String::new();
        std::io::BufRead::read_line(&mut out, &mut line).unwrap();
        line.trim().trim_start_matches("listening ").parse::<u16>().unwrap()
    };
    let ask = |port: u16, customer: &str, message: &str| {
        let body = json!({"message":message}).to_string();
        let text = format!("POST /support/{customer}/messages HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        async move { Client { port }.raw(text).await }
    };
    let get = |port: u16, path: &str| {
        let text = format!("GET {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n");
        async move { Client { port }.raw(text).await }
    };
    let mut backend = start(&key, "20000");
    let port = port_of(&mut backend);

    // Separate customers get separate conversations, and each keeps its own.
    let first = ask(port, "alice", "\u{645}\u{631}\u{62d}\u{628}\u{627}").await;
    assert_eq!(first.status, 200, "{}", first.body);
    assert_eq!(first.json()["reply"], ARABIC_REPLY);
    assert_eq!(ask(port, "alice", "hello again").await.status, 200);
    assert_eq!(ask(port, "bob", "hello").await.status, 200);
    let usage = world.call("ai_api_usage", json!({"id":key_id})).await;
    assert!(usage[0]["requests"].as_i64().unwrap() >= 3, "{usage}");

    // Handoff is returned as data and queued by the backend. Hostify notifies nobody.
    let handoff = ask(port, "carol", "HANDOFF please").await.json();
    assert_eq!((handoff["kind"].as_str(), handoff["waitingForPerson"].as_bool()), (Some("handoff"), Some(true)), "{handoff}");
    let queue = get(port, "/handoffs").await.json();
    assert_eq!(queue[0]["customerId"], "carol");
    assert_eq!(queue[0]["reason"], "refund");

    // A runtime failure is told plainly, with no internal text.
    let failed = ask(port, "alice", "BOOM").await;
    assert_eq!((failed.status, failed.json()["status"].as_str()), (503, Some("unavailable")), "{}", failed.body);
    assert!(!failed.body.contains("secret"));

    // The browser page holds no credential.
    let page = get(port, "/").await;
    assert!(page.status == 200 && !page.body.contains(&key) && !page.body.contains("Bearer") && !page.body.contains("HOSTIFY"));

    // Overload: this key's rate runs out and the customer is asked to retry.
    let mut busy = None;
    for _ in 0..20 {
        let reply = ask(port, "alice", "again").await;
        if reply.status != 200 {
            busy = Some(reply);
            break;
        }
    }
    let busy = busy.expect("the key's rate limit should be reached");
    assert_eq!((busy.status, busy.json()["status"].as_str()), (503, Some("busy")), "{}", busy.body);
    assert!(busy.json()["retryAfter"].as_u64().unwrap() >= 1);
    backend.kill().unwrap();
    let mut logged = String::new();
    backend.stderr.take().unwrap().read_to_string(&mut logged).unwrap();
    assert!(!logged.contains(&key), "{logged}");
    assert!(logged.contains("model_load_failed"), "the operator can see why: {logged}");

    // A slow reply is cut off by the backend's own timeout, which also frees the gateway.
    let (_, key) = world.key(json!({"name":"Slow","assistantIds":[world.assistant]})).await;
    let mut backend = start(&key, "700");
    let port = port_of(&mut backend);
    let late = ask(port, "dana", "SLOW").await;
    assert_eq!((late.status, late.json()["status"].as_str()), (504, Some("timeout")), "{}", late.body);
    wait_idle(&world.engine).await;
    backend.kill().unwrap();

    // The Python client streams Arabic and reports the result.
    let python = std::env::var("HOSTIFY_TEST_PYTHON").unwrap_or_else(|_| "python".into());
    let run = Command::new(&python)
        .arg(examples.join("client.py"))
        .arg("hello")
        .env("HOSTIFY_API_KEY", &key)
        .env("HOSTIFY_ASSISTANT_ID", &world.assistant)
        .env("HOSTIFY_URL", &gateway)
        .output()
        .expect("python is needed for this test");
    let out = String::from_utf8(run.stdout).unwrap();
    assert!(run.status.success(), "{out} {}", String::from_utf8_lossy(&run.stderr));
    assert!(out.contains(ARABIC_REPLY) && out.contains("kind: answer"), "{out}");
    assert!(!out.contains(&key));
    let refused = Command::new(&python)
        .arg(examples.join("client.py"))
        .env("HOSTIFY_API_KEY", "wrong")
        .env("HOSTIFY_ASSISTANT_ID", &world.assistant)
        .env("HOSTIFY_URL", &gateway)
        .output()
        .unwrap();
    assert!(!refused.status.success());
    assert!(String::from_utf8_lossy(&refused.stderr).contains("invalid_api_key"));
}
