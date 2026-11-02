#![cfg(windows)]
use async_trait::async_trait;
use hostify_core::deploy::SiteRuntime;
use hostify_engine::{
    pipe,
    state::{Engine, Store},
};
use serde_json::{Value, json};
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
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
async fn call(
    pipe: &mut BufReader<tokio::net::windows::named_pipe::NamedPipeClient>,
    id: u64,
    method: &str,
    params: Value,
) -> Value {
    let mut bytes = serde_json::to_vec(&json!({"id":id,"method":method,"params":params})).unwrap();
    bytes.push(b'\n');
    pipe.get_mut().write_all(&bytes).await.unwrap();
    let mut line = String::new();
    tokio::time::timeout(
        std::time::Duration::from_secs(15),
        pipe.read_line(&mut line),
    )
    .await
    .unwrap()
    .unwrap();
    let response: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(response["id"], id);
    response
}
#[tokio::test]
async fn ai_pipe_round_trip() {
    let dir = tempfile::tempdir().unwrap();
    let engine = Engine::new(
        Store::open(dir.path().join("data")).unwrap(),
        Arc::new(Fake),
        false,
    );
    let name = format!(r"\\.\pipe\hostify-ai-test-{}", uuid::Uuid::new_v4());
    let (tx, rx) = tokio::sync::watch::channel(false);
    let server = tokio::spawn(pipe::serve(name.clone(), engine, rx));
    let client = loop {
        if let Ok(c) = tokio::net::windows::named_pipe::ClientOptions::new().open(&name) {
            break c;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    };
    let mut client = BufReader::new(client);
    let mut settings = call(&mut client, 1, "ai_settings_get", json!({})).await["result"].clone();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    settings["baseUrl"] = json!(format!("http://127.0.0.1:{port}"));
    assert_eq!(
        call(&mut client, 2, "ai_settings_set", settings.clone()).await["result"],
        settings
    );
    assert_eq!(
        call(&mut client, 3, "ai_settings_get", json!({})).await["result"],
        settings
    );
    assert_eq!(
        call(&mut client, 4, "ai_status", json!({})).await["result"]["runtime"]["reachable"],
        false
    );
    let rejected = call(
        &mut client,
        40,
        "ai_model_delete",
        json!({"name":"model", "confirmName":"other"}),
    )
    .await;
    let rejected_error: Value = serde_json::from_str(rejected["error"].as_str().unwrap()).unwrap();
    assert_eq!(rejected_error["code"], "invalid_input");
    let created = call(
        &mut client,
        5,
        "ai_conversation_create",
        json!({"title":"First"}),
    )
    .await["result"]
        .clone();
    let id = created["id"].as_str().unwrap();
    assert_eq!(
        call(
            &mut client,
            6,
            "ai_conversation_rename",
            json!({"id":id,"title":"Renamed"})
        )
        .await["result"]["ok"],
        true
    );
    assert_eq!(
        call(&mut client, 7, "ai_conversations", json!({})).await["result"][0]["title"],
        "Renamed"
    );
    assert_eq!(
        call(&mut client, 8, "ai_conversation_delete", json!({"id":id})).await["result"]["ok"],
        true
    );
    assert_eq!(
        call(&mut client, 9, "ai_conversations", json!({})).await["result"],
        json!([])
    );
    settings["enabled"] = json!(false);
    call(&mut client, 10, "ai_settings_set", settings).await;
    for (n, method, code) in [
        (11, "ai_conversations", "disabled"),
        (12, "ai_unknown", "not_found"),
    ] {
        let response = call(&mut client, n, method, json!({})).await;
        let err: Value = serde_json::from_str(response["error"].as_str().unwrap()).unwrap();
        assert_eq!(err["code"], code);
    }
    assert_eq!(
        call(&mut client, 13, "ping", json!({})).await["result"],
        "pong"
    );
    tx.send(true).unwrap();
    server.await.unwrap().unwrap();
}

// fake_ollama: local streaming HTTP double, never a real model/runtime.
fn fake_ollama() -> String {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        let mut request = [0; 4096];
        let _ = socket.read(&mut request);
        let _ = socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: application/x-ndjson\r\nTransfer-Encoding: chunked\r\n\r\n");
        for body in [
            "{\"message\":{\"content\":\"hello\"}}\n",
            "{\"message\":{\"content\":\" world\"}}\n",
            "{\"done\":true,\"eval_count\":2}\n",
        ] {
            let _ = write!(socket, "{:x}\r\n{}\r\n", body.len(), body);
            let _ = socket.flush();
            std::thread::sleep(std::time::Duration::from_millis(250));
        }
        let _ = socket.write_all(b"0\r\n\r\n");
    });
    url
}

