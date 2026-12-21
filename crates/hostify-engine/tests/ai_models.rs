#![cfg(windows)]
//! Dispatch tests against a fake Ollama only; no real runtime or model is used.
use async_trait::async_trait;
use hostify_ai::model_source::SourceUrl;
use hostify_core::deploy::SiteRuntime;
use hostify_engine::state::{Engine, Store};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    io::{Read, Write},
    net::TcpListener,
    sync::{Arc, Mutex},
    time::Duration,
};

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

type Seen = Arc<Mutex<Vec<(String, Vec<u8>)>>>;
fn server(reject_blob: bool) -> (String, Seen) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let seen: Seen = Arc::new(Mutex::new(Vec::new()));
    let record = seen.clone();
    std::thread::spawn(move || {
        for socket in listener.incoming().flatten() {
            let record = record.clone();
            std::thread::spawn(move || {
                let mut socket = socket;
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
                let length = head
                    .lines()
                    .find_map(|l| {
                        let (k, v) = l.split_once(':')?;
                        k.eq_ignore_ascii_case("content-length")
                            .then(|| v.trim().parse::<usize>().unwrap())
                    })
                    .unwrap_or(0);
                while bytes.len() < end + length {
                    let Ok(n) = socket.read(&mut buf) else { return };
                    if n == 0 {
                        break;
                    }
                    bytes.extend_from_slice(&buf[..n]);
                }
                let path = head.split_whitespace().nth(1).unwrap_or("").to_owned();
                let body = if head
                    .lines()
                    .any(|line| line.eq_ignore_ascii_case("transfer-encoding: chunked"))
                {
                    // The runtime streams model files as chunked HTTP; consume the complete body
                    // before responding so Windows does not reset the connection mid-upload.
                    let mut pos = end;
                    let mut decoded = Vec::new();
                    loop {
                        let line_end = loop {
                            if let Some(offset) = bytes[pos..].windows(2).position(|w| w == b"\r\n")
                            {
                                break pos + offset;
                            }
                            let Ok(n) = socket.read(&mut buf) else { return };
                            if n == 0 {
                                return;
                            }
                            bytes.extend_from_slice(&buf[..n]);
                        };
                        let Ok(size) = usize::from_str_radix(
                            std::str::from_utf8(&bytes[pos..line_end]).unwrap_or(""),
                            16,
                        ) else {
                            return;
                        };
                        pos = line_end + 2;
                        while bytes.len() < pos + size + 2 {
                            let Ok(n) = socket.read(&mut buf) else { return };
                            if n == 0 {
                                return;
                            }
                            bytes.extend_from_slice(&buf[..n]);
                        }
                        if size == 0 {
                            break;
                        }
                        decoded.extend_from_slice(&bytes[pos..pos + size]);
                        pos += size + 2;
                    }
                    decoded
                } else {
                    bytes[end..].to_vec()
                };
                record.lock().unwrap().push((
                    format!("{} {path}", head.split_whitespace().next().unwrap_or("")),
                    body.clone(),
                ));
                let input: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
                if path == "/api/pull" {
                    let _ = socket.write_all(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n");
                    let progress = "{\"status\":\"pulling\",\"completed\":1,\"total\":10}\n";
                    let _ = write!(socket, "{:x}\r\n{}\r\n", progress.len(), progress);
                    let _ = socket.flush();
                    std::thread::sleep(Duration::from_millis(600));
                    let failure = "{\"error\":\"model not found\"}\n";
                    let _ = write!(socket, "{:x}\r\n{}\r\n0\r\n\r\n", failure.len(), failure);
                    return;
                }
                let (status, output) = if path.starts_with("/v2/") {
                    let size = if path.contains("/huge/") {
                        u64::MAX / 2
                    } else {
                        1024
                    };
                    ("200 OK", json!({"config":{"size":0},"layers":[{"size":size,"mediaType":"application/vnd.ollama.image.model"}]}).to_string())
                } else if path.starts_with("/api/models/owner/gated") {
                    (
                        "200 OK",
                        json!({"gated":true,"siblings":[{"rfilename":"model.gguf"}]}).to_string(),
                    )
                } else if path.starts_with("/api/models/owner/no-gguf") {
                    (
                        "200 OK",
                        json!({"gated":false,"siblings":[{"rfilename":"weights.bin"}]}).to_string(),
                    )
                } else if path.starts_with("/api/models/owner/unknown") {
                    (
                        "200 OK",
                        json!({"siblings":[{"rfilename":"model.gguf"}]}).to_string(),
                    )
                } else if path.starts_with("/api/models?") {
                    ("503 Service Unavailable", "{}".into())
                } else if path == "/api/tags" {
                    ("200 OK", json!({"models":[{"name":"test","digest":"abc"},{"name":"embed-only"},{"name":"bad"}]}).to_string())
                } else if path == "/api/ps" {
                    ("200 OK", json!({"models":[]}).to_string())
                } else if path == "/api/show" {
                    ("200 OK", json!({"capabilities":if input["model"] == "embed-only" { vec!["embedding"] } else { vec!["completion"] },"model_info":{"x.context_length":4096}}).to_string())
                } else if path.starts_with("/api/blobs/") && head.starts_with("HEAD ") {
                    ("404 Not Found", "".into())
                } else if path.starts_with("/api/blobs/") {
                    if reject_blob {
                        ("400 Bad Request", "{}".into())
                    } else {
                        ("201 Created", "{}".into())
                    }
                } else if path == "/api/create" {
                    ("200 OK", "{\"status\":\"success\"}\n".into())
                } else if path == "/api/chat" && input["model"] == "bad" {
                    ("500 Internal Server Error", "{}".into())
                } else if path == "/api/chat" {
                    (
                        "200 OK",
                        "{\"message\":{\"content\":\"hello\"},\"done\":true}\n".into(),
                    )
                } else {
                    ("404 Not Found", "{}".into())
                };
                let _ = write!(
                    socket,
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{output}",
                    output.len()
                );
            });
        }
    });
    (url, seen)
}
struct World {
    engine: Arc<Engine>,
    events: tokio::sync::broadcast::Receiver<Value>,
    seen: Seen,
    dir: tempfile::TempDir,
}
impl World {
    async fn new(reject_blob: bool) -> Self {
        let (url, seen) = server(reject_blob);
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path().join("data")).unwrap();
        let engine = Engine::new(store.clone(), Arc::new(Fake), false);
        let events = store.events.subscribe();
        let source = SourceUrl::parse(&url).unwrap();
        engine.ai().set_source_bases(source.clone(), source);
        let mut settings = engine.dispatch("ai_settings_get", json!({})).await.unwrap();
        settings["baseUrl"] = json!(url);
        engine.dispatch("ai_settings_set", settings).await.unwrap();
        Self {
            engine,
            events,
            seen,
            dir,
        }
    }
    async fn terminal(&mut self, id: &str) -> Value {
        loop {
            let event = tokio::time::timeout(Duration::from_secs(10), self.events.recv())
                .await
                .unwrap()
                .unwrap();
            let p = &event["payload"];
            if p["opId"] == id
                && ["done", "failed", "cancelled"].contains(&p["state"].as_str().unwrap_or(""))
            {
                return p.clone();
            }
        }
    }
}
fn code(err: anyhow::Error) -> Value {
    serde_json::from_str::<Value>(&err.to_string()).unwrap()["code"].clone()
}

