#![allow(dead_code)]

use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use luna_app::CapabilityDesc;
use luna_mcp::link::{Catalog, EngineLink, LinkConfig};
use serde_json::{Value, json};
use tokio::sync::{Notify, mpsc};
use tokio_tungstenite::tungstenite::Message;

struct RendererStub;

impl luna_app::Module for RendererStub {
    fn manifest(&self) -> luna_app::ModuleManifest {
        luna_app::ModuleManifest::new("luna.renderer", "0.1.0")
    }
    fn load(&mut self, ctx: &mut luna_app::ModuleContext) -> Result<(), luna_app::ModuleError> {
        let caps = catalog_json();
        let view = caps
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == "render.debug_view.set");
        let mut desc = CapabilityDesc::from_json(view.unwrap()).unwrap();
        desc.aliases = vec!["render.debug_view".into()];
        ctx.capability(desc, |_, _| Ok(json!({})))
    }
}

struct UnitStub;

const MARCH: &str = r#"+++
id = "op.unit.march"
summary = "March a unit to a point."
refs = ["unit.spawn"]
+++

A unit walks to where it is sent.

1. Spawn it with `unit.spawn`.
2. Send it to the point.
"#;

/// The unit module's Chinese table, made from an older English text: its `source` is no hash
/// of the English above.
const MARCH_ZH: &str = r#"["op.unit.march"]
summary = "让单位行军到某一点。"
keywords = ["行军"]
source = "0000000000000000"
"#;

impl luna_app::Module for UnitStub {
    fn manifest(&self) -> luna_app::ModuleManifest {
        luna_app::ModuleManifest::new("game.unit", "0.1.0").docs_dir("crates/game-unit/docs")
    }
    fn docs(&self) -> Vec<luna_app::DocFile> {
        vec![
            ("crates/game-unit/docs/march.md", MARCH),
            ("crates/game-unit/docs/zh-CN.docs.toml", MARCH_ZH),
        ]
    }
    fn load(&mut self, ctx: &mut luna_app::ModuleContext) -> Result<(), luna_app::ModuleError> {
        for c in catalog_json().as_array().unwrap() {
            if c["module"] == "game.unit" {
                let desc = CapabilityDesc::from_json(c).unwrap();
                ctx.capability(desc, |_, _| Ok(json!({})))?;
            }
        }
        Ok(())
    }
}

/// Module `game.depot`, with capability `depot.stock`; the docs App disables it.
struct DepotStub;

impl luna_app::Module for DepotStub {
    fn manifest(&self) -> luna_app::ModuleManifest {
        luna_app::ModuleManifest::new("game.depot", "0.1.0")
    }
    fn load(&mut self, ctx: &mut luna_app::ModuleContext) -> Result<(), luna_app::ModuleError> {
        let desc = CapabilityDesc {
            summary: "Stock the depot with crates.".into(),
            ..CapabilityDesc::new("depot.stock", luna_app::Effects::Mutating)
        };
        ctx.capability(desc, |_, _| Ok(json!({})))
    }
}

/// Module `game.archive`, which serves the docs of module `game.gone`, not loaded: its
/// capability `gone.fetch`.
struct ArchiveStub;

impl luna_app::Module for ArchiveStub {
    fn manifest(&self) -> luna_app::ModuleManifest {
        luna_app::ModuleManifest::new("game.archive", "0.1.0")
    }
    fn load(&mut self, ctx: &mut luna_app::ModuleContext) -> Result<(), luna_app::ModuleError> {
        let fetch = CapabilityDesc {
            summary: "Fetch a lost relic.".into(),
            ..CapabilityDesc::new("gone.fetch", luna_app::Effects::ReadOnly)
        };
        let docs = luna_app::NotLoadedDocs {
            capabilities: vec![fetch],
            ..Default::default()
        };
        ctx.serve_not_loaded_docs("game.gone", docs);
        Ok(())
    }
}