#[tokio::test]
async fn fake_ollama_chat_stream_stop_offline_and_ping() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path().join("data")).unwrap();
    let engine = Engine::new(store.clone(), Arc::new(Fake), false);
    let mut events = store.events.subscribe();
    let mut settings = engine.dispatch("ai_settings_get", json!({})).await.unwrap();
    settings["baseUrl"] = json!(fake_ollama());
    settings["defaultModel"] = json!("test");
    settings["maxConcurrent"] = json!(1);
    settings["queueMax"] = json!(0);
    engine
        .dispatch("ai_settings_set", settings.clone())
        .await
        .unwrap();
    let conversation = engine
        .dispatch("ai_conversation_create", json!({}))
        .await
        .unwrap();
    let cid = conversation["id"].as_str().unwrap();
    let sent = engine
        .dispatch("ai_chat_send", json!({"conversationId":cid,"content":"hi"}))
        .await
        .unwrap();
    let mut output = String::new();
    loop {
        let event = tokio::time::timeout(std::time::Duration::from_secs(5), events.recv())
            .await
            .unwrap()
            .unwrap();
        if event["event"] != "ai_chat" {
            continue;
        }
        let payload = &event["payload"];
        if let Some(delta) = payload["delta"].as_str() {
            output.push_str(delta);
        }
        if payload["done"] == true {
            assert_eq!(payload["status"], "complete");
            break;
        }
    }
    assert_eq!(output, "hello world");
    let detail = engine
        .dispatch("ai_conversation", json!({"id":cid}))
        .await
        .unwrap();
    assert_eq!(detail["messages"][1]["content"], output);
    assert_eq!(detail["messages"][1]["id"], sent["assistantMessageId"]);
    settings["baseUrl"] = json!(fake_ollama());
    engine
        .dispatch("ai_settings_set", settings.clone())
        .await
        .unwrap();
    let sent = engine
        .dispatch(
            "ai_chat_send",
            json!({"conversationId":cid,"content":"again"}),
        )
        .await
        .unwrap();
    loop {
        let event = tokio::time::timeout(std::time::Duration::from_secs(5), events.recv())
            .await
            .unwrap()
            .unwrap();
        if event["payload"]["delta"].is_string() {
            break;
        }
    }
    let rejected = engine
        .dispatch(
            "ai_chat_send",
            json!({"conversationId":cid,"content":"queued"}),
        )
        .await
        .unwrap_err();
    let rejected: Value = serde_json::from_str(&rejected.to_string()).unwrap();
    assert_eq!(rejected["code"], "queue_full");
    assert_eq!(
        tokio::time::timeout(
            std::time::Duration::from_secs(1),
            engine.dispatch("ping", json!({}))
        )
        .await
        .unwrap()
        .unwrap(),
        "pong"
    );
    assert_eq!(
        engine
            .dispatch("ai_chat_stop", json!({"opId":sent["opId"]}))
            .await
            .unwrap()["stopped"],
        true
    );
    loop {
        let event = tokio::time::timeout(std::time::Duration::from_secs(5), events.recv())
            .await
            .unwrap()
            .unwrap();
        if event["payload"]["done"] == true {
            assert_eq!(event["payload"]["status"], "stopped");
            break;
        }
    }
    let detail = engine
        .dispatch("ai_conversation", json!({"id":cid}))
        .await
        .unwrap();
    assert_eq!(detail["messages"][3]["status"], "stopped");
    assert_eq!(detail["messages"][3]["content"], "hello");
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    settings["baseUrl"] = json!(format!("http://{}", listener.local_addr().unwrap()));
    drop(listener);
    engine.dispatch("ai_settings_set", settings).await.unwrap();
    engine
        .dispatch(
            "ai_chat_send",
            json!({"conversationId":cid,"content":"offline"}),
        )
        .await
        .unwrap();
    loop {
        let event = tokio::time::timeout(std::time::Duration::from_secs(5), events.recv())
            .await
            .unwrap()
            .unwrap();
        if event["payload"]["done"] == true {
            assert_eq!(event["payload"]["status"], "failed");
            assert_eq!(event["payload"]["error"]["code"], "runtime_offline");
            break;
        }
    }
}

// fake_ollama: controllable local pull stream with real and malformed progress values.
fn fake_ollama_pull() -> String {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        let mut request = [0; 4096];
        let n = socket.read(&mut request).unwrap();
        assert!(String::from_utf8_lossy(&request[..n]).starts_with("POST /api/pull "));
        let _ = socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: application/x-ndjson\r\nTransfer-Encoding: chunked\r\n\r\n");
        for body in [
            "{\"status\":\"downloading\",\"completed\":12,\"total\":100}\n",
            "{\"status\":\"success\",\"completed\":\"bad\"}\n",
        ] {
            let _ = write!(socket, "{:x}\r\n{}\r\n", body.len(), body);
            let _ = socket.flush();
            std::thread::sleep(std::time::Duration::from_millis(300));
        }
        let _ = socket.write_all(b"0\r\n\r\n");
    });
    url
}

