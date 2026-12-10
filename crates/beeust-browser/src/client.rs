//! Client side: find the browsers that are connected and talk to them.

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use anyhow::{Result, anyhow, bail};
use serde_json::Value;
use tokio::io::{AsyncWriteExt as _, BufReader};
use tokio::net::UnixStream;
use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};
use tokio::sync::{Mutex, oneshot};
use tokio::task::JoinHandle;

use crate::proto::{self, Hello, ProtoError};
use crate::wire::{MAX_LINE, MAX_RESPONSE_LINE, read_line_limited};

const HELLO_TIMEOUT: Duration = Duration::from_secs(2);

type Reply = Result<Value, ProtoError>;
type Pending = Arc<std::sync::Mutex<HashMap<u64, oneshot::Sender<Reply>>>>;

/// A browser with a live extension connection.
#[derive(Debug, Clone)]
pub struct Browser {
    /// `<browser>-<hostpid>`, unique while the connection lives.
    pub id: String,
    pub socket: PathBuf,
    pub hello: Hello,
}

/// Every browser currently connected, sorted by id. Sockets left behind by a
/// host that died are removed.
pub async fn discover() -> Vec<Browser> {
    discover_in(&beeust_config::browser_socket_dir()).await
}

pub async fn discover_in(dir: &Path) -> Vec<Browser> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut found = Vec::new();
    for path in entries.flatten().map(|e| e.path()) {
        if path.extension().and_then(|s| s.to_str()) != Some("sock") {
            continue;
        }
        let id = path.file_stem().and_then(|s| s.to_str()).unwrap_or_default().to_owned();
        match probe(&path).await {
            Ok(hello) => found.push(Browser { id, socket: path, hello }),
            Err(e) if matches!(e.kind(), io::ErrorKind::ConnectionRefused | io::ErrorKind::NotFound) => {
                let _ = std::fs::remove_file(&path);
            }
            Err(_) => {}
        }
    }
    found.sort_by(|a, b| a.id.cmp(&b.id));
    found
}

/// Connect to the browser a tool call asked for. With no id, that is the only
/// connected browser; with several, the caller has to choose.
pub async fn connect_to(browser: Option<&str>) -> Result<Connection> {
    let all = discover().await;
    let ids = || all.iter().map(|b| b.id.as_str()).collect::<Vec<_>>().join(", ");
    let chosen = match (browser, all.len()) {
        (_, 0) => bail!("no browser extension is connected; call browser_status for setup steps to give the user, or use the screen tools instead"),
        (Some(id), _) => all.iter().find(|b| b.id == id).ok_or_else(|| anyhow!("no connected browser '{id}' (connected: {})", ids()))?,
        (None, 1) => &all[0],
        (None, _) => bail!("several browsers are connected ({}); pass `browser` to choose one", ids()),
    };
    Connection::connect(&chosen.socket).await
}

async fn probe(path: &Path) -> io::Result<Hello> {
    let attempt = async {
        let stream = UnixStream::connect(path).await?;
        read_hello(&mut BufReader::new(stream)).await
    };
    tokio::time::timeout(HELLO_TIMEOUT, attempt).await.unwrap_or_else(|_| Err(io::ErrorKind::TimedOut.into()))
}

async fn read_hello<R: tokio::io::AsyncBufRead + Unpin>(r: &mut R) -> io::Result<Hello> {
    let line = read_line_limited(r, MAX_LINE).await?.ok_or(io::ErrorKind::UnexpectedEof)?;
    let value: Value = serde_json::from_str(&line).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    Hello::from_value(&value).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))
}

/// An open connection to one browser's extension.
pub struct Connection {
    hello: Hello,
    /// Fields added to every request (who is asking, and the user's policy).
    extra: Option<Value>,
    writer: Mutex<OwnedWriteHalf>,
    pending: Pending,
    next_id: AtomicU64,
    reader: JoinHandle<()>,
}

impl Connection {
    pub async fn connect(socket: &Path) -> Result<Self> {
        let stream = UnixStream::connect(socket).await?;
        let (rd, writer) = stream.into_split();
        let mut lines = BufReader::new(rd);
        let hello = tokio::time::timeout(HELLO_TIMEOUT, read_hello(&mut lines))
            .await
            .map_err(|_| anyhow!("the browser host did not say hello"))??;
        let pending: Pending = Default::default();
        let reader = tokio::spawn(read_responses(lines, pending.clone()));
        Ok(Self { hello, extra: None, writer: Mutex::new(writer), pending, next_id: AtomicU64::new(1), reader })
    }

    pub fn hello(&self) -> &Hello {
        &self.hello
    }

    /// Attach fields (for example `agent` and `policy`) to every request.
    pub fn with_context(mut self, extra: Value) -> Self {
        self.extra = Some(extra);
        self
    }

    /// Send a request and wait for its response. A browser-side failure comes
    /// back as a [`ProtoError`] inside the `anyhow::Error`.
    pub async fn request(&self, method: &str, params: Value, timeout: Duration) -> Result<Value> {
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        let (tx, rx) = oneshot::channel();
        self.pending.lock().unwrap().insert(id, tx);

        let mut msg = proto::request(id, method, params);
        if let Some(Value::Object(extra)) = &self.extra {
            for (k, v) in extra {
                if !matches!(k.as_str(), "type" | "id" | "method" | "params") {
                    msg[k] = v.clone();
                }
            }
        }
        let line = msg.to_string();
        let sent = async {
            let mut w = self.writer.lock().await;
            w.write_all(line.as_bytes()).await?;
            w.write_all(b"\n").await?;
            w.flush().await
        }
        .await;
        if let Err(e) = sent {
            self.pending.lock().unwrap().remove(&id);
            bail!(ProtoError::new("disconnected", format!("could not reach the browser: {e}")));
        }

        match tokio::time::timeout(timeout, rx).await {
            Ok(Ok(reply)) => Ok(reply?),
            Ok(Err(_)) => bail!(ProtoError::new("disconnected", "the browser extension went away")),
            Err(_) => {
                self.pending.lock().unwrap().remove(&id);
                bail!(ProtoError::new("timeout", format!("no response from the browser within {}s", timeout.as_secs())))
            }
        }
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        self.reader.abort();
    }
}

async fn read_responses(mut lines: BufReader<OwnedReadHalf>, pending: Pending) {
    while let Ok(Some(line)) = read_line_limited(&mut lines, MAX_RESPONSE_LINE).await {
        let Ok(msg) = serde_json::from_str::<Value>(&line) else { continue };
        if msg.get("type").and_then(Value::as_str) != Some("response") {
            continue;
        }
        let Some(id) = msg.get("id").and_then(Value::as_u64) else { continue };
        let Some(tx) = pending.lock().unwrap().remove(&id) else { continue };
        let reply = match msg.get("error") {
            Some(e) if !e.is_null() => Err(serde_json::from_value::<ProtoError>(e.clone())
                .unwrap_or_else(|_| ProtoError::new("internal", "malformed error from the browser"))),
            _ => Ok(msg.get("result").cloned().unwrap_or(Value::Null)),
        };
        let _ = tx.send(reply);
    }
    // Connection over: dropping the senders wakes every waiting request.
    pending.lock().unwrap().clear();
}
