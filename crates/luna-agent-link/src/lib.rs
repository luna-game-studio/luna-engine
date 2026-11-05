//! Connects a running App to the MCP bridge so agents can read its capability catalog and invoke
//! capabilities.
//!
//! Enable [`AgentLink`] like any module, then call [`pump`] once per frame from the thread that
//! owns the App (after `App::update`). Bridge requests are queued by the transport and only run
//! inside `pump`, so capabilities never run concurrently with the schedule.

pub mod protocol;

#[cfg(not(target_arch = "wasm32"))]
#[path = "native.rs"]
mod transport;
#[cfg(target_arch = "wasm32")]
#[path = "web.rs"]
mod transport;

use std::sync::{Arc, Mutex};

use luna_app::{
    App, CapError, CapabilityDesc, Effects, Example, Module, ModuleContext, ModuleError,
    ModuleManifest,
};
use luna_ecs::World;
use serde_json::{Value, json};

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

/// Lives in the World as a resource while the module is enabled; dropping it closes the link.
struct Link {
    url: String,
    transport: transport::Transport,
    conn: Mutex<Conn>,
}

#[derive(Default)]
struct Conn {
    current: Option<u64>,
    /// The catalog version the bridge last heard about.
    sent_version: u64,
}

impl Module for AgentLink {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new(MODULE, env!("CARGO_PKG_VERSION"), &[])
    }

    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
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
                ..CapabilityDesc::new("agent_link.status", Effects::ReadOnly)
            },
            status,
        )?;
        let url = format!("ws://127.0.0.1:{}", self.port);
        let link = Link {
            transport: transport::Transport::open(url.clone()),
            url,
            conn: Mutex::default(),
        };
        ctx.world().insert_resource(Arc::new(link));
        Ok(())
    }

    fn unload(&mut self, world: &mut World) {
        world.remove_resource::<Arc<Link>>();
    }
}

fn status(app: &mut App, _: Value) -> Result<Value, CapError> {
    let link = app
        .world
        .resource::<Arc<Link>>()
        .ok_or_else(|| CapError::Failed("the agent link is not running".into()))?;
    let connected = link.conn.lock().unwrap().current.is_some();
    Ok(json!({ "connected": connected, "url": link.url }))
}

/// Answers what the bridge sent since the last call and tells it when the catalog changed.
/// Does nothing while the module is disabled.
pub fn pump(app: &mut App) {
    let Some(link) = app.world.resource::<Arc<Link>>().cloned() else {
        return;
    };
    for event in link.transport.poll() {
        // A capability run below may have disabled this module.
        if !app
            .world
            .resource::<Arc<Link>>()
            .is_some_and(|l| Arc::ptr_eq(l, &link))
        {
            return;
        }
        match event {
            Event::Connected(c) => {
                *link.conn.lock().unwrap() = Conn {
                    current: Some(c),
                    sent_version: app.catalog_version(),
                };
                link.transport.send(c, protocol::hello(app).to_string());
            }
            Event::Disconnected(c) => {
                let mut conn = link.conn.lock().unwrap();
                if conn.current == Some(c) {
                    conn.current = None;
                }
            }
            Event::Message(c, text) => {
                if link.conn.lock().unwrap().current != Some(c) {
                    continue;
                }
                let Ok(msg) = serde_json::from_str::<Value>(&text) else {
                    continue;
                };
                if let Some(reply) = protocol::handle(app, &msg) {
                    link.transport.send(c, reply.to_string());
                }
            }
        }
    }
    let version = app.catalog_version();
    let mut conn = link.conn.lock().unwrap();
    if let Some(c) = conn.current
        && conn.sent_version != version
    {
        conn.sent_version = version;
        link.transport
            .send(c, protocol::catalog_changed(version).to_string());
    }
}