#[tokio::test]
async fn fake_ollama_pull_progress_done_and_cancel() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path().join("data")).unwrap();
    let engine = Engine::new(store.clone(), Arc::new(Fake), false);
    let mut events = store.events.subscribe();
    let model = hostify_ai::catalog::catalog().unwrap()[0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let invalid = engine
        .dispatch("ai_model_pull", json!({"name":"http://evil.example/x"}))
        .await
        .unwrap_err();
    assert_eq!(
        serde_json::from_str::<Value>(&invalid.to_string()).unwrap()["code"],
        "invalid_model_name"
    );
    let mut settings = engine.dispatch("ai_settings_get", json!({})).await.unwrap();
    for cancel in [false, true] {
        settings["baseUrl"] = json!(fake_ollama_pull());
        engine
            .dispatch("ai_settings_set", settings.clone())
            .await
            .unwrap();
        let sent = engine
            .dispatch("ai_model_pull", json!({"name":model}))
            .await
            .unwrap();
        let id = sent["opId"].as_str().unwrap();
        let progress = tokio::time::timeout(std::time::Duration::from_secs(5), events.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(progress["event"], "ai_op");
        assert_eq!(progress["payload"]["opId"], id);
        assert_eq!(progress["payload"]["completedBytes"], 12);
        assert_eq!(progress["payload"]["totalBytes"], 100);
        if cancel {
            assert_eq!(
                engine
                    .dispatch("ai_op_cancel", json!({"opId":id}))
                    .await
                    .unwrap()["cancelled"],
                true
            );
        }
        let state = loop {
            let event = tokio::time::timeout(std::time::Duration::from_secs(5), events.recv())
                .await
                .unwrap()
                .unwrap();
            let payload = &event["payload"];
            if payload["state"] == "running" {
                assert!(
                    payload.get("completedBytes").is_none()
                        || payload["completedBytes"].is_number()
                );
            } else {
                break payload["state"].as_str().unwrap().to_owned();
            }
        };
        assert_eq!(state, if cancel { "cancelled" } else { "done" });
        let db = hostify_ai::AiDatabase::open_existing(&store.root).unwrap();
        assert_eq!(
            db.operation_state("owner", id).unwrap().as_deref(),
            Some(state.as_str())
        );
    }
}

#[tokio::test]
async fn fake_ollama_benchmark_reports_only_runtime_metrics() {
    use std::io::{Read, Write};
    for with_metrics in [true, false] {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            let mut request = [0; 8192];
            let n = socket.read(&mut request).unwrap();
            assert!(String::from_utf8_lossy(&request[..n]).starts_with("POST /api/chat "));
            let body = if with_metrics {
                "{\"done\":true,\"prompt_eval_count\":7,\"eval_count\":12,\"eval_duration\":2000000000}\n"
            } else {
                "{\"done\":true}\n"
            };
            write!(
                socket,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{}",
                body.len(),
                body
            )
            .unwrap();
        });
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path().join("data")).unwrap();
        let engine = Engine::new(store.clone(), Arc::new(Fake), false);
        let mut events = store.events.subscribe();
        let mut settings = engine.dispatch("ai_settings_get", json!({})).await.unwrap();
        settings["baseUrl"] = json!(url);
        engine.dispatch("ai_settings_set", settings).await.unwrap();
        let op = engine
            .dispatch("ai_benchmark", json!({"model":"test"}))
            .await
            .unwrap();
        let event = tokio::time::timeout(std::time::Duration::from_secs(5), events.recv())
            .await
            .unwrap()
            .unwrap();
        let payload = &event["payload"];
        assert_eq!(event["event"], "ai_op");
        assert_eq!(payload["opId"], op["opId"]);
        assert_eq!(payload["kind"], "benchmark");
        assert_eq!(payload["state"], "done");
        if with_metrics {
            assert_eq!(payload["promptTokens"], 7);
            assert_eq!(payload["outputTokens"], 12);
            assert_eq!(payload["tokensPerSecond"], 6.0);
        } else {
            for key in ["promptTokens", "outputTokens", "tokensPerSecond"] {
                assert!(payload.get(key).is_none());
            }
        }
        assert_eq!(
            engine
                .dispatch("ai_conversations", json!({}))
                .await
                .unwrap(),
            json!([])
        );
    }
}

