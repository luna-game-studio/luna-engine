//! Writes the docs of the demo's modules as the static site `luna.docs_http` serves:
//! `cargo run -p fps-and-replay --example docs_export -- [dir]` (default `examples/fps-and-replay/web/docs`,
//! which the web build's dev server hosts at `/docs/`).

use luna::luna_renderer::{Backend, RendererConfig, Target};
use luna::{AgentLink, App};
use luna_docs_http::DocsHttp;

fn main() -> std::io::Result<()> {
    let dir = std::env::args()
        .nth(1)
        .unwrap_or_else(|| concat!(env!("CARGO_MANIFEST_DIR"), "/web/docs").into());
    let mut app: App = fps_and_replay::app(RendererConfig {
        target: Target::Offscreen {
            width: 1,
            height: 1,
        },
        backend: Backend::Null,
        ..RendererConfig::default()
    });
    // The modules the native demo runs with, so their entries are part of the site.
    app.add_module(AgentLink { port: 1 })
        .expect("agent link module");
    app.add_module(DocsHttp::default())
        .expect("docs server module");
    let files = luna_docs_http::export(&mut app, std::path::Path::new(&dir))?;
    println!("docs: wrote {files} files to {dir}");
    Ok(())
}