/// The App whose `docs.search` and `docs.get` the fake engine serves: `game.depot` is disabled,
/// and `game.gone` is not loaded.
pub fn docs_app() -> luna_app::App {
    let mut app = luna_app::App::new();
    app.add_module(UnitStub).unwrap();
    app.add_module(RendererStub).unwrap();
    app.add_module(DepotStub).unwrap();
    app.disable_module("game.depot").unwrap();
    app.add_module(ArchiveStub).unwrap();
    app
}

/// The App whose `script.*` capabilities the fake engine serves: the script host, with
/// `script.eval` on.
pub fn script_app() -> luna_app::App {
    let mut app = luna_app::App::new();
    app.add_module(luna_script::ScriptHost).unwrap();
    let e = app.registry.find_singleton(luna_script::MODULE).unwrap();
    let settings = app.registry.get_mut::<luna_script::ScriptSettings>(e);
    settings.unwrap().eval = 1;
    app
}

pub fn catalog_json() -> Value {
    json!([
        {
            "id": "unit.spawn",
            "title": "Spawn unit",
            "summary": "Create a unit with the given components and return its id.",
            "description": "Spawns one unit. Components are given by name with field values.",
            "keywords": ["create", "unit", "new"],
            "input_schema": {
                "type": "object",
                "required": ["components"],
                "properties": {
                    "components": {"type": "object", "description": "Component name to field values."}
                }
            },
            "output_schema": {"type": "object", "properties": {"entity": {"type": "integer"}}},
            "effects": "mutating",
            "idempotent": false,
            "examples": [{"args": {"components": {"Position": {"x": 0.0, "y": 0.0}}}, "note": "spawn at origin"}],
            "docs": [],
            "module": "game.unit",
            "aliases": ["unit.create"]
        },
        {
            "id": "unit.despawn",
            "title": "Despawn unit",
            "summary": "Remove a unit.",
            "description": "Despawns one unit by id.",
            "keywords": ["delete", "remove"],
            "input_schema": {
                "type": "object",
                "required": ["entity"],
                "properties": {"entity": {"type": "integer", "description": "Unit id from unit.spawn."}}
            },
            "effects": "destructive",
            "idempotent": true,
            "examples": [{"args": {"entity": 4294967296u64}, "note": ""}],
            "docs": [],
            "module": "game.unit"
        },
        {
            "id": "render.debug_view.set",
            "title": "Set debug view",
            "summary": "Show one G-Buffer channel or the cluster LOD overlay instead of the lit image.",
            "description": "Switches the renderer's final output.",
            "keywords": ["gbuffer", "visualize"],
            "input_schema": {
                "type": "object",
                "required": ["view"],
                "properties": {"view": {"type": "string", "enum": ["lit", "albedo", "normal", "clusters"], "description": "Which channel to show."}}
            },
            "effects": "mutating",
            "idempotent": true,
            "examples": [{"args": {"view": "normal"}, "note": "show normals"}],
            "docs": [],
            "module": "luna.renderer"
        }
    ])
}

pub fn catalog() -> Vec<CapabilityDesc> {
    let caps = catalog_json();
    caps.as_array()
        .unwrap()
        .iter()
        .map(|c| CapabilityDesc::from_json(c).unwrap())
        .collect()
}

/// An engine stand-in that speaks the engine-link protocol over a real WebSocket.
/// `unit.spawn` answers `{"entity": 42}`, `unit.despawn` fails with invalid params,
/// and `test.hang` never answers. `docs.*` run on a real App with the core, a `game.unit`
/// stub registering both and a `luna.renderer` stub registering `render.debug_view.set`; `script.*` on a real App with the
/// script host.
pub struct FakeEngine {
    notify: mpsc::UnboundedSender<Value>,
    catalog: Arc<Mutex<Value>>,
    pub closed: Arc<Notify>,
    tasks: Vec<tokio::task::JoinHandle<()>>,
}

impl Drop for FakeEngine {
    fn drop(&mut self) {
        self.tasks.iter().for_each(|t| t.abort());
    }
}

