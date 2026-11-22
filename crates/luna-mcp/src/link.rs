//! The engine link: a WebSocket server on 127.0.0.1 that running engines connect to.
//! JSON-RPC 2.0, one message per text frame. The engine sends `hello`, `catalog_changed` and `file_changed`
//! notifications; the bridge sends `catalog` and `invoke` requests.

use std::collections::{HashMap, VecDeque};
use std::fmt;
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, oneshot, watch};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::handshake::server::{ErrorResponse, Request, Response};
use tokio_tungstenite::tungstenite::http::StatusCode;

use luna_app::CapabilityDesc;

pub const DEFAULT_PORT: u16 = 7710;

/// Browser origins allowed by default; `:*` means any port. Native engines send no Origin.
pub const DEFAULT_ORIGINS: [&str; 4] = [
    "http://localhost:*",
    "http://127.0.0.1:*",
    "https://localhost:*",
    "https://127.0.0.1:*",
];

pub struct LinkConfig {
    /// 0 picks a free port.
    pub port: u16,
    pub allowed_origins: Vec<String>,
    pub invoke_timeout: Duration,
}

impl Default for LinkConfig {
    fn default() -> Self {
        LinkConfig {
            port: DEFAULT_PORT,
            allowed_origins: DEFAULT_ORIGINS.map(String::from).to_vec(),
            invoke_timeout: Duration::from_secs(30),
        }
    }
}

#[derive(Debug)]
pub struct Catalog {
    pub version: u64,
    pub capabilities: Vec<CapabilityDesc>,
}

#[derive(Debug)]
pub enum InvokeError {
    NoEngine,
    Timeout(Duration),
    Disconnected,
    Engine {
        code: i64,
        message: String,
        data: Option<Value>,
    },
}

impl fmt::Display for InvokeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            InvokeError::NoEngine => write!(f, "no engine connected"),
            InvokeError::Timeout(t) => {
                write!(f, "the engine did not answer within {}s", t.as_secs_f32())
            }
            InvokeError::Disconnected => write!(f, "the engine disconnected before answering"),
            InvokeError::Engine { code, message, .. } => write!(f, "{message} (code {code})"),
        }
    }
}

/// Handle to the engine link server. Cheap to clone.
#[derive(Clone)]
pub struct EngineLink {
    shared: Arc<Shared>,
    addr: SocketAddr,
}

struct Shared {
    allowed_origins: Vec<String>,
    invoke_timeout: Duration,
    /// The newest engine that said `hello`.
    current: Mutex<Option<Arc<Conn>>>,
    catalog: watch::Sender<Option<Arc<Catalog>>>,
    next_conn: AtomicU64,
}

struct Conn {
    id: u64,
    out: mpsc::UnboundedSender<Message>,
    pending: Mutex<HashMap<u64, Pending>>,
    next_request: AtomicU64,
}

type Reply = (Result<Value, InvokeError>, FileChanges);

struct Pending {
    tx: oneshot::Sender<Reply>,
    file_changes: bool,
}

#[derive(Default)]
struct FileChanges {
    messages: VecDeque<String>,
    lost: u64,
}

impl FileChanges {
    fn push(&mut self, params: &Value) {
        self.lost = self
            .lost
            .saturating_add(params["lost"].as_u64().unwrap_or(0));
        if let Some(message) = params["message"].as_str() {
            if self.messages.len() == 128 {
                self.messages.pop_front();
                self.lost = self.lost.saturating_add(1);
            }
            self.messages.push_back(message.to_string());
        }
    }

    fn into_messages(self) -> Vec<String> {
        (self.lost > 0)
            .then(|| {
                format!(
                    "{} earlier project file change notices were dropped.",
                    self.lost
                )
            })
            .into_iter()
            .chain(self.messages)
            .collect()
    }
}