struct Probe;
impl hostify_core::components::ProbeRunner for Probe {
    fn version(&self, _: &std::path::Path, _: &str) -> Result<String, String> {
        Ok("test caddy".into())
    }
}
#[tokio::test]
async fn fake_ollama_failures_do_not_block_running_site() {
    use std::io::{Read, Write};
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("source");
    std::fs::create_dir(&source).unwrap();
    std::fs::write(source.join("index.html"), "hello").unwrap();
    let store = Store::open_with_probe(dir.path().join("data"), Arc::new(Probe)).unwrap();
    std::fs::write(
        store.root.join("bin").join(hostify_core::paths::CADDY_EXE),
        b"fake executable",
    )
    .unwrap();
    let engine = Engine::new(store.clone(), Arc::new(Fake), false);
    let site = engine
        .dispatch(
            "add_site",
            json!({"name":"test","sourcePath":source,"kind":"directory"}),
        )
        .await
        .unwrap();
    let id = site["id"].as_str().unwrap();
    assert_eq!(
        engine
            .dispatch("start_site", json!({"id":id}))
            .await
            .unwrap()["status"],
        "running"
    );
    let conversation = engine
        .dispatch("ai_conversation_create", json!({}))
        .await
        .unwrap();
    let mut settings = engine.dispatch("ai_settings_get", json!({})).await.unwrap();
    settings["defaultModel"] = json!("test");
    let mut events = store.events.subscribe();
    let name = format!(r"\\.\pipe\hostify-coexist-{}", uuid::Uuid::new_v4());
    let (shutdown, rx) = tokio::sync::watch::channel(false);
    let server = tokio::spawn(pipe::serve(name.clone(), engine.clone(), rx));
    let client = loop {
        if let Ok(client) = tokio::net::windows::named_pipe::ClientOptions::new().open(&name) {
            break client;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    };
    let mut client = BufReader::new(client);
    for drop_connection in [false, true] {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        settings["baseUrl"] = json!(format!("http://{}", listener.local_addr().unwrap()));
        std::thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            let mut request = [0; 4096];
            let _ = socket.read(&mut request);
            if !drop_connection {
                let _ = socket
                    .write_all(b"HTTP/1.1 500 Internal Server Error\r\nContent-Length: 0\r\n\r\n");
            }
        });
        engine
            .dispatch("ai_settings_set", settings.clone())
            .await
            .unwrap();
        let sent = call(
            &mut client,
            10,
            "ai_chat_send",
            json!({"conversationId":conversation["id"],"content":"hello"}),
        )
        .await["result"]
            .clone();
        for method in ["ping", "list_sites"] {
            let result = tokio::time::timeout(
                std::time::Duration::from_secs(1),
                call(&mut client, 11, method, json!({})),
            )
            .await
            .unwrap()["result"]
                .clone();
            if method == "ping" {
                assert_eq!(result, "pong");
            } else {
                assert_eq!(result[0]["status"], "running");
            }
        }
        loop {
            let event = tokio::time::timeout(std::time::Duration::from_secs(5), events.recv())
                .await
                .unwrap()
                .unwrap();
            if event["payload"]["opId"] == sent["opId"] && event["payload"]["done"] == true {
                assert_eq!(event["payload"]["status"], "failed");
                break;
            }
        }
        assert_eq!(store.site(id).unwrap().status, "running");
    }
    shutdown.send(true).unwrap();
    server.await.unwrap().unwrap();
}

#[tokio::test]
async fn assistants_versions_and_eval_cases() {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for (mut socket, _) in listener
            .incoming()
            .take(4)
            .map(Result::unwrap)
            .map(|s| (s, ()))
        {
            let mut request = [0; 4096];
            let n = socket.read(&mut request).unwrap();
            let head = String::from_utf8_lossy(&request[..n]);
            assert!(head.starts_with("GET /api/tags ") || head.starts_with("POST /api/show "));
            let body = r#"{"models":[{"name":"test"}]}"#;
            write!(
                socket,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{}",
                body.len(),
                body
            )
            .unwrap();
        }
    });
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path().join("data")).unwrap();
    let engine = Engine::new(store, Arc::new(Fake), false);
    let mut settings = engine.dispatch("ai_settings_get", json!({})).await.unwrap();
    settings["baseUrl"] = json!(url);
    settings["defaultModel"] = json!("test");
    engine.dispatch("ai_settings_set", settings).await.unwrap();
    let created = engine
        .dispatch(
            "ai_assistant_create",
            json!({"name":"Support","template":"customer_support"}),
        )
        .await
        .unwrap();
    let blank = engine
        .dispatch(
            "ai_assistant_create",
            json!({"name":"Blank","template":"blank"}),
        )
        .await
        .unwrap();
    assert_eq!(blank["draft"]["instructions"], "");
    assert_eq!(blank["draft"]["scope"], "");
    assert_eq!(blank["draft"]["handoff"]["enabled"], false);
    assert_eq!(blank["draft"]["handoff"]["when"], json!([]));
    assert!(
        !blank["draft"]["fallback"]["message"]
            .as_str()
            .unwrap()
            .is_empty()
    );
    let id = created["id"].as_str().unwrap();
    assert_eq!(created["draftHasChanges"], false);
    assert_eq!(created["draft"]["language"], "ar-EG");
    assert_eq!(created["draft"]["handoff"]["enabled"], true);
    let mut draft = created["draft"].clone();
    draft["params"]["temperature"] = json!(1.6);
    let err = engine
        .dispatch("ai_assistant_update_draft", json!({"id":id,"draft":draft}))
        .await
        .unwrap_err();
    assert_eq!(
        serde_json::from_str::<Value>(&err.to_string()).unwrap()["code"],
        "invalid_input"
    );
    let published = engine
        .dispatch("ai_assistant_publish", json!({"id":id}))
        .await
        .unwrap();
    assert_eq!(published["publishedVersion"], 1);
    assert_eq!(published["draftHasChanges"], false);
    let v1 = engine
        .dispatch("ai_assistant_version", json!({"id":id,"version":1}))
        .await
        .unwrap();
    draft = created["draft"].clone();
    draft["instructions"] = json!("Edited");
    let err = engine
        .dispatch(
            "ai_assistant_update_draft",
            json!({"id":id,"draft":draft,"name":"  "}),
        )
        .await
        .unwrap_err();
    assert_eq!(
        serde_json::from_str::<Value>(&err.to_string()).unwrap()["code"],
        "invalid_input"
    );
    let edited = engine
        .dispatch(
            "ai_assistant_update_draft",
            json!({"id":id,"draft":draft,"name":"Updated","description":"Details"}),
        )
        .await
        .unwrap();
    assert_eq!(edited["name"], "Updated");
    assert_eq!(edited["description"], "Details");
    assert_eq!(edited["draftHasChanges"], true);
    assert_eq!(
        engine
            .dispatch("ai_assistant_version", json!({"id":id,"version":1}))
            .await
            .unwrap(),
        v1
    );
    let restored = engine
        .dispatch("ai_assistant_restore", json!({"id":id,"version":1}))
        .await
        .unwrap();
    assert_eq!(restored["draft"], v1["config"]);
    assert_eq!(restored["draftHasChanges"], false);
    let published2 = engine
        .dispatch("ai_assistant_publish", json!({"id":id}))
        .await
        .unwrap();
    assert_eq!(published2["versions"][0]["version"], 2);
    assert_eq!(published2["versions"][1]["version"], 1);
    let err = engine
        .dispatch(
            "ai_assistant_delete",
            json!({"id":id,"confirmName":"wrong"}),
        )
        .await
        .unwrap_err();
    assert_eq!(
        serde_json::from_str::<Value>(&err.to_string()).unwrap()["code"],
        "invalid_input"
    );
    let case = engine
        .dispatch(
            "ai_eval_case_upsert",
            json!({"assistantId":id,"case":{"id":"","input":"refund","expect":{"kind":"handoff"}}}),
        )
        .await
        .unwrap();
    assert!(uuid::Uuid::parse_str(case["id"].as_str().unwrap()).is_ok());
    assert_eq!(
        engine
            .dispatch("ai_eval_cases", json!({"assistantId":id}))
            .await
            .unwrap(),
        json!([case])
    );
    engine
        .dispatch(
            "ai_eval_case_delete",
            json!({"assistantId":id,"id":case["id"]}),
        )
        .await
        .unwrap();
    assert_eq!(
        engine
            .dispatch("ai_eval_cases", json!({"assistantId":id}))
            .await
            .unwrap(),
        json!([])
    );
    engine
        .dispatch(
            "ai_assistant_delete",
            json!({"id":id,"confirmName":"Updated"}),
        )
        .await
        .unwrap();
}