#[tokio::test]
async fn malicious_pull_names_never_reach_runtime() {
    let w = World::new(false).await;
    for name in [
        "http://evil/x",
        "../x",
        "evil.example:5000/x",
        "a b",
        "a\\b",
    ] {
        assert_eq!(
            code(
                w.engine
                    .dispatch("ai_model_pull", json!({"name":name}))
                    .await
                    .unwrap_err()
            ),
            "invalid_model_name"
        );
    }
    assert!(
        w.seen
            .lock()
            .unwrap()
            .iter()
            .all(|(p, _)| !p.contains("/api/pull"))
    );
}

#[tokio::test]
async fn import_validation_and_success() {
    let mut w = World::new(false).await;
    let good = w.dir.path().join("model.gguf");
    let bad = w.dir.path().join("bad.gguf");
    let wrong = w.dir.path().join("model.txt");
    let folder = w.dir.path().join("folder.gguf");
    std::fs::write(&good, b"GGUF fake model bytes").unwrap();
    std::fs::write(&bad, b"NOPE").unwrap();
    std::fs::write(&wrong, b"GGUF").unwrap();
    std::fs::create_dir(&folder).unwrap();
    for path in [&bad, &wrong, &folder, &w.dir.path().join("missing.gguf")] {
        assert!(
            w.engine
                .dispatch("ai_model_import", json!({"name":"newmodel","path":path}))
                .await
                .is_err()
        );
    }
    for name in ["test", "hf.co/owner/repo"] {
        assert!(
            w.engine
                .dispatch("ai_model_import", json!({"name":name,"path":good}))
                .await
                .is_err()
        );
    }
    let sent = w
        .engine
        .dispatch("ai_model_import", json!({"name":"newmodel","path":good}))
        .await
        .unwrap();
    let event = w.terminal(sent["opId"].as_str().unwrap()).await;
    assert_eq!(event["kind"], "import");
    assert_eq!(event["state"], "done", "{event}");
    let digest = format!("sha256:{:x}", Sha256::digest(b"GGUF fake model bytes"));
    let seen = w.seen.lock().unwrap();
    let blob = seen
        .iter()
        .position(|(p, _)| p == &format!("POST /api/blobs/{digest}"))
        .unwrap();
    let create = seen
        .iter()
        .position(|(p, _)| p == "POST /api/create")
        .unwrap();
    assert!(blob < create);
    let body: Value = serde_json::from_slice(&seen[create].1).unwrap();
    assert_eq!(body["model"], "newmodel");
    assert_eq!(body["files"]["model.gguf"], digest);
    assert_eq!(std::fs::read(good).unwrap(), b"GGUF fake model bytes");
}

