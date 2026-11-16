//! Runs a script module's typed functions in three forms over the same rows: the Rust the
//! emitter writes, built as a library; the machine code the typed tier generates; and the
//! WebAssembly it generates, run under node against a stand-in for the engine module
//! (`tests/standin`). A host records what each does.

#![allow(dead_code)]

mod world;

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::{Mutex, OnceLock};

use luna_app::{HostScope, NativeLibrary, host_table, with_handle};
use luna_ecs::{Entity, RawChunk};
use serde_json::{Value, json};

pub use world::{REFUSED, World};

/// The first id of the functions of both forms.
pub const IDS: u32 = 0x8000_0000;

/// A module in both forms.
pub struct Forms {
    pub typed: luna_tsc::Typed,
    pub jit: luna_jit::Library,
    /// None for a module in the typed tier's forms alone ([`tiers`]).
    rust: Option<NativeLibrary>,
    description: Value,
    web: OnceLock<Web>,
}

/// Which form runs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Form {
    Rust,
    Jit,
    /// The WebAssembly lowering, under node.
    Wasm,
}

/// A module's WebAssembly, instantiated in a node process that answers runs.
pub struct Web {
    /// The module's bytes and what they were written from.
    pub module: Vec<u8>,
    pub lowered: luna_jit::flat::Lowered,
    node: Mutex<(Child, ChildStdin, BufReader<ChildStdout>)>,
}

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The engine stand-in built for wasm32, once per test binary, with its function table
/// exported and growable as the engine module's is.
fn standin() -> &'static Path {
    static BUILT: OnceLock<PathBuf> = OnceLock::new();
    BUILT.get_or_init(|| {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/standin");
        let target = root().join("target/jit-standin");
        // The workspace's versions, so the build is offline and the same.
        std::fs::copy(root().join("Cargo.lock"), dir.join("Cargo.lock")).unwrap();
        let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
        let status = Command::new(cargo)
            .current_dir(&dir)
            .args(["rustc", "-q", "--target", "wasm32-unknown-unknown"])
            .arg("--target-dir")
            .arg(&target)
            .args(["--", "-C", "link-arg=--export-table"])
            .args(["-C", "link-arg=--growable-table"])
            .status()
            .expect("cargo runs");
        assert!(status.success(), "building the engine stand-in failed");
        target.join("wasm32-unknown-unknown/debug/luna_jit_standin.wasm")
    })
}