// One local connection per response; tag requests do not consume scripted replies.
fn fake_ollama_scripted(replies: Vec<Vec<&str>>) -> (String, Arc<std::sync::Mutex<Vec<Value>>>) {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let recorded = Arc::new(std::sync::Mutex::new(Vec::new()));
    let requests = recorded.clone();
    let replies: Vec<Vec<String>> = replies
        .into_iter()
        .map(|r| r.into_iter().map(str::to_owned).collect())
        .collect();
    std::thread::spawn(move || {
        let mut replies = replies.into_iter();
        for socket in listener.incoming() {
            let Ok(mut socket) = socket else { break };
            socket
                .set_read_timeout(Some(std::time::Duration::from_secs(5)))
                .unwrap();
            let mut bytes = Vec::new();
            let header_end = loop {
                let mut buf = [0; 4096];
                let Ok(n) = socket.read(&mut buf) else { return };
                if n == 0 {
                    return;
                }
                bytes.extend_from_slice(&buf[..n]);
                if let Some(pos) = bytes.windows(4).position(|w| w == b"\r\n\r\n") {
                    break pos + 4;
                }
            };
            let header = String::from_utf8_lossy(&bytes[..header_end]);
            if header.starts_with("GET /api/tags ") || header.starts_with("POST /api/show ") {
                let body = r#"{"models":[{"name":"test"}]}"#;
                let _ = write!(
                    socket,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                continue;
            }
            let length: usize = header
                .lines()
                .find_map(|line| {
                    let (name, value) = line.split_once(':')?;
                    name.eq_ignore_ascii_case("content-length")
                        .then(|| value.trim().parse().unwrap())
                })
                .unwrap();
            while bytes.len() < header_end + length {
                let mut buf = [0; 4096];
                let Ok(n) = socket.read(&mut buf) else { return };
                if n == 0 {
                    return;
                }
                bytes.extend_from_slice(&buf[..n]);
            }
            requests
                .lock()
                .unwrap()
                .push(serde_json::from_slice(&bytes[header_end..header_end + length]).unwrap());
            let Some(reply) = replies.next() else { return };
            let _ = socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: application/x-ndjson\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n");
            for text in reply {
                let body = format!("{}\n", json!({"message":{"content":text}}));
                let _ = write!(socket, "{:x}\r\n{}\r\n", body.len(), body);
                let _ = socket.flush();
                std::thread::sleep(std::time::Duration::from_millis(120));
            }
            let body = "{\"done\":true,\"eval_count\":2}\n";
            let _ = write!(socket, "{:x}\r\n{}\r\n0\r\n\r\n", body.len(), body);
        }
    });
    (url, recorded)
}

async fn await_ai_done(
    events: &mut tokio::sync::broadcast::Receiver<Value>,
    event_name: &str,
    id: &Value,
) -> (Vec<String>, Value) {
    let mut deltas = Vec::new();
    loop {
        let event = tokio::time::timeout(std::time::Duration::from_secs(8), events.recv())
            .await
            .unwrap()
            .unwrap();
        if event["event"] != event_name || event["payload"]["opId"] != *id {
            continue;
        }
        let payload = &event["payload"];
        if let Some(delta) = payload["delta"].as_str() {
            deltas.push(delta.to_owned());
        }
        if payload["done"] == true {
            return (deltas, payload.clone());
        }
    }
}

#[tokio::test]
async fn assistant_chat_published_stream_and_followup() {
    let (url, requests) = fake_ollama_scripted(vec![
        vec!["Hello ", "there\n[[HAND", "OFF: refund]]\n"],
        vec!["[[FALLBACK]]\n"],
    ]);
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path().join("data")).unwrap();
    let engine = Engine::new(store.clone(), Arc::new(Fake), false);
    let mut events = store.events.subscribe();
    let mut settings = engine.dispatch("ai_settings_get", json!({})).await.unwrap();
    settings["baseUrl"] = json!(url);
    settings["defaultModel"] = json!("test");
    engine.dispatch("ai_settings_set", settings).await.unwrap();
    let assistant = engine
        .dispatch(
            "ai_assistant_create",
            json!({"name":"Support","template":"customer_support"}),
        )
        .await
        .unwrap();
    let id = &assistant["id"];
    let conversation = engine
        .dispatch("ai_conversation_create", json!({}))
        .await
        .unwrap();
    let cid = &conversation["id"];
    let err = engine
        .dispatch(
            "ai_chat_send",
            json!({"conversationId":cid,"assistantId":id,"content":"hi"}),
        )
        .await
        .unwrap_err();
    assert_eq!(
        serde_json::from_str::<Value>(&err.to_string()).unwrap()["code"],
        "not_found"
    );
    assert_eq!(
        engine
            .dispatch("ai_conversation", json!({"id":cid}))
            .await
            .unwrap()["messages"],
        json!([])
    );
    engine
        .dispatch("ai_assistant_publish", json!({"id":id}))
        .await
        .unwrap();
    let mut draft = assistant["draft"].clone();
    draft["instructions"] = json!("CHANGED DRAFT");
    engine
        .dispatch("ai_assistant_update_draft", json!({"id":id,"draft":draft}))
        .await
        .unwrap();
    let oversized = "x".repeat(assistant["draft"]["params"]["numCtx"].as_u64().unwrap() as usize);
    let err = engine
        .dispatch(
            "ai_chat_send",
            json!({"conversationId":cid,"assistantId":id,"content":oversized}),
        )
        .await
        .unwrap_err();
    assert_eq!(
        serde_json::from_str::<Value>(&err.to_string()).unwrap()["code"],
        "context_overflow"
    );
    assert_eq!(
        engine
            .dispatch("ai_conversation", json!({"id":cid}))
            .await
            .unwrap()["messages"],
        json!([])
    );
    let sent = engine
        .dispatch(
            "ai_chat_send",
            json!({"conversationId":cid,"assistantId":id,"content":"hi"}),
        )
        .await
        .unwrap();
    let (deltas, done) = await_ai_done(&mut events, "ai_chat", &sent["opId"]).await;
    assert!(deltas.len() > 1);
    assert!(deltas.iter().all(|d| !d.contains("[[")));
    assert_eq!(done["result"]["kind"], "handoff");
    assert_eq!(done["result"]["reason"], "refund");
    let detail = engine
        .dispatch("ai_conversation", json!({"id":cid}))
        .await
        .unwrap();
    assert_eq!(detail["assistantId"], *id);
    assert_eq!(detail["assistantVersion"], 1);
    assert!(
        !detail["messages"][1]["content"]
            .as_str()
            .unwrap()
            .contains("[[")
    );
    let sent = engine
        .dispatch(
            "ai_chat_send",
            json!({"conversationId":cid,"content":"again"}),
        )
        .await
        .unwrap();
    let (deltas, done) = await_ai_done(&mut events, "ai_chat", &sent["opId"]).await;
    assert_eq!(done["status"], "complete");
    assert_eq!(
        deltas.concat(),
        assistant["draft"]["fallback"]["message"].as_str().unwrap()
    );
    let detail = engine
        .dispatch("ai_conversation", json!({"id":cid}))
        .await
        .unwrap();
    assert_eq!(detail["messages"][3]["content"], deltas.concat());
    let requests = requests.lock().unwrap();
    assert_eq!(requests.len(), 2);
    for request in requests.iter() {
        assert_eq!(
            request["options"]["temperature"],
            assistant["draft"]["params"]["temperature"]
        );
        assert!(
            request["messages"]
                .as_array()
                .unwrap()
                .iter()
                .any(|m| m["role"] == "system")
        );
        assert!(!request.to_string().contains("CHANGED DRAFT"));
    }
}

