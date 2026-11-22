//! Connects a running App to the MCP bridge so agents can read its capability catalog and invoke
//! capabilities.
//!
//! [`AgentLink`] is an ordinary module. Its `First` system reads the bridge's requests and queues
//! them at the invoke boundary (`luna_app::invoke_async`), which hands it each result as the
//! host sees it (`ModuleContext::on_queued_result`); its `Last` system sends project file changes
//! and the replies they precede. Capabilities never run concurrently with the schedule, and any host that calls
//! `App::update` (the platform runner, `luna_app_update` from C) serves agents.

// Without `module`, code only the module runs is unused.
#![cfg_attr(not(feature = "module"), allow(dead_code, unused_imports))]

pub mod protocol;

#[cfg(not(target_arch = "wasm32"))]
#[path = "native.rs"]
mod transport;
#[cfg(target_arch = "wasm32")]
#[path = "web.rs"]
mod transport;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use luna_app::{
    AGENT_LINK_ORIGIN, CapError, CapabilityDesc, Effects, Example, Module, ModuleContext,
    ModuleError, ModuleManifest, ProjectFileChanged, catalog_async, catalog_version,
    invoke_async_from,
};
use luna_ecs::{Component, Event as RegistryEvent, EventCursor, Registry, Stage, Symbol};
use serde_json::{Value, json};

use protocol::Request;

pub const MODULE: &str = AGENT_LINK_ORIGIN;
pub const DEFAULT_PORT: u16 = 7710;

/// The module that keeps a WebSocket link to the bridge at `ws://127.0.0.1:<port>` while enabled,
/// reconnecting with backoff whenever the bridge is not there.
pub struct AgentLink {
    pub port: u16,
}

impl Default for AgentLink {
    /// Port 7710; a web build takes `?luna_mcp=<port>` from its page URL instead when present.
    fn default() -> Self {
        AgentLink {
            port: transport::default_port(),
        }
    }
}

/// What the transport reports; the `u64` numbers the connection, so traffic of a closed
/// connection is never mixed into a newer one.
pub(crate) enum Event {
    Connected(u64),
    Message(u64, String),
    Disconnected(u64),
}

/// The module's cache, shared by its systems and capability; dropping the last of them (when
/// the module unloads) closes the link.
struct Link {
    url: String,
    transport: transport::Transport,
    conn: Mutex<Conn>,
}

struct Conn {
    current: Option<u64>,
    /// The catalog version the bridge last heard about.
    sent_version: u64,
    /// Queued requests by ticket: the connection and JSON-RPC id to answer, and whether the
    /// catalog was asked for (an invocation's output is wrapped as `{value}`).
    pending: HashMap<u64, (u64, Value, bool)>,
    changes: EventCursor,
    replies: Vec<String>,
}

#[cfg(feature = "module")]
impl Module for AgentLink {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new(MODULE, env!("CARGO_PKG_VERSION"))
            .docs_dir("crates/luna-agent-link/docs")
    }

    fn docs(&self) -> Vec<luna_app::DocFile> {
        luna_app::doc_files!("crates/luna-agent-link/docs")
    }

    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        let url = format!("ws://127.0.0.1:{}", self.port);
        let registry = ctx.registry();
        let changes = registry.channel_id(ProjectFileChanged::NAME).unwrap();
        let link = Arc::new(Link {
            transport: transport::Transport::open(url.clone()),
            url,
            conn: Mutex::new(Conn {
                current: None,
                sent_version: 0,
                pending: HashMap::new(),
                changes: registry.channel_cursor(changes),
                replies: Vec::new(),
            }),
        });
        let l = link.clone();
        ctx.on_queued_result(move |ticket, result| answer(&l, ticket, result));
        let l = link.clone();
        ctx.capability(
            CapabilityDesc {
                title: "Agent link status".into(),
                summary: "Reports whether the engine is connected to the MCP bridge, and its URL."
                    .into(),
                keywords: ["agent", "mcp", "bridge", "link", "connection", "status"]
                    .map(String::from)
                    .to_vec(),
                output_schema: Some(json!({ "type": "object", "properties": {
                    "connected": { "type": "boolean" }, "url": { "type": "string" } } })),
                idempotent: true,
                examples: vec![Example::new(json!({}), "is the engine connected?")],
                ..CapabilityDesc::new("agent_link.get", Effects::ReadOnly)
            },
            move |_, _| {
                let connected = l.conn.lock().unwrap().current.is_some();
                Ok(json!({ "connected": connected, "url": l.url }))
            },
        )?;
        let l = link.clone();
        ctx.add_system(Stage::First, "luna.agent_link.receive", move |w| {
            receive(&l, w)
        });
        ctx.add_system(Stage::Last, "luna.agent_link.reply", move |w| {
            reply(&link, w)
        });
        Ok(())
    }
}

