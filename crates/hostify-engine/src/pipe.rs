//! Bounded NDJSON transport, local clients only, protected per-user DACL.
use crate::{MAX_REQUEST_BYTES, state::Engine, validate_request, windows::Security};
use serde_json::{Value, json};
use std::{io, sync::Arc};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    net::windows::named_pipe::{NamedPipeServer, ServerOptions},
    sync::{broadcast, watch},
};
fn listener(name: &str, first: bool) -> io::Result<NamedPipeServer> {
    let security = Security::user_only()?;
    let mut attr = security.attributes();
    unsafe {
        ServerOptions::new()
            .first_pipe_instance(first)
            .max_instances(33)
            .reject_remote_clients(true)
            .create_with_security_attributes_raw(
                name,
                (&mut attr as *mut windows_sys::Win32::Security::SECURITY_ATTRIBUTES).cast(),
            )
    }
}
pub async fn serve(
    name: String,
    engine: Arc<Engine>,
    mut shutdown: watch::Receiver<bool>,
) -> io::Result<()> {
    let mut pending = listener(&name, true)?;
    let mut sessions = tokio::task::JoinSet::new();
    loop {
        tokio::select! {_ = shutdown.changed()=>break,result=pending.connect(),if sessions.len()<32=>{result?;let next=listener(&name,false)?;let connected=std::mem::replace(&mut pending,next);let engine=engine.clone();let shutdown=shutdown.clone();sessions.spawn(async move{let _=session(connected,engine,shutdown).await;});},Some(_)=sessions.join_next()=>{}}
    }
    sessions.abort_all();
    while sessions.join_next().await.is_some() {}
    Ok(())
}
async fn line<R: tokio::io::AsyncBufRead + Unpin>(reader: &mut R) -> io::Result<Option<Vec<u8>>> {
    let mut out = Vec::new();
    loop {
        let chunk = reader.fill_buf().await?;
        if chunk.is_empty() {
            if out.is_empty() {
                return Ok(None);
            }
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "Request must end with newline",
            ));
        }
        let end = chunk.iter().position(|b| *b == b'\n');
        let n = end.map(|i| i + 1).unwrap_or(chunk.len());
        if out.len() + n > MAX_REQUEST_BYTES + 1 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Request exceeds the 1 MiB limit",
            ));
        }
        out.extend_from_slice(&chunk[..n]);
        reader.consume(n);
        if end.is_some() {
            out.pop();
            if out.last() == Some(&b'\r') {
                out.pop();
            }
            return Ok(Some(out));
        }
    }
}
async fn write<W: tokio::io::AsyncWrite + Unpin>(w: &mut W, v: &Value) -> io::Result<()> {
    let mut bytes = serde_json::to_vec(v)?;
    if bytes.len() > MAX_REQUEST_BYTES {
        if let Some(id) = v.get("id") {
            bytes = serde_json::to_vec(
                &json!({"id":id,"error":"Response exceeds the 1 MiB limit; request fewer records"}),
            )?;
        } else {
            return Err(io::Error::other("Event exceeds the 1 MiB limit"));
        }
    }
    bytes.push(b'\n');
    tokio::time::timeout(std::time::Duration::from_secs(10), w.write_all(&bytes))
        .await
        .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "Pipe client is not reading"))??;
    Ok(())
}
// Client disconnects and transport errors must not cancel dispatched mutations.
// A detached request keeps its Engine alive, but has no response recipient.
struct PendingRequests(tokio::task::JoinSet<Value>);
impl std::ops::Deref for PendingRequests {
    type Target = tokio::task::JoinSet<Value>;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}
impl std::ops::DerefMut for PendingRequests {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}
impl Drop for PendingRequests {
    fn drop(&mut self) {
        self.0.detach_all();
    }
}
async fn session(
    pipe: NamedPipeServer,
    engine: Arc<Engine>,
    mut shutdown: watch::Receiver<bool>,
) -> io::Result<()> {
    let (r, mut w) = tokio::io::split(pipe);
    let mut reader = BufReader::new(r);
    let mut events = engine.store.events.subscribe();
    let mut subscribed = false;
    // Keep reading and forwarding events while bounded requests are pending.
    let mut installs = PendingRequests(tokio::task::JoinSet::new());
    loop {
        // Keep the read future alive while events arrive: cancelling it would discard
        // the prefix of a request already consumed from the pipe.
        let bytes = {
            let idle_timeout = if installs.is_empty() { 60 } else { 3660 };
            let read = tokio::time::timeout(
                std::time::Duration::from_secs(idle_timeout),
                line(&mut reader),
            );
            tokio::pin!(read);
            loop {
                tokio::select! {
                 // Explicit engine shutdown can abort session requests; detached
                 // work also ends when the Tokio runtime itself is shut down.
                 _ = shutdown.changed()=>{installs.abort_all(); return Ok(())},
                 response=installs.join_next(),if !installs.is_empty()=>{
                    let response=response.ok_or_else(||io::Error::other("Runtime task unavailable"))?.map_err(io::Error::other)?;
                    write(&mut w,&response).await?;
                 },
                 event=events.recv(),if subscribed=>match event{Ok(v)=>write(&mut w,&v).await?,Err(broadcast::error::RecvError::Lagged(_))=>return Err(io::Error::other("Event client fell behind; reconnect and refresh state")),Err(_)=>return Ok(())},
                 bytes=&mut read=>break bytes.map_err(|_|io::Error::new(io::ErrorKind::TimedOut,"Pipe request timed out"))?,
                }
            }
        };
        let bytes = match bytes {
            Ok(Some(b)) => b,
            Ok(None) => return Ok(()),
            Err(e) => {
                write(&mut w, &json!({"id":0,"error":e.to_string()})).await?;
                return Ok(());
            }
        };
        let response = match validate_request(&bytes) {
            Ok(r) => {
                if r.method == "subscribe" {
                    subscribed = true;
                }
                let id = r.id;
                if installs.len() >= 16 {
                    write(&mut w, &json!({"id":id,"error":"Engine session is busy; wait for a pending request to finish."})).await?;
                    continue;
                }
                let engine = engine.clone();
                installs.spawn(async move {
                    match engine.dispatch(&r.method, r.params).await {
                        Ok(result) => json!({"id":id,"result":result}),
                        Err(error) => json!({"id":id,"error":error.to_string()}),
                    }
                });
                continue;
            }
            Err(error) => {
                let id = serde_json::from_slice::<Value>(&bytes)
                    .ok()
                    .and_then(|v| v["id"].as_u64())
                    .unwrap_or(0);
                json!({"id":id,"error":error})
            }
        };
        write(&mut w, &response).await?;
    }
}

#[cfg(test)]
mod audit_tests {
    use super::*;
    #[tokio::test]
    async fn endless_line_is_bounded_and_truncation_rejected() {
        let bytes = vec![b'x'; MAX_REQUEST_BYTES + 2];
        let mut reader = BufReader::new(bytes.as_slice());
        assert_eq!(
            line(&mut reader).await.unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
        let mut reader = BufReader::new(&b"partial"[..]);
        assert_eq!(
            line(&mut reader).await.unwrap_err().kind(),
            io::ErrorKind::UnexpectedEof
        );
        let mut reader = BufReader::new(&b"{}\r\n"[..]);
        assert_eq!(line(&mut reader).await.unwrap().unwrap(), b"{}");
    }
}
