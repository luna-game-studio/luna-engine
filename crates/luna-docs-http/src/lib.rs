//! `luna.docs_http`: the engine's own HTTP server for people browsing the docs of the modules
//! loaded right now.
//!
//! [`DocsHttp`] is an ordinary module. A thread listens on `127.0.0.1` and reads requests; its
//! `First` system queues each page's `docs.search` or `docs.get` call at the invoke boundary and
//! hands the result back to the request's thread, which renders the page. So pages always show
//! the doc store as it is, and an idle server costs the frame one empty queue check. Pages sit
//! under their language (`/en/`, `/zh-Hans/`); a path without one is sent on to the language
//! `Accept-Language` picks. A browser cannot listen on a socket: the web build reaches the same
//! docs through the agent link, and [`export`] writes the pages as a static site.

// Without `module`, code only the module runs is unused.
#![cfg_attr(not(feature = "module"), allow(dead_code, unused_imports))]
#![cfg(not(target_arch = "wasm32"))]

mod pages;
mod server;

use std::collections::HashMap;
use std::path::Path;
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex};

use luna_app::{
    App, CapError, CapabilityDesc, Effects, Example, InvokeResult, Module, ModuleContext,
    ModuleError, ModuleManifest, invoke_async, invoke_result,
};
use luna_ecs::{Component, EventCursor, Registry, Stage};
use serde_json::{Value, json};

pub const MODULE: &str = "luna.docs_http";

/// The module that serves the docs at `http://127.0.0.1:<port>/` while enabled. Port 0 (the
/// default) lets the OS pick one; `docs_http.get` and the log give the URL.
#[derive(Default)]
pub struct DocsHttp {
    pub port: u16,
}

impl DocsHttp {
    /// The server a game adds from its environment: `LUNA_DOCS_PORT=<port>` serves on that port
    /// in any build and `LUNA_DOCS_PORT=off` not at all; otherwise debug builds serve on a port
    /// the OS picks and release builds do not serve.
    pub fn from_env() -> Option<DocsHttp> {
        match std::env::var("LUNA_DOCS_PORT").ok().as_deref() {
            Some("off") => None,
            Some(p) => p.parse().ok().map(|port| DocsHttp { port }),
            None => cfg!(debug_assertions).then(DocsHttp::default),
        }
    }
}

/// A page's capability call, sent by a request's thread to the frame.
pub(crate) struct Call {
    id: &'static str,
    args: Value,
    reply: Sender<Result<Value, CapError>>,
}

/// The frame side: calls waiting to be queued, and queued calls by ticket.
struct Queue {
    calls: Receiver<Call>,
    pending: HashMap<u64, Sender<Result<Value, CapError>>>,
    results: EventCursor,
}

#[cfg(feature = "module")]
impl Module for DocsHttp {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new(MODULE, env!("CARGO_PKG_VERSION"))
            .docs_dir("crates/luna-docs-http/docs")
    }

    fn docs(&self) -> Vec<luna_app::DocFile> {
        let mut files = luna_app::doc_files!(
            "crates/luna-docs-http/docs/browse.md",
            "crates/luna-docs-http/docs/browse.zh-Hans.md",
        );
        files.push((
            "crates/luna-docs-http/docs/docs_http.luna",
            include_str!("../docs/docs_http.luna"),
        ));
        files
    }

    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        let (server, calls) = server::Server::start(self.port).map_err(|e| {
            ModuleError::Failed(format!("cannot listen on port {}: {e}", self.port))
        })?;
        let url = server.url();
        eprintln!("{MODULE}: the docs are at {url}");
        let registry = ctx.registry();
        let results = registry.channel_id(InvokeResult::NAME).unwrap();
        let queue = Mutex::new(Queue {
            calls,
            pending: HashMap::new(),
            results: registry.channel_cursor(results),
        });
        let server = Arc::new(server);
        ctx.capability(
            CapabilityDesc {
                title: "Docs server status".into(),
                summary: "Returns the URL where people browse the loaded modules' docs.".into(),
                description: "The engine serves its docs over HTTP on 127.0.0.1 only, read-only, \
                              while `luna.docs_http` is enabled; pages follow modules as they load \
                              and unload."
                    .into(),
                keywords: ["docs", "http", "browser", "url", "server", "web", "文档"]
                    .map(String::from)
                    .to_vec(),
                output_schema: Some(json!({ "type": "object", "properties": {
                    "url": { "type": "string" } } })),
                idempotent: true,
                examples: vec![Example::new(json!({}), "where can I read the docs?")],
                ..CapabilityDesc::new("docs_http.get", Effects::ReadOnly)
            },
            move |_, _| Ok(json!({ "url": server.url() })),
        )?;
        ctx.add_system(Stage::First, "luna.docs_http.serve", move |w| {
            serve(&mut queue.lock().unwrap(), w)
        });
        Ok(())
    }
}

/// Hands results that arrived from the last boundary back to their requests and queues the
/// calls that came in since. Idle, it only finds the call queue empty.
fn serve(q: &mut Queue, registry: &mut Registry) {
    if !q.pending.is_empty() {
        let results: Vec<(u64, Result<Value, CapError>)> = loop {
            match registry.read_events(&mut q.results) {
                Ok(events) => break events.map(|e| invoke_result(&e)).collect(),
                Err(m) => eprintln!("{MODULE} missed {} invocation results", m.lost),
            }
        };
        for (ticket, result) in results {
            if let Some(reply) = q.pending.remove(&ticket) {
                let _ = reply.send(result);
            }
        }
    }
    while let Ok(call) = q.calls.try_recv() {
        if q.pending.is_empty() {
            // Results posted while nothing waited belong to others; skip them unread.
            q.results = registry.channel_cursor(q.results.channel);
        }
        match invoke_async(registry, call.id, call.args) {
            Ok(ticket) => {
                q.pending.insert(ticket, call.reply);
            }
            Err(e) => {
                let _ = call.reply.send(Err(e));
            }
        }
    }
}

/// Writes every page of the docs of `app`'s loaded modules under `dir` as a static site, a tree
/// per language (`en/`, `zh-Hans/`) with its `search.json` (every entry) for the search page,
/// and a root `index.html` linking them, since a static host cannot pick a language; returns
/// the number of files written. Any static file server can host it, the web build's dev server
/// included.
pub fn export(app: &mut App, dir: &Path) -> std::io::Result<usize> {
    let failed = |e: CapError| std::io::Error::other(e.to_string());
    let mut written = 0;
    for lang in pages::LANGS {
        let listing = app
            .invoke("docs.search", json!({ "query": "", "lang": lang }))
            .map_err(failed)?;
        let tree = dir.join(lang);
        std::fs::create_dir_all(&tree)?;
        std::fs::write(tree.join("search.json"), listing.to_string())?;
        written += 1;
        // shortcut: entry ids become file names as they are (`luna-scene::Transform.html`),
        // which Windows cannot store; escape them when the export has to run there.
        for (path, route) in pages::all(&listing) {
            let result = match pages::call(lang, &route) {
                Some((id, args)) => app.invoke(id, args),
                None => Ok(Value::Null),
            };
            let file = tree.join(path);
            std::fs::create_dir_all(file.parent().unwrap())?;
            std::fs::write(file, pages::render(lang, &route, result).body)?;
            written += 1;
        }
    }
    std::fs::write(dir.join("index.html"), pages::languages())?;
    Ok(written + 1)
}