impl EngineLink {
    pub async fn bind(config: LinkConfig) -> std::io::Result<EngineLink> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, config.port)).await?;
        let addr = listener.local_addr()?;
        let shared = Arc::new(Shared {
            allowed_origins: config.allowed_origins,
            invoke_timeout: config.invoke_timeout,
            current: Mutex::new(None),
            catalog: watch::Sender::new(None),
            next_conn: AtomicU64::new(1),
        });
        let accept = shared.clone();
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                tokio::spawn(serve_connection(accept.clone(), stream));
            }
        });
        Ok(EngineLink { shared, addr })
    }

    pub fn local_addr(&self) -> SocketAddr {
        self.addr
    }

    /// The current engine's catalog; `None` while no engine is connected or it is still loading.
    pub fn catalog(&self) -> Option<Arc<Catalog>> {
        self.shared.catalog.borrow().clone()
    }

    pub fn watch_catalog(&self) -> watch::Receiver<Option<Arc<Catalog>>> {
        self.shared.catalog.subscribe()
    }

    /// Runs a Capability on the current engine and returns its output value.
    pub async fn invoke(&self, id: &str, args: Value) -> Result<Value, InvokeError> {
        let conn = self.connection()?;
        self.invoke_on(&conn, id, args, false).await.0
    }

    pub(crate) async fn invoke_with_file_changes(
        &self,
        id: &str,
        args: Value,
    ) -> (Result<Value, InvokeError>, Vec<String>) {
        let conn = match self.connection() {
            Ok(conn) => conn,
            Err(err) => return (Err(err), Vec::new()),
        };
        let (result, changes) = self.invoke_on(&conn, id, args, true).await;
        (result, changes.into_messages())
    }

    fn connection(&self) -> Result<Arc<Conn>, InvokeError> {
        self.shared
            .current
            .lock()
            .unwrap()
            .clone()
            .ok_or(InvokeError::NoEngine)
    }

    async fn invoke_on(&self, conn: &Conn, id: &str, args: Value, file_changes: bool) -> Reply {
        let (result, changes) = conn
            .request(
                "invoke",
                json!({"id": id, "args": args}),
                self.shared.invoke_timeout,
                file_changes,
            )
            .await;
        let output = result.map(|r| r.get("value").cloned().unwrap_or(Value::Null));
        (output, changes)
    }
}

impl Shared {
    fn is_current(&self, conn: &Conn) -> bool {
        self.current
            .lock()
            .unwrap()
            .as_ref()
            .is_some_and(|c| c.id == conn.id)
    }
}

impl Conn {
    async fn request(
        &self,
        method: &str,
        params: Value,
        timeout: Duration,
        file_changes: bool,
    ) -> Reply {
        let id = self.next_request.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        self.pending
            .lock()
            .unwrap()
            .insert(id, Pending { tx, file_changes });
        let msg = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        if self.out.send(Message::text(msg.to_string())).is_err() {
            self.pending.lock().unwrap().remove(&id);
            return (Err(InvokeError::Disconnected), FileChanges::default());
        }
        match tokio::time::timeout(timeout, rx).await {
            Ok(Ok(result)) => result,
            Ok(Err(_)) => (Err(InvokeError::Disconnected), FileChanges::default()),
            Err(_) => {
                self.pending.lock().unwrap().remove(&id);
                (Err(InvokeError::Timeout(timeout)), FileChanges::default())
            }
        }
    }

    fn resolve(&self, msg: &Value, changes: &mut FileChanges) {
        let Some(id) = msg.get("id").and_then(Value::as_u64) else {
            return;
        };
        let Some(Pending { tx, file_changes }) = self.pending.lock().unwrap().remove(&id) else {
            return;
        };
        let result = match msg.get("error") {
            Some(e) => Err(InvokeError::Engine {
                code: e.get("code").and_then(Value::as_i64).unwrap_or(0),
                message: e
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("engine error")
                    .to_string(),
                data: e.get("data").cloned(),
            }),
            None => Ok(msg.get("result").cloned().unwrap_or(Value::Null)),
        };
        let notices = if file_changes {
            std::mem::take(changes)
        } else {
            FileChanges::default()
        };
        if let Err((_, notices)) = tx.send((result, notices))
            && file_changes
        {
            *changes = notices;
        }
    }
}