#[tokio::test]
async fn import_rejected_blob_fails() {
    let mut w = World::new(true).await;
    let path = w.dir.path().join("model.gguf");
    std::fs::write(&path, b"GGUF bytes").unwrap();
    let sent = w
        .engine
        .dispatch("ai_model_import", json!({"name":"newmodel","path":path}))
        .await
        .unwrap();
    let event = w.terminal(sent["opId"].as_str().unwrap()).await;
    assert_eq!(event["kind"], "import");
    assert_eq!(event["state"], "failed");
}

#[tokio::test]
async fn capabilities_benchmark_and_embedding_publish() {
    let mut w = World::new(false).await;
    for (model, ok) in [("test", true), ("bad", false)] {
        let sent = w
            .engine
            .dispatch("ai_benchmark", json!({"model":model}))
            .await
            .unwrap();
        let event = w.terminal(sent["opId"].as_str().unwrap()).await;
        assert_eq!(event["state"], if ok { "done" } else { "failed" });
    }
    let models = w.engine.dispatch("ai_models", json!({})).await.unwrap();
    for (name, ok) in [("test", true), ("bad", false)] {
        let model = models["installed"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["name"] == name)
            .unwrap();
        assert_eq!(model["capabilities"]["declared"], json!(["completion"]));
        assert_eq!(model["capabilities"]["contextLength"], 4096);
        assert_eq!(model["capabilities"]["tested"]["chat"]["ok"], ok);
    }
    let assistant = w
        .engine
        .dispatch("ai_assistant_create", json!({"name":"Example"}))
        .await
        .unwrap();
    let mut draft = assistant["draft"].clone();
    draft["model"] = json!("embed-only");
    w.engine
        .dispatch(
            "ai_assistant_update_draft",
            json!({"id":assistant["id"],"draft":draft}),
        )
        .await
        .unwrap();
    let err = w
        .engine
        .dispatch("ai_assistant_publish", json!({"id":assistant["id"]}))
        .await
        .unwrap_err();
    assert_eq!(code(err), "model_incompatible");
}

