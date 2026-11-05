use std::path::PathBuf;
use std::process::ExitCode;

use luna_mcp::docs::load_corpus;
use luna_mcp::link::{EngineLink, LinkConfig};
use luna_mcp::server::Bridge;
use rmcp::ServiceExt;

const USAGE: &str = "usage: luna-mcp [--docs <dir>] [--port <port>] [--allow-origin <origin>]...

MCP server over stdio for luna-engine. Engines connect to ws://127.0.0.1:<port>.
  --docs <dir>            doc corpus root; GLOSSARY.md next to it is included (default: the workspace docs/)
  --port <port>           engine link port (default 7710, 0 = any free port)
  --allow-origin <origin> extra browser origin allowed to connect, e.g. http://192.168.1.5:8080
                          (always allowed: http(s)://localhost:* and http(s)://127.0.0.1:*)";

#[tokio::main]
async fn main() -> ExitCode {
    match run().await {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("luna-mcp: {e}");
            ExitCode::FAILURE
        }
    }
}

async fn run() -> Result<(), String> {
    let mut docs = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs"));
    let mut config = LinkConfig::default();
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let mut value = || args.next().ok_or(format!("{arg} needs a value\n\n{USAGE}"));
        match arg.as_str() {
            "--docs" => docs = value()?.into(),
            "--port" => config.port = value()?.parse().map_err(|e| format!("--port: {e}"))?,
            "--allow-origin" => config.allowed_origins.push(value()?),
            "-h" | "--help" => {
                println!("{USAGE}");
                return Ok(());
            }
            other => return Err(format!("unknown argument {other}\n\n{USAGE}")),
        }
    }

    let sections =
        load_corpus(&docs).map_err(|e| format!("cannot read docs at {}: {e}", docs.display()))?;
    let port = config.port;
    let link = EngineLink::bind(config).await.map_err(|e| {
        format!("cannot listen on 127.0.0.1:{port} (pass --port to pick another): {e}")
    })?;
    eprintln!(
        "luna-mcp: {} doc sections from {}; engine link on ws://{}",
        sections.len(),
        docs.display(),
        link.local_addr()
    );
    let service = Bridge::new(sections, link)
        .serve(rmcp::transport::stdio())
        .await
        .map_err(|e| format!("MCP startup failed: {e}"))?;
    service
        .waiting()
        .await
        .map_err(|e| format!("MCP server stopped: {e}"))?;
    Ok(())
}