impl Web {
    /// `typed` lowered to WebAssembly and instantiated under node (`LUNA_NODE`, else `node`).
    fn new(typed: &luna_tsc::Typed) -> Web {
        use luna_jit::lower::lower;
        let lowered = lower(typed, IDS, luna_jit::flat::T::I32).unwrap();
        let module = luna_jit::wasm::module(&lowered, false);
        static RUNS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let run = RUNS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = root().join(format!(
            "target/jit-standin/runs/{}-{run}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("module.wasm"), &module).unwrap();
        let entry = |e: &luna_jit::flat::Entry| {
            json!([
                e.func, e.system, e.args, e.out, e.frame, e.captures, e.site, e.dynamic
            ])
        };
        let rt: serde_json::Map<String, Value> = (luna_jit::rt::RT.iter().enumerate())
            .map(|(k, f)| (f.name.to_string(), json!(k)))
            .collect();
        let link = json!({
            "ids": IDS, "functions": lowered.funcs.len(), "texts": lowered.texts, "rt": rt,
            "entries": lowered.entries.iter().map(entry).collect::<Vec<_>>(),
        });
        std::fs::write(dir.join("link.json"), link.to_string()).unwrap();
        let node = std::env::var("LUNA_NODE").unwrap_or_else(|_| "node".into());
        let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/standin/run.mjs");
        let mut child = Command::new(&node)
            .arg(script)
            .arg(standin())
            .args([dir.join("module.wasm"), dir.join("link.json")])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap_or_else(|e| panic!("running `{node}` (set LUNA_NODE to node's path): {e}"));
        let (stdin, stdout) = (child.stdin.take().unwrap(), child.stdout.take().unwrap());
        Web {
            module,
            lowered,
            node: Mutex::new((child, stdin, BufReader::new(stdout))),
        }
    }

    /// Node's answer to `request`.
    pub fn ask(&self, request: Value) -> Value {
        let mut node = self.node.lock().unwrap();
        writeln!(node.1, "{request}").unwrap();
        let mut line = String::new();
        node.2.read_line(&mut line).unwrap();
        serde_json::from_str(&line).unwrap_or_else(|e| panic!("node answered {line:?}: {e}"))
    }

    /// Runs function `id` in `world`: a system over `rows` rows of `columns`, or a call with
    /// `args`. The status, and the encoded result of a call.
    fn run(
        &self,
        id: u32,
        world: &mut World,
        chunk: Option<(usize, &mut [Vec<u8>])>,
        args: &[u8],
    ) -> (i32, Vec<u8>) {
        let components: Vec<Value> = (world.components.iter())
            .map(|((e, c), bytes)| json!([e, c, bytes]))
            .collect();
        let (rows, columns) = match &chunk {
            Some((rows, columns)) => (*rows, columns.to_vec()),
            None => (0, Vec::new()),
        };
        let events: Vec<Value> = (world.events.iter())
            .map(|(seq, step, resim, record)| json!([seq, step, resim, record]))
            .collect();
        let answer = self.ask(json!({
            "id": id, "system": chunk.is_some(), "rows": rows, "columns": columns, "args": args,
            "captures": world.captures, "components": components, "cells": world.cells,
            "events": events,
        }));
        let bytes = |v: &Value| -> Vec<u8> { serde_json::from_value(v.clone()).unwrap() };
        if let Some((_, columns)) = chunk {
            for (column, after) in columns
                .iter_mut()
                .zip(answer["columns"].as_array().unwrap())
            {
                *column = bytes(after);
            }
        }
        world.log = serde_json::from_value(answer["log"].clone()).unwrap();
        world.failed = serde_json::from_value(answer["failed"].clone()).unwrap();
        let cells = answer["cells"].as_array().into_iter().flatten();
        world.cells = cells
            .map(|c| f64::from_bits(c.as_str().unwrap().parse().unwrap()))
            .collect();
        (
            answer["status"].as_i64().unwrap() as i32,
            bytes(&answer["out"]),
        )
    }
}

impl Drop for Web {
    fn drop(&mut self) {
        let _ = self.node.get_mut().unwrap().0.kill();
    }
}

/// Module `name`, whose only file is `source`, typed against its own declarations, built as
/// the emitted Rust's library and lowered by the typed tier.
pub fn forms(name: &str, source: &str) -> Forms {
    forms_providing(name, source, Vec::new())
}

/// [`forms`] of a module that provides the API tables `provides` describe.
pub fn forms_providing(name: &str, source: &str, provides: Vec<Value>) -> Forms {
    let (module, mut forms) = lowered(name, source, provides);
    let manifest = format!("[module]\nname = \"{name}\"\nversion = \"0.1.0\"\n");
    let built = luna_tsc::testing::build(&module, &manifest).unwrap();
    let rust = NativeLibrary::open(&built.library).unwrap();
    struct Refuse;
    impl HostScope for Refuse {}
    assert_eq!(with_handle(&mut Refuse, |h| rust.load(h)), 0);
    forms.rust = Some(rust);
    forms
}

/// Module `name` in the typed tier's two forms, machine code and WebAssembly, without the
/// emitted Rust's library (which takes a build).
pub fn tiers(name: &str, source: &str) -> Forms {
    lowered(name, source, Vec::new()).1
}

fn lowered(name: &str, source: &str, provides: Vec<Value>) -> (luna_tsc::Module, Forms) {
    let module = luna_tsc::Module {
        name: name.into(),
        files: vec![("main.ts".into(), source.into())],
        contracts: Vec::new(),
        provides,
    };
    let typed = luna_tsc::typed(&module, IDS).unwrap();
    let jit = luna_jit::compile(&typed, IDS).unwrap();
    let description = serde_json::from_str(&typed.description).unwrap();
    let forms = Forms {
        typed,
        jit,
        rust: None,
        description,
        web: OnceLock::new(),
    };
    (module, forms)
}

impl Forms {
    fn rust(&self) -> &NativeLibrary {
        self.rust.as_ref().expect("a module built with `forms`")
    }

    /// The description of function `key`: its id, kind, captures and signature.
    pub fn function(&self, key: &str) -> &Value {
        let all = self.description["functions"].as_array().unwrap();
        let found = all.iter().find(|f| f["key"] == key);
        found.unwrap_or_else(|| panic!("`{key}` did not compile: {:#?}", self.typed.warnings))
    }

    /// The module's WebAssembly under node, started at its first use.
    pub fn web(&self) -> &Web {
        self.web.get_or_init(|| Web::new(&self.typed))
    }

    /// The capture record of function `key` from each capture's value: a number, an entity's
    /// number or a handle's id.
    pub fn captures(&self, key: &str, value: impl Fn(&str) -> f64) -> Vec<u8> {
        let mut out = Vec::new();
        for c in self.function(key)["captures"].as_array().unwrap() {
            let v = value(c[0].as_str().unwrap());
            match c[1].as_str().unwrap() {
                "handle" => out.extend((v as u32).to_le_bytes()),
                "bool" => out.push(u8::from(v != 0.0)),
                _ => out.extend(v.to_le_bytes()),
            }
        }
        out
    }

    /// Runs system `key` over `rows` rows of `columns` (one per query term) in `form`, with
    /// `world` as its host: the status it returns.
    pub fn run(
        &self,
        form: Form,
        key: &str,
        world: &mut World,
        rows: usize,
        columns: &mut [Vec<u8>],
    ) -> i32 {
        let id = self.function(key)["id"].as_u64().unwrap() as u32;
        if form == Form::Wasm {
            return self.web().run(id, world, Some((rows, columns)), &[]).0;
        }
        // Generation 1, so an entity's number is past 2^32.
        let entity = |k: u64| Entity::from_bits(1 << 32 | k).expect("an entity");
        let entities: Vec<Entity> = (1..=rows as u64).map(entity).collect();
        let columns: Vec<*mut u8> = columns.iter_mut().map(|c| c.as_mut_ptr()).collect();
        let chunk = RawChunk {
            entities: &entities,
            columns: &columns,
            len: rows,
            marks: std::ptr::null_mut(),
        };
        with_handle(world, |h| match form {
            Form::Wasm => unreachable!(),
            Form::Rust => self.rust().run_chunk(id, h, &chunk),
            // SAFETY: the columns hold `rows` rows of the terms' layouts and the entities
            // `rows` ids, as the Rust form takes them.
            Form::Jit => unsafe {
                self.jit.run_chunk(
                    host_table(),
                    id,
                    h,
                    rows,
                    entities.as_ptr().cast(),
                    columns.as_ptr(),
                )
            },
        })
    }

    /// Calls function `key` with `args` encoded by its parameters in `form`: its status or
    /// its encoded result.
    pub fn call(
        &self,
        form: Form,
        key: &str,
        world: &mut World,
        args: &[u8],
    ) -> Result<Vec<u8>, i32> {
        let id = self.function(key)["id"].as_u64().unwrap() as u32;
        if form == Form::Wasm {
            let (status, out) = self.web().run(id, world, None, args);
            return if status < 0 { Err(status) } else { Ok(out) };
        }
        let mut out = vec![0u8; 256];
        let n = with_handle(world, |h| match form {
            Form::Wasm => unreachable!(),
            Form::Rust => self.rust().call(id, h, args, &mut out),
            // SAFETY: `h` is the handle of `world`'s call.
            Form::Jit => unsafe { self.jit.call(host_table(), id, h, args, &mut out) },
        });
        if n < 0 {
            return Err(n);
        }
        out.truncate(n as usize);
        Ok(out)
    }
}