#[tokio::test]
async fn evaluation_uses_selected_installed_model_and_records_digest() {
    let mut w = World::new(false).await;
    let assistant = w
        .engine
        .dispatch("ai_assistant_create", json!({"name":"Eval"}))
        .await
        .unwrap();
    let id = assistant["id"].clone();
    let mut draft = assistant["draft"].clone();
    draft["model"] = json!("test");
    w.engine
        .dispatch("ai_assistant_update_draft", json!({"id":id,"draft":draft}))
        .await
        .unwrap();
    w.engine
        .dispatch(
            "ai_eval_case_upsert",
            json!({"assistantId":id,"case":{"input":"hello","expect":{"kind":"answer"}}}),
        )
        .await
        .unwrap();
    let err = w
        .engine
        .dispatch(
            "ai_eval_run",
            json!({"assistantId":id,"target":"draft","model":"missing"}),
        )
        .await
        .unwrap_err();
    assert_eq!(code(err), "model_missing");
    let run = w
        .engine
        .dispatch(
            "ai_eval_run",
            json!({"assistantId":id,"target":"draft","model":"test"}),
        )
        .await
        .unwrap();
    loop {
        let event = tokio::time::timeout(Duration::from_secs(10), w.events.recv())
            .await
            .unwrap()
            .unwrap();
        if event["event"] == "ai_eval"
            && event["payload"]["opId"] == run["opId"]
            && event["payload"]["done"] == true
        {
            assert_eq!(event["payload"]["status"], "complete");
            break;
        }
    }
    let runs = w
        .engine
        .dispatch("ai_eval_runs", json!({"assistantId":id}))
        .await
        .unwrap();
    let saved = runs
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == run["opId"])
        .unwrap();
    assert_eq!(saved["model"], "test");
    assert_eq!(saved["modelDigest"], "abc");
    assert!(
        w.seen
            .lock()
            .unwrap()
            .iter()
            .any(|(p, b)| p == "POST /api/chat"
                && serde_json::from_slice::<Value>(b).unwrap_or(Value::Null)["model"] == "test")
    );
}

#[tokio::test]
async fn pull_cancel_and_runtime_failure() {
    let mut w = World::new(false).await;
    let catalog = hostify_ai::catalog::catalog().unwrap();
    let name = catalog[0]["id"].as_str().unwrap();
    for cancel in [true, false] {
        let sent = w
            .engine
            .dispatch("ai_model_pull", json!({"name":name}))
            .await
            .unwrap();
        let id = sent["opId"].as_str().unwrap();
        loop {
            let event = tokio::time::timeout(Duration::from_secs(10), w.events.recv())
                .await
                .unwrap()
                .unwrap();
            if event["payload"]["opId"] == id && event["payload"]["state"] == "running" {
                break;
            }
        }
        if cancel {
            assert_eq!(
                w.engine
                    .dispatch("ai_op_cancel", json!({"opId":id}))
                    .await
                    .unwrap()["cancelled"],
                true
            );
        }
        let event = w.terminal(id).await;
        assert_eq!(event["state"], if cancel { "cancelled" } else { "failed" });
        if !cancel {
            assert!(event["error"]["code"].is_string());
        }
    }
}

#[tokio::test]
async fn local_sources_validate_pulls_and_report_facts() {
    let mut w = World::new(false).await;
    let inspect = w
        .engine
        .dispatch("ai_model_inspect", json!({"name":"custom:small"}))
        .await
        .unwrap();
    assert!(inspect["destination"].is_string() || inspect["destination"].is_null());
    assert!(inspect["diskFreeBytes"].is_u64() || inspect["diskFreeBytes"].is_null());
    assert!(inspect["estRamBytes"].is_u64(), "{inspect}");
    assert!(inspect["compatibility"]["verdict"].is_string());
    assert!(inspect["compatibility"]["reasons"].is_array());
    assert_eq!(inspect["architecture"], Value::Null);
    assert_eq!(inspect["quantization"], Value::Null);
    assert_eq!(inspect["license"], Value::Null);
    let unknown = w
        .engine
        .dispatch("ai_model_inspect", json!({"name":"hf.co/owner/unknown"}))
        .await
        .unwrap();
    for field in [
        "downloadBytes",
        "estRamBytes",
        "architecture",
        "quantization",
        "license",
        "gated",
        "revision",
    ] {
        assert_eq!(unknown[field], Value::Null, "{field}: {unknown}");
    }
    assert!(unknown["compatibility"].is_object());
    let pull_count = || {
        w.seen
            .lock()
            .unwrap()
            .iter()
            .filter(|(p, _)| p == "POST /api/pull")
            .count()
    };
    assert_eq!(pull_count(), 0);
    if inspect["diskFreeBytes"].is_u64() {
        let err = w
            .engine
            .dispatch("ai_model_pull", json!({"name":"huge:latest"}))
            .await
            .unwrap_err();
        assert_eq!(code(err), "insufficient_disk");
    }
    for name in ["hf.co/owner/gated", "hf.co/owner/no-gguf"] {
        let err = w
            .engine
            .dispatch("ai_model_pull", json!({"name":name}))
            .await
            .unwrap_err();
        assert_eq!(code(err), "invalid_model_name");
    }
    assert_eq!(pull_count(), 0);
    let sent = w
        .engine
        .dispatch("ai_model_pull", json!({"name":"custom:small"}))
        .await
        .unwrap();
    let _event = w.terminal(sent["opId"].as_str().unwrap()).await;
    let seen = w.seen.lock().unwrap();
    let body = &seen
        .iter()
        .find(|(path, _)| path == "POST /api/pull")
        .unwrap()
        .1;
    assert_eq!(
        serde_json::from_slice::<Value>(body).unwrap()["model"],
        "custom:small"
    );
}

