//! The native-messaging host: the process a browser spawns for the extension.
//!
//! stdout carries the native-messaging protocol, so nothing else may ever be
//! printed there; diagnostics go to stderr.
//!
//! The host waits for the extension's `hello`, then listens on a Unix socket
//! and relays between that socket's clients and the extension. Client request
//! ids are rewritten to host-unique ids on the way out and restored on the
//! way back, so several clients can share one browser.

use std::collections::HashMap;
use std::os::unix::fs::PermissionsExt as _;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use anyhow::{Context as _, Result};
use serde_json::Value;
use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt as _, BufReader};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::{Mutex, mpsc};

use crate::proto::{self, Hello};
use crate::wire::{MAX_LINE, read_frame, read_line_limited, write_frame};

type Tx = mpsc::UnboundedSender<String>;
type Out = Box<dyn AsyncWrite + Send + Unpin>;

struct Shared {
    hello: Hello,
    out: Mutex<Out>,
    /// Host request id -> (client, the client's own id).
    pending: std::sync::Mutex<HashMap<u64, (Tx, u64)>>,
    clients: std::sync::Mutex<Vec<Tx>>,
    next_id: AtomicU64,
}

struct SocketGuard(PathBuf);

impl Drop for SocketGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Whether the arguments say a browser launched us as a native-messaging host.
/// Chromium browsers pass the calling extension's origin
/// (`chrome-extension://<id>/`); Firefox passes the host manifest's path and
/// the add-on id. `browser-host` starts it by hand.
pub fn is_launch(args: &[String]) -> bool {
    args.first().is_some_and(|a| {
        a == "browser-host"
            || a.starts_with("chrome-extension://")
            || (a.ends_with(".json") && a.contains("native-messaging-hosts"))
    })
}

/// Run as the process the browser launched: stdin/stdout are the extension.
pub async fn run() -> Result<()> {
    serve(tokio::io::stdin(), tokio::io::stdout(), beeust_config::browser_socket_dir()).await
}

/// Serve until the extension side closes. `dir` is where the socket goes.
pub async fn serve<R, W>(mut input: R, mut output: W, dir: PathBuf) -> Result<()>
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Send + Unpin + 'static,
{
    let mut hello = loop {
        let Some(frame) = read_frame(&mut input).await.context("reading from the browser")? else {
            return Ok(());
        };
        match serde_json::from_slice::<Value>(&frame).map_err(anyhow::Error::from).and_then(|v| Hello::from_value(&v)) {
            Ok(h) => break h,
            Err(e) => eprintln!("beeust browser host: {e:#}"),
        }
    };
    hello.host_pid = Some(std::process::id());

    // Tell the extension who it is talking to, so its popup can show the
    // app's version and notice a mismatch. Old extensions ignore unknown types.
    let welcome = serde_json::json!({
        "type": "welcome",
        "host_version": env!("CARGO_PKG_VERSION"),
        "protocol": proto::PROTOCOL_VERSION,
    });
    write_frame(&mut output, welcome.to_string().as_bytes()).await.context("writing to the browser")?;

    std::fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700))?;
    let path = dir.join(format!("{}-{}.sock", proto::safe_name(&hello.browser.name), std::process::id()));
    let _ = std::fs::remove_file(&path);
    let listener = UnixListener::bind(&path).with_context(|| format!("binding {}", path.display()))?;
    let _guard = SocketGuard(path.clone());
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;

    let shared = Arc::new(Shared {
        hello,
        out: Mutex::new(Box::new(output)),
        pending: Default::default(),
        clients: Default::default(),
        next_id: AtomicU64::new(1),
    });

    let accept = {
        let shared = shared.clone();
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                tokio::spawn(serve_client(stream, shared.clone()));
            }
        })
    };

    let result = relay_from_extension(&mut input, &shared).await;
    accept.abort();
    result
}

async fn relay_from_extension<R: AsyncRead + Unpin>(input: &mut R, shared: &Arc<Shared>) -> Result<()> {
    while let Some(frame) = read_frame(input).await.context("reading from the browser")? {
        let Ok(mut msg) = serde_json::from_slice::<Value>(&frame) else {
            eprintln!("beeust browser host: dropping a message that is not JSON");
            continue;
        };
        match msg.get("type").and_then(Value::as_str) {
            Some("response") => {
                let Some(gid) = msg.get("id").and_then(Value::as_u64) else { continue };
                let entry = shared.pending.lock().unwrap().remove(&gid);
                if let Some((tx, client_id)) = entry {
                    msg["id"] = client_id.into();
                    let _ = tx.send(msg.to_string());
                }
            }
            Some("event") => {
                let line = msg.to_string();
                shared.clients.lock().unwrap().retain(|tx| tx.send(line.clone()).is_ok());
            }
            // A second hello or an unknown type: ignored, per the compatibility rules.
            _ => {}
        }
    }
    Ok(())
}