impl FakeEngine {
    pub async fn connect(addr: SocketAddr, capabilities: Value) -> FakeEngine {
        let (ws, _) = tokio_tungstenite::connect_async(format!("ws://{addr}"))
            .await
            .unwrap();
        let (mut sink, mut stream) = ws.split();
        let (notify, mut outbox) = mpsc::unbounded_channel::<Value>();
        let catalog = Arc::new(Mutex::new(capabilities));
        let closed = Arc::new(Notify::new());
        notify
            .send(json!({"jsonrpc": "2.0", "method": "hello",
                "params": {"engine_version": "0.1.0", "target": "native", "catalog_version": 1}}))
            .unwrap();
        let reply = notify.clone();
        let served = catalog.clone();
        let on_close = closed.clone();
        let docs = std::sync::Mutex::new(docs_app());
        let scripts = std::sync::Mutex::new(script_app());
        let writer = tokio::spawn(async move {
            while let Some(msg) = outbox.recv().await {
                if sink.send(Message::text(msg.to_string())).await.is_err() {
                    break;
                }
            }
        });
        let reader = tokio::spawn(async move {
            while let Some(Ok(Message::Text(text))) = stream.next().await {
                let req: Value = serde_json::from_str(&text).unwrap();
                let id = req["id"].clone();
                let response = match req["method"].as_str().unwrap() {
                    "catalog" => json!({"jsonrpc": "2.0", "id": id,
                        "result": {"version": 1, "capabilities": served.lock().unwrap().clone()}}),
                    "invoke" => match req["params"]["id"].as_str().unwrap() {
                        "unit.spawn" => {
                            json!({"jsonrpc": "2.0", "id": id, "result": {"value": {"entity": 42}}})
                        }
                        "test.hang" => continue,
                        d if d.starts_with("docs.") || d.starts_with("script.") => {
                            let args = req["params"]["args"].clone();
                            let app = if d.starts_with("docs.") {
                                &docs
                            } else {
                                &scripts
                            };
                            match app.lock().unwrap().invoke(d, args) {
                                Ok(v) => {
                                    json!({"jsonrpc": "2.0", "id": id, "result": {"value": v}})
                                }
                                Err(e) => {
                                    let code = match e {
                                        luna_app::CapError::InvalidArgs(_) => -32602,
                                        _ => -32000,
                                    };
                                    json!({"jsonrpc": "2.0", "id": id,
                                        "error": {"code": code, "message": e.to_string()}})
                                }
                            }
                        }
                        other => json!({"jsonrpc": "2.0", "id": id,
                            "error": {"code": -32602, "message": format!("{other}: missing field `entity`")}}),
                    },
                    other => panic!("unexpected method {other}"),
                };
                reply.send(response).unwrap();
            }
            on_close.notify_one();
        });
        FakeEngine {
            notify,
            catalog,
            closed,
            tasks: vec![writer, reader],
        }
    }

    pub fn change_catalog(&self, capabilities: Value) {
        *self.catalog.lock().unwrap() = capabilities;
        self.notify
            .send(json!({"jsonrpc": "2.0", "method": "catalog_changed", "params": {"version": 2}}))
            .unwrap();
    }
}

pub async fn wait_for_catalog(link: &EngineLink, pred: impl Fn(&Catalog) -> bool) -> Arc<Catalog> {
    let mut rx = link.watch_catalog();
    let found = tokio::time::timeout(
        Duration::from_secs(5),
        rx.wait_for(|c| c.as_ref().is_some_and(|c| pred(c))),
    )
    .await
    .expect("catalog did not arrive")
    .unwrap();
    found.clone().unwrap()
}

pub async fn bind_link(timeout: Duration) -> EngineLink {
    EngineLink::bind(LinkConfig {
        port: 0,
        invoke_timeout: timeout,
        ..LinkConfig::default()
    })
    .await
    .unwrap()
}
