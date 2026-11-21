mod common;

use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use serde_json::{Value, json};

struct Bridge {
    child: Child,
    stdin: ChildStdin,
    lines: mpsc::Receiver<String>,
}

impl Bridge {
    fn spawn() -> Bridge {
        let mut child = Command::new(env!("CARGO_BIN_EXE_luna-mcp"))
            .args(["--port", "0"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let stdin = child.stdin.take().unwrap();
        let stdout = BufReader::new(child.stdout.take().unwrap());
        let (tx, lines) = mpsc::channel();
        std::thread::spawn(move || {
            for line in stdout.lines() {
                if tx.send(line.unwrap()).is_err() {
                    break;
                }
            }
        });
        Bridge {
            child,
            stdin,
            lines,
        }
    }

    fn send(&mut self, msg: Value) {
        writeln!(self.stdin, "{msg}").unwrap();
        self.stdin.flush().unwrap();
    }

    fn response(&self, id: u64) -> Value {
        loop {
            let line = self
                .lines
                .recv_timeout(Duration::from_secs(10))
                .expect("no response from luna-mcp");
            let msg: Value = serde_json::from_str(&line).expect("stdout carries only JSON-RPC");
            if msg["id"] == id {
                return msg;
            }
        }
    }

    fn request(&mut self, id: u64, method: &str, params: Value) -> Value {
        self.send(json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        self.response(id)
    }
}

impl Drop for Bridge {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn modern_meta() -> Value {
    json!({
        "io.modelcontextprotocol/protocolVersion": "2026-07-28",
        "io.modelcontextprotocol/clientInfo": {"name": "test", "version": "0"},
        "io.modelcontextprotocol/clientCapabilities": {}
    })
}

#[test]
fn legacy_client_initializes_lists_tools_and_calls_a_tool() {
    let mut bridge = Bridge::spawn();
    let init = bridge.request(
        1,
        "initialize",
        json!({
            "protocolVersion": "2025-11-25",
            "capabilities": {},
            "clientInfo": {"name": "test", "version": "0"}
        }),
    );
    assert_eq!(init["result"]["serverInfo"]["name"], "luna-mcp");
    assert!(
        init["result"]["instructions"]
            .as_str()
            .unwrap()
            .contains("luna_search")
    );
    bridge.send(json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));

    let list = bridge.request(2, "tools/list", json!({}));
    let names: Vec<&str> = list["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        [
            "luna_search",
            "luna_describe",
            "luna_invoke",
            "luna_read_doc"
        ]
    );

    let call = bridge.request(
        3,
        "tools/call",
        json!({"name": "luna_search", "arguments": {"query": "延迟渲染"}}),
    );
    assert_eq!(call["result"]["isError"], true, "{call}");
    let text = call["result"]["content"][0]["text"].as_str().unwrap();
    assert!(text.contains("no engine connected"), "{text}");
}

#[test]
fn modern_client_discovers_and_calls_without_a_handshake() {
    let mut bridge = Bridge::spawn();
    let discover = bridge.request(1, "server/discover", json!({"_meta": modern_meta()}));
    assert!(
        discover["result"]["supportedVersions"]
            .as_array()
            .unwrap()
            .contains(&json!("2026-07-28")),
        "{discover}"
    );

    let list = bridge.request(2, "tools/list", json!({"_meta": modern_meta()}));
    assert_eq!(
        list["result"]["tools"].as_array().unwrap().len(),
        4,
        "{list}"
    );
    assert_eq!(list["result"]["cacheScope"], "public");

    let call = bridge.request(
        3,
        "tools/call",
        json!({
            "_meta": modern_meta(),
            "name": "luna_invoke",
            "arguments": {"id": "unit.spawn", "args": {}}
        }),
    );
    assert_eq!(call["result"]["isError"], true, "{call}");
    let text = call["result"]["content"][0]["text"].as_str().unwrap();
    assert!(text.contains("no engine connected"), "{text}");
}

#[test]
fn the_instructions_say_script_eval_takes_javascript() {
    let mut bridge = Bridge::spawn();
    let init = bridge.request(
        1,
        "initialize",
        json!({
            "protocolVersion": "2025-11-25",
            "capabilities": {},
            "clientInfo": {"name": "test", "version": "0"}
        }),
    );
    let text = init["result"]["instructions"].as_str().unwrap();
    assert!(
        text.contains(
            "luna_invoke `script.describe` for the TypeScript declarations of a module, \
             component or API table, then `script.eval` with JavaScript code"
        ),
        "{text}"
    );
    assert!(!text.contains("TypeScript code"), "{text}");
}
