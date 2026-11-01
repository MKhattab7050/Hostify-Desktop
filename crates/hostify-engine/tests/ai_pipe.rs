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
        .dispatch("ai_model_pull", json!({"name":"not-in-catalog"}))
        .await
        .unwrap_err();
    assert_eq!(
        serde_json::from_str::<Value>(&invalid.to_string()).unwrap()["code"],
        "invalid_input"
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