/// Takes what the bridge sent since the last frame: greets new connections and queues requests.
fn receive(link: &Link, registry: &mut Registry) {
    let mut conn = link.conn.lock().unwrap();
    for event in link.transport.poll() {
        match event {
            Event::Connected(c) => {
                conn.current = Some(c);
                conn.sent_version = catalog_version(registry);
                conn.pending.clear();
                conn.replies.clear();
                let hello = protocol::hello(conn.sent_version);
                link.transport.send(c, hello.to_string());
            }
            Event::Disconnected(c) => {
                if conn.current == Some(c) {
                    conn.current = None;
                    conn.pending.clear();
                    conn.replies.clear();
                }
            }
            Event::Message(c, text) => {
                if conn.current != Some(c) {
                    continue;
                }
                let Ok(msg) = serde_json::from_str::<Value>(&text) else {
                    continue;
                };
                let Some((id, request)) = protocol::request(&msg) else {
                    continue;
                };
                let queued = request.and_then(|r| {
                    let catalog = r == Request::Catalog;
                    let ticket = match r {
                        Request::Catalog => catalog_async(registry),
                        Request::Invoke { id, args } => {
                            invoke_async_from(registry, &id, args, MODULE)
                        }
                    };
                    ticket
                        .map(|t| (t, catalog))
                        .map_err(|e| protocol::rpc_error(&e))
                });
                match queued {
                    Ok((ticket, catalog)) => {
                        conn.pending.insert(ticket, (c, id, catalog));
                    }
                    Err(e) => link
                        .transport
                        .send(c, protocol::reply(&id, Err(e)).to_string()),
                }
            }
        }
    }
}

/// Answers the request queued as `ticket`, when it is the link's, with its result as the host
/// sees it.
fn answer(link: &Link, ticket: u64, result: &Result<Value, CapError>) {
    let mut conn = link.conn.lock().unwrap();
    let Some((c, id, catalog)) = conn.pending.remove(&ticket) else {
        return;
    };
    if conn.current != Some(c) {
        return;
    }
    let result = match result {
        Ok(v) if catalog => Ok(v.clone()),
        Ok(v) => Ok(json!({ "value": v })),
        Err(e) => Err(protocol::rpc_error(e)),
    };
    conn.replies.push(protocol::reply(&id, result).to_string());
}

/// Sends project changes before replies from the preceding invoke boundary.
fn reply(link: &Link, registry: &mut Registry) {
    let mut conn = link.conn.lock().unwrap();
    let Some(c) = conn.current else {
        return;
    };
    let events = match registry.read_events(&mut conn.changes) {
        Ok(events) => events,
        Err(missed) => {
            link.transport
                .send(c, protocol::file_changes_lost(missed.lost).to_string());
            registry
                .read_events(&mut conn.changes)
                .expect("the cursor is at the oldest event")
        }
    };
    for message in events.filter_map(|event| change_message(registry, event)) {
        link.transport
            .send(c, protocol::file_changed(&message).to_string());
    }
    for message in conn.replies.drain(..) {
        link.transport.send(c, message);
    }
    let version = catalog_version(registry);
    if conn.sent_version != version {
        conn.sent_version = version;
        link.transport
            .send(c, protocol::catalog_changed(version).to_string());
    }
}

fn change_message(registry: &Registry, event: RegistryEvent<'_>) -> Option<String> {
    let body = serde_json::from_slice::<Value>(event.payload).ok()?;
    let path = body["path"].as_str()?;
    let author = u32::from_ne_bytes(event.record.try_into().ok()?);
    let changed = match registry.symbol_name(Symbol(author))? {
        "disk" => format!("{path} changed on disk."),
        name => format!("{path} changed by {name}."),
    };
    Some(match body["reloaded"].as_str() {
        Some(target) if path == target => format!("{changed} The file was reloaded."),
        Some(target) => format!("{changed} Reloaded {target}."),
        None => changed,
    })
}
