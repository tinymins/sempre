use std::{
    collections::HashMap,
    sync::{Mutex, OnceLock},
};

use serde_json::json;

use crate::{Client, ControlError, stream::EventStream};

struct ActiveDebugState {
    count: usize,
    restore_level: Option<String>,
}

fn registry() -> &'static Mutex<HashMap<String, ActiveDebugState>> {
    static REGISTRY: OnceLock<Mutex<HashMap<String, ActiveDebugState>>> = OnceLock::new();
    REGISTRY.get_or_init(|| Mutex::new(HashMap::new()))
}

pub struct DebugLogSession {
    client: Client,
    key: String,
    pub stream: EventStream,
    released: bool,
}

impl Client {
    /// Opens a `/logs?level=debug` WebSocket stream and temporarily elevates the running
    /// core's in-memory `log-level` to `"debug"` when needed, restoring the original level
    /// as soon as the last concurrent `DebugLogSession` ends or drops.
    pub async fn debug_log_session(&self) -> Result<DebugLogSession, ControlError> {
        let key = self.base.as_str().to_owned();
        let stream = self.stream("logs").await?;
        let need_inspect = {
            let mut map = registry().lock().expect("debug session registry");
            let entry = map.entry(key.clone()).or_insert(ActiveDebugState {
                count: 0,
                restore_level: None,
            });
            entry.count += 1;
            entry.count == 1
        };
        if need_inspect {
            let prev = self.config().await.ok().and_then(|cfg| {
                cfg.get("log-level")
                    .and_then(|v| v.as_str())
                    .map(str::to_owned)
            });
            let restore =
                prev.filter(|level| !level.is_empty() && !level.eq_ignore_ascii_case("debug"));
            if restore.is_some()
                && self
                    .patch_config(json!({ "log-level": "debug" }))
                    .await
                    .is_ok()
            {
                let mut map = registry().lock().expect("debug session registry");
                if let Some(entry) = map.get_mut(&key) {
                    entry.restore_level = restore;
                }
            }
        }
        Ok(DebugLogSession {
            client: self.clone(),
            key,
            stream,
            released: false,
        })
    }
}

impl DebugLogSession {
    pub async fn close(mut self) {
        self.released = true;
        if let Some(level) = decrement_and_take_restore(&self.key) {
            let _ = self
                .client
                .patch_config(json!({ "log-level": level }))
                .await;
        }
    }
}

impl Drop for DebugLogSession {
    fn drop(&mut self) {
        if self.released {
            return;
        }
        self.released = true;
        if let Some(level) = decrement_and_take_restore(&self.key) {
            let client = self.client.clone();
            if let Ok(handle) = tokio::runtime::Handle::try_current() {
                handle.spawn(async move {
                    let _ = client.patch_config(json!({ "log-level": level })).await;
                });
            }
        }
    }
}

fn decrement_and_take_restore(key: &str) -> Option<String> {
    let mut map = registry().lock().expect("debug session registry");
    let entry = map.get_mut(key)?;
    entry.count = entry.count.saturating_sub(1);
    if entry.count == 0 {
        let restore = entry.restore_level.take();
        map.remove(key);
        restore
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex as StdMutex};

    use futures_util::SinkExt as _;
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
    use tokio_tungstenite::{accept_async, tungstenite::Message};

    use super::*;
    use crate::Endpoint;

    #[tokio::test]
    async fn elevates_core_log_level_to_debug_and_restores_on_close() {
        let level = Arc::new(StdMutex::new(String::from("info")));
        let server_level = Arc::clone(&level);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("listener");
        let address = listener.local_addr().expect("address");
        let server = tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                let state = Arc::clone(&server_level);
                tokio::spawn(async move {
                    let mut peek = [0_u8; 1024];
                    let n = stream.peek(&mut peek).await.unwrap_or(0);
                    let head = String::from_utf8_lossy(&peek[..n]);
                    if head.starts_with("GET /logs") {
                        let mut ws = accept_async(stream).await.expect("ws upgrade");
                        let _ = ws
                            .send(Message::Text(
                                r#"{"type":"debug","payload":"dns: exchange example.com. IN A"}"#
                                    .into(),
                            ))
                            .await;
                        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
                        return;
                    }
                    let mut buf = vec![0_u8; 4096];
                    let read = stream.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..read]);
                    if req.starts_with("GET /configs") {
                        let body = format!(r#"{{"log-level":"{}"}}"#, state.lock().expect("lock"));
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            body.len(),
                            body
                        );
                        let _ = stream.write_all(resp.as_bytes()).await;
                    } else if req.starts_with("PATCH /configs") {
                        if let Some((_, body)) = req.split_once("\r\n\r\n")
                            && let Ok(val) = serde_json::from_str::<serde_json::Value>(body)
                            && let Some(next) =
                                val.get("log-level").and_then(serde_json::Value::as_str)
                        {
                            *state.lock().expect("lock") = next.to_owned();
                        }
                        let _ = stream
                            .write_all(b"HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n")
                            .await;
                    }
                });
            }
        });
        let client = Client::new(Endpoint {
            core: "sing-box".into(),
            protocol: "clash-rest".into(),
            base_url: format!("http://{address}"),
            secret: "secret".into(),
        })
        .expect("client");

        let mut s1 = client.debug_log_session().await.expect("s1");
        assert_eq!(level.lock().expect("level").as_str(), "debug");
        let s2 = client.debug_log_session().await.expect("s2");
        let msg = s1.stream.next_json().await.expect("log frame");
        assert_eq!(msg["type"], "debug");
        s1.close().await;
        assert_eq!(level.lock().expect("level").as_str(), "debug");
        s2.close().await;
        assert_eq!(level.lock().expect("level").as_str(), "info");
        server.abort();
    }
}
