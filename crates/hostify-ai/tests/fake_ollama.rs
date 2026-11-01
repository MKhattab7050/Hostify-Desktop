//! `fake_ollama` is a local HTTP test double; it never contacts a real runtime.
use hostify_ai::{
    AiDatabase, AiSettings,
    runtime::{OllamaAdapter, RuntimeAdapter},
    scheduler::{self, Scheduler},
};
use std::{
    io::{Read, Write},
    net::TcpListener,
    time::Duration,
};
use tokio_util::sync::CancellationToken;
fn fake_ollama(status: &str, body: &str) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let response = format!(
        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\nContent-Type: application/x-ndjson\r\n\r\n{body}",
        body.len()
    );
    std::thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        let mut data = [0; 4096];
        let _ = socket.read(&mut data);
        let _ = socket.write_all(response.as_bytes());
    });
    format!("http://{address}")
}
#[tokio::test]
async fn fake_ollama_model_missing() {
    let url = fake_ollama("404 Not Found", r#"{"error":"model not found"}"#);
    let a = OllamaAdapter::new(&url, Duration::from_secs(2)).unwrap();
    assert_eq!(a.show("missing").await.unwrap_err().code, "model_missing");
}
#[tokio::test]
async fn fake_ollama_pull_reports_real_progress() {
    let url = fake_ollama(
        "200 OK",
        "{\"status\":\"downloading\",\"completed\":42,\"total\":100}\n",
    );
    let a = OllamaAdapter::new(&url, Duration::from_secs(2)).unwrap();
    let mut events = vec![];
    a.pull("test", &CancellationToken::new(), &mut |v| events.push(v))
        .await
        .unwrap();
    assert_eq!(events[0]["completed"], 42);
    assert_eq!(events[0]["total"], 100);
}
#[tokio::test]
async fn fake_ollama_thinking_is_not_persisted() {
    let url = fake_ollama(
        "200 OK",
        "{\"message\":{\"content\":\"hello<think>secret</think> world\",\"thinking\":\"secret2\"}}\n{\"done\":true,\"eval_count\":3}\n",
    );
    let a = OllamaAdapter::new(&url, Duration::from_secs(2)).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let mut db = AiDatabase::open(dir.path()).unwrap();
    db.create_conversation("owner", "c", "title", None).unwrap();
    db.append_message("owner", "c", "m", "assistant", "", "streaming")
        .unwrap();
    let mut output = String::new();
    scheduler::chat(
        &a,
        &Scheduler::new(1, 1),
        &mut db,
        &AiSettings::default(),
        "owner",
        "c",
        "m",
        "test",
        "hi",
        &CancellationToken::new(),
        &mut |s| output.push_str(s),
    )
    .await
    .unwrap();
    let message = &db.get_conversation("owner", "c").unwrap().unwrap().messages[0];
    assert_eq!(message.content, "hello world");
    assert_eq!(message.status, "complete");
    assert_eq!(message.usage.as_ref().unwrap()["evalCount"], 3);
    assert_eq!(output, "hello world");
}
#[tokio::test]
async fn fake_ollama_offline() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    drop(listener);
    let a = OllamaAdapter::new(&url, Duration::from_millis(500)).unwrap();
    let e = a.version().await.unwrap_err();
    assert_eq!(e.code, "runtime_offline", "{e:?}");
}

#[tokio::test]
async fn fake_ollama_slow_response_is_timeout() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let server = std::thread::spawn(move || {
        let (_socket, _) = listener.accept().unwrap();
        std::thread::sleep(Duration::from_millis(500));
    });
    let adapter = OllamaAdapter::new(&url, Duration::from_millis(200)).unwrap();
    assert_eq!(adapter.version().await.unwrap_err().code, "timeout");
    server.join().unwrap();
}
#[tokio::test]
async fn fake_ollama_chat_stop_keeps_partial_text() {
    let url = fake_ollama("200 OK", "{\"message\":{\"content\":\"partial\"}}\n");
    let adapter = OllamaAdapter::new(&url, Duration::from_secs(2)).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let mut db = AiDatabase::open(dir.path()).unwrap();
    db.create_conversation("owner", "c", "title", None).unwrap();
    db.append_message("owner", "c", "m", "assistant", "", "streaming")
        .unwrap();
    let cancel = CancellationToken::new();
    let trigger = cancel.clone();
    let result = scheduler::chat(
        &adapter,
        &Scheduler::new(1, 1),
        &mut db,
        &AiSettings::default(),
        "owner",
        "c",
        "m",
        "test",
        "hi",
        &cancel,
        &mut |_| trigger.cancel(),
    )
    .await;
    assert_eq!(result.unwrap_err().code, "cancelled");
    let message = &db.get_conversation("owner", "c").unwrap().unwrap().messages[0];
    assert_eq!(
        (&*message.content, &*message.status),
        ("partial", "stopped")
    );
}
#[tokio::test]
async fn fake_ollama_pull_cancel_then_retry() {
    let body = "{\"status\":\"downloading\",\"completed\":42,\"total\":100}\n";
    let url = fake_ollama("200 OK", body);
    let adapter = OllamaAdapter::new(&url, Duration::from_secs(2)).unwrap();
    let cancel = CancellationToken::new();
    let trigger = cancel.clone();
    let result = adapter
        .pull("test", &cancel, &mut |_| trigger.cancel())
        .await;
    assert_eq!(result.unwrap_err().code, "cancelled");
    let url = fake_ollama("200 OK", body);
    let adapter = OllamaAdapter::new(&url, Duration::from_secs(2)).unwrap();
    let mut received = false;
    adapter
        .pull("test", &CancellationToken::new(), &mut |_| received = true)
        .await
        .unwrap();
    assert!(received);
}

#[tokio::test]
async fn fake_ollama_chat_timeout_marks_message_failed() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let server = std::thread::spawn(move || {
        let (_socket, _) = listener.accept().unwrap();
        std::thread::sleep(Duration::from_millis(1500));
    });
    let adapter = OllamaAdapter::new(&url, Duration::from_secs(3)).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let mut db = AiDatabase::open(dir.path()).unwrap();
    db.create_conversation("owner", "c", "title", None).unwrap();
    db.append_message("owner", "c", "m", "assistant", "", "streaming")
        .unwrap();
    let settings = AiSettings {
        request_timeout_sec: 1,
        ..Default::default()
    };
    let error = scheduler::chat(
        &adapter,
        &Scheduler::new(1, 1),
        &mut db,
        &settings,
        "owner",
        "c",
        "m",
        "test",
        "hi",
        &CancellationToken::new(),
        &mut |_| {},
    )
    .await
    .unwrap_err();
    assert_eq!(error.code, "timeout");
    assert_eq!(
        db.get_conversation("owner", "c").unwrap().unwrap().messages[0].status,
        "failed"
    );
    server.join().unwrap();
}