#[tokio::test]
async fn search_outage_keeps_catalog_and_errors_without_hits() {
    let w = World::new(false).await;
    let catalog = hostify_ai::catalog::catalog().unwrap();
    let id = catalog[0]["id"].as_str().unwrap();
    let hits = w
        .engine
        .dispatch("ai_model_search", json!({"query":id}))
        .await
        .unwrap();
    assert!(
        hits.as_array()
            .unwrap()
            .iter()
            .any(|item| item["name"] == id)
    );
    let err = w
        .engine
        .dispatch(
            "ai_model_search",
            json!({"query":"no-such-catalog-model-xyz"}),
        )
        .await
        .unwrap_err();
    assert_eq!(code(err), "source_unavailable");
}

#[tokio::test]
async fn evaluation_saved_knowledge_passages_have_empty_excerpts() {
    let mut w = World::new(false).await;
    let path = w.dir.path().join("policy.md");
    std::fs::write(
        &path,
        "# Returns\n\nNorthwind accepts refund requests within 14 days of delivery.\n",
    )
    .unwrap();
    let imported = w
        .engine
        .dispatch("ai_knowledge_import", json!({"path":path}))
        .await
        .unwrap();
    loop {
        let e = tokio::time::timeout(Duration::from_secs(30), w.events.recv())
            .await
            .unwrap()
            .unwrap();
        if e["event"] == "ai_knowledge" && e["payload"]["opId"] == imported["opId"] {
            let phase = e["payload"]["phase"].as_str().unwrap_or("");
            assert_ne!(phase, "failed", "{e}");
            if phase == "ready" {
                break;
            }
        }
    }
    let assistant = w
        .engine
        .dispatch(
            "ai_assistant_create",
            json!({"name":"Knowledge evaluation"}),
        )
        .await
        .unwrap();
    let id = assistant["id"].clone();
    let mut draft = assistant["draft"].clone();
    draft["model"] = json!("test");
    draft["knowledgeSourceIds"] = json!([imported["sourceId"]]);
    draft["grounding"] = json!("sources_only");
    w.engine
        .dispatch("ai_assistant_update_draft", json!({"id":id,"draft":draft}))
        .await
        .unwrap();
    w.engine.dispatch("ai_eval_case_upsert", json!({"assistantId":id,"case":{"input":"what is the refund window","expect":{"kind":"answer"}}})).await.unwrap();
    let run = w
        .engine
        .dispatch(
            "ai_eval_run",
            json!({"assistantId":id,"target":"draft","model":"test"}),
        )
        .await
        .unwrap();
    let final_event = loop {
        let e = tokio::time::timeout(Duration::from_secs(15), w.events.recv())
            .await
            .unwrap()
            .unwrap();
        if e["event"] == "ai_eval"
            && e["payload"]["opId"] == run["opId"]
            && e["payload"]["done"] == true
        {
            break e["payload"].clone();
        }
    };
    assert_eq!(final_event["status"], "complete", "{final_event}");
    let live = final_event["results"][0]["retrieval"]["passages"]
        .as_array()
        .unwrap();
    assert!(!live.is_empty(), "retrieval must contain passages");
    assert!(
        live.iter()
            .any(|p| p["excerpt"].as_str().is_some_and(|s| !s.is_empty()))
    );
    let runs = w
        .engine
        .dispatch("ai_eval_runs", json!({"assistantId":id}))
        .await
        .unwrap();
    let saved = runs
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == run["opId"])
        .unwrap();
    let passages = saved["results"][0]["retrieval"]["passages"]
        .as_array()
        .unwrap();
    assert_eq!(passages.len(), live.len());
    assert!(passages.iter().all(|p| p["excerpt"] == ""), "{saved}");
}