#[tokio::test]
async fn transient_test_and_eval_stream_without_persistence() {
    let (url, requests) =
        fake_ollama_scripted(vec![vec!["First ", "answer"], vec!["good"], vec!["bad"]]);
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path().join("data")).unwrap();
    let engine = Engine::new(store.clone(), Arc::new(Fake), false);
    let mut events = store.events.subscribe();
    let mut settings = engine.dispatch("ai_settings_get", json!({})).await.unwrap();
    settings["baseUrl"] = json!(url);
    settings["defaultModel"] = json!("test");
    engine.dispatch("ai_settings_set", settings).await.unwrap();
    let assistant = engine
        .dispatch(
            "ai_assistant_create",
            json!({"name":"Test","template":"blank"}),
        )
        .await
        .unwrap();
    let id = &assistant["id"];
    let invalid = engine
        .dispatch(
            "ai_assistant_test",
            json!({"id":id,"target":"draft","messages":[{"role":"assistant","content":"bad"}]}),
        )
        .await
        .unwrap_err();
    assert_eq!(
        serde_json::from_str::<Value>(&invalid.to_string()).unwrap()["code"],
        "invalid_input"
    );
    let messages =
        json!([{"role":"assistant","content":"Earlier"},{"role":"user","content":"Next"}]);
    let op = engine
        .dispatch(
            "ai_assistant_test",
            json!({"id":id,"target":"draft","messages":messages}),
        )
        .await
        .unwrap();
    let (deltas, done) = await_ai_done(&mut events, "ai_chat", &op["opId"]).await;
    assert!(deltas.len() > 1);
    assert_eq!(done["conversationId"], Value::Null);
    assert_eq!(done["messageId"], Value::Null);
    assert_eq!(done["status"], "complete");
    assert_eq!(
        engine
            .dispatch("ai_conversations", json!({}))
            .await
            .unwrap(),
        json!([])
    );
    {
        let requests = requests.lock().unwrap();
        let sent = requests[0]["messages"].as_array().unwrap();
        assert!(sent.iter().any(|m| m["content"] == "Earlier"));
        assert!(sent.iter().any(|m| m["content"] == "Next"));
    }
    for (input, needle) in [("one", "good"), ("two", "missing")] {
        engine.dispatch("ai_eval_case_upsert", json!({"assistantId":id,"case":{"input":input,"expect":{"kind":"answer","mustInclude":[needle]}}})).await.unwrap();
    }
    let op = engine
        .dispatch("ai_eval_run", json!({"assistantId":id,"target":"draft"}))
        .await
        .unwrap();
    let mut cases = Vec::new();
    let final_event = loop {
        let event = tokio::time::timeout(std::time::Duration::from_secs(8), events.recv())
            .await
            .unwrap()
            .unwrap();
        if event["event"] != "ai_eval" || event["payload"]["opId"] != op["opId"] {
            continue;
        }
        let payload = event["payload"].clone();
        if payload["done"] == true {
            break payload;
        }
        cases.push(payload);
    };
    assert_eq!(cases.len(), 2);
    assert_eq!(final_event["status"], "complete");
    let results = final_event["results"].as_array().unwrap();
    assert_eq!(results.len(), 2);
    assert!(results.iter().any(|r| r["passed"] == true));
    assert!(results.iter().any(|r| r["passed"] == false));
    assert!(results.iter().all(|r| {
        r["checks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["name"] == "kind")
    }));
}