fn origin_allowed(origin: &str, allowed: &[String]) -> bool {
    allowed
        .iter()
        .any(|pattern| match pattern.strip_suffix(":*") {
            Some(base) => {
                origin == base
                    || origin
                        .strip_prefix(base)
                        .and_then(|rest| rest.strip_prefix(':'))
                        .is_some_and(|port| {
                            !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit())
                        })
            }
            None => origin == pattern,
        })
}

async fn serve_connection(shared: Arc<Shared>, stream: TcpStream) {
    // The error type is fixed by tungstenite's handshake callback.
    #[allow(clippy::result_large_err)]
    let check_origin = |req: &Request, resp: Response| -> Result<Response, ErrorResponse> {
        match req.headers().get("origin") {
            Some(origin)
                if !origin_allowed(origin.to_str().unwrap_or(""), &shared.allowed_origins) =>
            {
                let mut deny = ErrorResponse::new(Some("origin not allowed".into()));
                *deny.status_mut() = StatusCode::FORBIDDEN;
                Err(deny)
            }
            _ => Ok(resp),
        }
    };
    let Ok(ws) = tokio_tungstenite::accept_hdr_async(stream, check_origin).await else {
        return;
    };
    let (mut sink, mut incoming) = ws.split();
    let (out, mut outbox) = mpsc::unbounded_channel::<Message>();
    tokio::spawn(async move {
        while let Some(msg) = outbox.recv().await {
            let closing = matches!(msg, Message::Close(_));
            if sink.send(msg).await.is_err() || closing {
                break;
            }
        }
    });
    let conn = Arc::new(Conn {
        id: shared.next_conn.fetch_add(1, Ordering::Relaxed),
        out,
        pending: Mutex::new(HashMap::new()),
        next_request: AtomicU64::new(1),
    });
    let mut file_changes = FileChanges::default();

    while let Some(Ok(frame)) = incoming.next().await {
        let text = match frame {
            Message::Text(text) => text,
            Message::Close(_) => break,
            _ => continue,
        };
        let Ok(msg) = serde_json::from_str::<Value>(&text) else {
            continue;
        };
        match msg.get("method").and_then(Value::as_str) {
            Some("hello") => {
                let older = shared.current.lock().unwrap().replace(conn.clone());
                if let Some(older) = older {
                    let _ = older.out.send(Message::Close(None));
                }
                shared.catalog.send_replace(None);
                tokio::spawn(refresh_catalog(shared.clone(), conn.clone()));
            }
            Some("catalog_changed") if shared.is_current(&conn) => {
                tokio::spawn(refresh_catalog(shared.clone(), conn.clone()));
            }
            Some("file_changed") if shared.is_current(&conn) => {
                file_changes.push(&msg["params"]);
            }
            Some(_) => {}
            None => conn.resolve(&msg, &mut file_changes),
        }
    }

    {
        let mut current = shared.current.lock().unwrap();
        if current.as_ref().is_some_and(|c| c.id == conn.id) {
            *current = None;
            shared.catalog.send_replace(None);
        }
    }
    // Dropping the senders fails every in-flight request with `Disconnected`.
    conn.pending.lock().unwrap().clear();
}

#[derive(Deserialize)]
struct RawCatalog {
    version: u64,
    capabilities: Vec<Value>,
}

async fn refresh_catalog(shared: Arc<Shared>, conn: Arc<Conn>) {
    let (raw, _) = conn
        .request("catalog", json!({}), shared.invoke_timeout, false)
        .await;
    let raw = match raw {
        Ok(raw) => raw,
        Err(e) => return eprintln!("luna-mcp: catalog request failed: {e}"),
    };
    let raw: RawCatalog = match serde_json::from_value(raw) {
        Ok(raw) => raw,
        Err(e) => return eprintln!("luna-mcp: malformed catalog: {e}"),
    };
    let capabilities = raw
        .capabilities
        .into_iter()
        .filter_map(|c| {
            CapabilityDesc::from_json(&c)
                .map_err(|e| eprintln!("luna-mcp: skipping capability: {e}"))
                .ok()
        })
        .collect();
    if shared.is_current(&conn) {
        shared.catalog.send_replace(Some(Arc::new(Catalog {
            version: raw.version,
            capabilities,
        })));
    }
}