async fn serve_client(stream: UnixStream, shared: Arc<Shared>) {
    let (rd, mut wr) = stream.into_split();
    let (tx, mut rx) = mpsc::unbounded_channel::<String>();
    let _ = tx.send(shared.hello.to_value().to_string());
    shared.clients.lock().unwrap().push(tx.clone());

    let writer = tokio::spawn(async move {
        while let Some(line) = rx.recv().await {
            if wr.write_all(line.as_bytes()).await.is_err() || wr.write_all(b"\n").await.is_err() {
                break;
            }
        }
    });

    let mut lines = BufReader::new(rd);
    while let Ok(Some(line)) = read_line_limited(&mut lines, MAX_LINE).await {
        let Ok(msg) = serde_json::from_str::<Value>(&line) else { continue };
        if msg.get("type").and_then(Value::as_str) != Some("request") {
            continue;
        }
        let Some(id) = msg.get("id").and_then(Value::as_u64) else { continue };
        let Some(method) = msg.get("method").and_then(Value::as_str) else {
            let _ = tx.send(proto::error_response(id, "invalid_params", "request has no method").to_string());
            continue;
        };
        let _ = method;

        let gid = shared.next_id.fetch_add(1, Ordering::SeqCst);
        shared.pending.lock().unwrap().insert(gid, (tx.clone(), id));
        // Forward the request as sent (the agent and policy fields ride along);
        // only the id is replaced by the host-unique one.
        let mut fwd = msg;
        fwd["id"] = gid.into();
        let frame = fwd.to_string();
        let sent = write_frame(&mut *shared.out.lock().await, frame.as_bytes()).await;
        if let Err(e) = sent {
            shared.pending.lock().unwrap().remove(&gid);
            let code = if e.kind() == std::io::ErrorKind::InvalidData { "invalid_params" } else { "disconnected" };
            let _ = tx.send(proto::error_response(id, code, &e.to_string()).to_string());
        }
    }

    shared.clients.lock().unwrap().retain(|t| !t.same_channel(&tx));
    shared.pending.lock().unwrap().retain(|_, (t, _)| !t.same_channel(&tx));
    writer.abort();
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use serde_json::json;
    use tokio::io::duplex;

    use super::*;
    use crate::client::Connection;
    use crate::wire::write_frame;

    fn hello() -> Value {
        json!({
            "type": "hello", "protocol": 1,
            "browser": { "name": "Chrome", "version": "1" },
            "extension": { "id": "x", "version": "0" },
            "capabilities": ["ping"]
        })
    }

    async fn wait_for_socket(dir: &std::path::Path) -> PathBuf {
        for _ in 0..100 {
            if let Some(p) = std::fs::read_dir(dir).ok().and_then(|d| d.flatten().map(|e| e.path()).next()) {
                return p;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("host never created its socket");
    }

    #[tokio::test]
    async fn routes_each_response_to_its_own_client_and_cleans_up() {
        let dir = std::env::temp_dir().join(format!("beeust-host-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (mut ext_tx, host_in) = duplex(1 << 16);
        let (host_out, mut ext_rx) = duplex(1 << 16);
        let host = tokio::spawn(serve(host_in, host_out, dir.clone()));

        write_frame(&mut ext_tx, hello().to_string().as_bytes()).await.unwrap();
        let welcome: Value = serde_json::from_slice(&read_frame(&mut ext_rx).await.unwrap().unwrap()).unwrap();
        assert_eq!(welcome["type"], "welcome");
        assert_eq!(welcome["host_version"], env!("CARGO_PKG_VERSION"));
        assert_eq!(welcome["protocol"], 1);
        let sock = wait_for_socket(&dir).await;
        assert!(sock.file_name().unwrap().to_str().unwrap().starts_with("chrome-"));

        let a = Connection::connect(&sock).await.unwrap();
        let b = Connection::connect(&sock).await.unwrap();
        assert!(a.hello().supports("ping") && a.hello().host_pid.is_some());

        // Fake extension: echo each request's `n` back as the result.
        let ext = tokio::spawn(async move {
            for _ in 0..2 {
                let frame = read_frame(&mut ext_rx).await.unwrap().unwrap();
                let req: Value = serde_json::from_slice(&frame).unwrap();
                let reply = json!({ "type": "response", "id": req["id"], "result": { "n": req["params"]["n"] } });
                write_frame(&mut ext_tx, reply.to_string().as_bytes()).await.unwrap();
            }
            ext_tx // keep the pipe open until the test is done
        });

        // Both clients use their own id 1; the host must keep them apart.
        let t = Duration::from_secs(2);
        let (ra, rb) = tokio::join!(a.request("ping", json!({ "n": 10 }), t), b.request("ping", json!({ "n": 20 }), t));
        assert_eq!(ra.unwrap(), json!({ "n": 10 }));
        assert_eq!(rb.unwrap(), json!({ "n": 20 }));

        // Closing the extension side ends the host and removes the socket.
        drop(ext.await.unwrap());
        host.await.unwrap().unwrap();
        assert!(!sock.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn error_responses_reach_the_client() {
        let dir = std::env::temp_dir().join(format!("beeust-host-test-err-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (mut ext_tx, host_in) = duplex(1 << 16);
        let (host_out, mut ext_rx) = duplex(1 << 16);
        let host = tokio::spawn(serve(host_in, host_out, dir.clone()));
        write_frame(&mut ext_tx, hello().to_string().as_bytes()).await.unwrap();
        let _welcome = read_frame(&mut ext_rx).await.unwrap().unwrap();
        let sock = wait_for_socket(&dir).await;
        let c = Connection::connect(&sock).await.unwrap();

        let ext = tokio::spawn(async move {
            let frame = read_frame(&mut ext_rx).await.unwrap().unwrap();
            let req: Value = serde_json::from_slice(&frame).unwrap();
            let reply = proto::error_response(req["id"].as_u64().unwrap(), "unsupported", "no such method");
            write_frame(&mut ext_tx, reply.to_string().as_bytes()).await.unwrap();
            ext_tx
        });
        let err = c.request("nope", Value::Null, Duration::from_secs(2)).await.unwrap_err();
        assert_eq!(err.to_string(), "unsupported: no such method");

        drop(ext.await.unwrap());
        host.await.unwrap().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