#[tokio::test]
async fn stopping_eval_preserves_completed_cases() {
    let (url, _) = fake_ollama_scripted(vec![vec!["first"], vec!["slow", "more", "still more"]]);
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path().join("data")).unwrap();
    let engine = Engine::new(store.clone(), Arc::new(Fake), false);
    let mut events = store.events.subscribe();
    let mut settings = engine.dispatch("ai_settings_get", json!({})).await.unwrap();
    settings["baseUrl"] = json!(url);
    settings["defaultModel"] = json!("test");
    engine.dispatch("ai_settings_set", settings).await.unwrap();
    let assistant = engine
        .dispatch(
            "ai_assistant_create",
            json!({"name":"Eval","template":"blank"}),
        )
        .await
        .unwrap();
    let id = &assistant["id"];
    for input in ["one", "two"] {
        engine
            .dispatch(
                "ai_eval_case_upsert",
                json!({"assistantId":id,"case":{"input":input,"expect":{"kind":"answer"}}}),
            )
            .await
            .unwrap();
    }
    let op = engine
        .dispatch("ai_eval_run", json!({"assistantId":id,"target":"draft"}))
        .await
        .unwrap();
    loop {
        let event = tokio::time::timeout(std::time::Duration::from_secs(8), events.recv())
            .await
            .unwrap()
            .unwrap();
        if event["event"] == "ai_eval"
            && event["payload"]["opId"] == op["opId"]
            && event["payload"]["caseId"].is_string()
        {
            break;
        }
    }
    assert_eq!(
        engine
            .dispatch("ai_chat_stop", json!({"opId":op["opId"]}))
            .await
            .unwrap()["stopped"],
        true
    );
    let (_, done) = await_ai_done(&mut events, "ai_eval", &op["opId"]).await;
    assert_eq!(done["status"], "stopped");
    assert_eq!(done["results"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn regeneration_and_published_limits() {
    let (url, requests) = fake_ollama_scripted(vec![
        vec!["old"], vec!["new"], vec!["later"],
        vec!["old assistant"], vec!["new assistant"], vec!["later assistant"],
        vec!["transient"],
    ]);
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path().join("data")).unwrap();
    let engine = Engine::new(store.clone(), Arc::new(Fake), false);
    let mut events = store.events.subscribe();
    let mut settings = engine.dispatch("ai_settings_get", json!({})).await.unwrap();
    settings["baseUrl"] = json!(url);
    settings["defaultModel"] = json!("test");
    engine.dispatch("ai_settings_set", settings.clone()).await.unwrap();
    let assistant = engine.dispatch("ai_assistant_create", json!({"name":"Limits","template":"blank"})).await.unwrap();
    let id = &assistant["id"];
    engine.dispatch("ai_assistant_publish", json!({"id":id})).await.unwrap();
    settings["numCtx"] = json!(2048);
    settings["maxOutputTokens"] = json!(512);
    engine.dispatch("ai_settings_set", settings.clone()).await.unwrap();
    for with_assistant in [false, true] {
        let conversation = engine.dispatch("ai_conversation_create", json!({})).await.unwrap();
        let cid = &conversation["id"];
        let mut params = json!({"conversationId":cid,"content":"original prompt"});
        if with_assistant { params["assistantId"] = id.clone(); }
        let sent = engine.dispatch("ai_chat_send", params).await.unwrap();
        assert_eq!(await_ai_done(&mut events, "ai_chat", &sent["opId"]).await.1["status"], "complete");
        let regen = engine.dispatch("ai_chat_send", json!({"conversationId":cid,"content":"","regenerateMessageId":sent["assistantMessageId"]})).await.unwrap();
        assert_eq!(regen["userMessageId"], sent["userMessageId"]);
        assert_eq!(await_ai_done(&mut events, "ai_chat", &regen["opId"]).await.1["status"], "complete");
        let detail = engine.dispatch("ai_conversation", json!({"id":cid})).await.unwrap();
        assert_eq!(detail["messages"].as_array().unwrap().len(), 2);
        assert_eq!(detail["messages"][1]["content"], if with_assistant { "new assistant" } else { "new" });
        let later = engine.dispatch("ai_chat_send", json!({"conversationId":cid,"content":"later prompt"})).await.unwrap();
        assert_eq!(await_ai_done(&mut events, "ai_chat", &later["opId"]).await.1["status"], "complete");
        let before = engine.dispatch("ai_conversation", json!({"id":cid})).await.unwrap();
        let err = engine.dispatch("ai_chat_send", json!({"conversationId":cid,"content":"","regenerateMessageId":regen["assistantMessageId"]})).await.unwrap_err();
        assert_eq!(serde_json::from_str::<Value>(&err.to_string()).unwrap()["code"], "invalid_input");
        assert_eq!(engine.dispatch("ai_conversation", json!({"id":cid})).await.unwrap(), before);
        let err = engine.dispatch("ai_chat_send", json!({"conversationId":cid,"regenerateMessageId":"missing"})).await.unwrap_err();
        assert_eq!(serde_json::from_str::<Value>(&err.to_string()).unwrap()["code"], "not_found");
        settings["maxInputChars"] = json!(2);
        engine.dispatch("ai_settings_set", settings.clone()).await.unwrap();
        assert!(engine.dispatch("ai_chat_send", json!({"conversationId":cid,"content":"","regenerateMessageId":later["assistantMessageId"]})).await.is_err());
        assert_eq!(engine.dispatch("ai_conversation", json!({"id":cid})).await.unwrap(), before);
        settings["maxInputChars"] = json!(32000);
        engine.dispatch("ai_settings_set", settings.clone()).await.unwrap();
    }
    let op = engine.dispatch("ai_assistant_test", json!({"id":id,"target":1,"messages":[{"role":"user","content":"test"}]})).await.unwrap();
    assert_eq!(await_ai_done(&mut events, "ai_chat", &op["opId"]).await.1["status"], "complete");
    let requests = requests.lock().unwrap();
    for index in [1, 4] {
        assert_eq!(requests[index]["messages"].as_array().unwrap().iter().filter(|m| m["role"] == "user" && m["content"] == "original prompt").count(), 1);
    }
    for index in [3, 4, 5, 6] {
        assert_eq!(requests[index]["options"]["num_ctx"], 2048);
        assert_eq!(requests[index]["options"]["num_predict"], 512);
    }
}
