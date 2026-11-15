//! Connects a running App to the MCP bridge so agents can read its capability catalog and invoke
//! capabilities.
//!
//! [`AgentLink`] is an ordinary module. Its `First` system reads the bridge's requests and queues
//! them at the invoke boundary (`luna_app::invoke_async`); its `Last` system sends the results
//! that arrived from the previous boundary and tells the bridge when the catalog changed. So
//! capabilities never run concurrently with the schedule, and any host that calls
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
    CapError, CapabilityDesc, Effects, Example, InvokeResult, Module, ModuleContext, ModuleError,
    ModuleManifest, catalog_async, catalog_version, invoke_async, invoke_result,
};
use luna_ecs::{Component, EventCursor, Registry, Stage};
use serde_json::{Value, json};

use protocol::Request;

pub const MODULE: &str = "luna.agent_link";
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
    results: EventCursor,
}

#[cfg(feature = "module")]
impl Module for AgentLink {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new(MODULE, env!("CARGO_PKG_VERSION"))
            .docs_dir("crates/luna-agent-link/docs")
    }

    fn docs(&self) -> Vec<luna_app::DocFile> {
        let mut files = luna_app::doc_files!("crates/luna-agent-link/docs/connect.md",);
        files.push((
            "crates/luna-agent-link/docs/agent_link.luna",
            include_str!("../docs/agent_link.luna"),
        ));
        files
    }

    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        let url = format!("ws://127.0.0.1:{}", self.port);
        let registry = ctx.registry();
        let results = registry.channel_id(InvokeResult::NAME).unwrap();
        let link = Arc::new(Link {
            transport: transport::Transport::open(url.clone()),
            url,
            conn: Mutex::new(Conn {
                current: None,
                sent_version: 0,
                pending: HashMap::new(),
                results: registry.channel_cursor(results),
            }),
        });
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
                let hello = protocol::hello(conn.sent_version);
                link.transport.send(c, hello.to_string());
            }
            Event::Disconnected(c) => {
                if conn.current == Some(c) {
                    conn.current = None;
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
                        Request::Invoke { id, args } => invoke_async(registry, &id, args),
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

/// Answers the requests whose results arrived and announces a changed catalog.
fn reply(link: &Link, registry: &mut Registry) {
    let mut conn = link.conn.lock().unwrap();
    let results: Vec<(u64, Result<Value, CapError>)> = loop {
        match registry.read_events(&mut conn.results) {
            Ok(events) => break events.map(|e| invoke_result(&e)).collect(),
            Err(m) => eprintln!("the agent link missed {} invocation results", m.lost),
        }
    };
    for (ticket, result) in results {
        let Some((c, id, catalog)) = conn.pending.remove(&ticket) else {
            continue;
        };
        if conn.current != Some(c) {
            continue;
        }
        let result = match result {
            Ok(v) if catalog => Ok(v),
            Ok(v) => Ok(json!({ "value": v })),
            Err(e) => Err(protocol::rpc_error(&e)),
        };
        link.transport
            .send(c, protocol::reply(&id, result).to_string());
    }
    let version = catalog_version(registry);
    if let Some(c) = conn.current
        && conn.sent_version != version
    {
        conn.sent_version = version;
        link.transport
            .send(c, protocol::catalog_changed(version).to_string());
    }
}
