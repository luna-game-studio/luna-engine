//! The typed tier: at a trusted script module's load, the functions `luna-tsc` types
//! completely are lowered by `luna-jit` and compiled on another thread. They are linked by key
//! as a module library's are, after the library's own; until their code lands at a frame
//! boundary they run interpreted.

use std::collections::HashMap;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::sync::{Mutex, OnceLock};

use luna_abi::status;
use luna_app::host_table;
use luna_ecs::RawChunk;
use serde_json::{Value, json};

use crate::library::{Code, Function, Linked, Part, TIER_IDS};
use crate::source::Program;
use crate::testing::Jit;
use crate::transform::Rewrite;

type Compiled = Result<luna_jit::Library, String>;

/// A module's functions in the typed tier.
struct Tier {
    /// The code, once it landed.
    code: OnceLock<luna_jit::Library>,
    /// The compile in progress, until its code lands or fails.
    compiling: Mutex<Option<Receiver<Compiled>>>,
}

impl Code for Tier {
    fn run_chunk(&self, system: u32, handle: u64, chunk: &RawChunk) -> i32 {
        let Some(code) = self.code.get() else {
            return status::NOT_FOUND;
        };
        let (entities, columns) = (chunk.entities.as_ptr().cast(), chunk.columns.as_ptr());
        // SAFETY: `handle` names the call in progress, and the chunk holds `len` entities
        // and the columns of the system's query terms, as a library's system takes them.
        unsafe { code.run_chunk(host_table(), system, handle, chunk.len, entities, columns) }
    }

    fn call(&self, function: u32, handle: u64, args: &[u8], out: &mut [u8]) -> i32 {
        match self.code.get() {
            // SAFETY: `handle` names the call in progress.
            Some(code) => unsafe { code.call(host_table(), function, handle, args, out) },
            None => status::NOT_FOUND,
        }
    }

    fn ready(&self) -> bool {
        self.code.get().is_some()
    }

    fn land(&self, module: &str) {
        let mut compiling = self.compiling.lock().unwrap();
        let Some(compile) = compiling.as_ref() else {
            return;
        };
        let done = match crate::testing::jit() {
            Some(Jit::Hold) => return,
            Some(Jit::Wait) => compile.recv().map_err(|_| TryRecvError::Disconnected),
            _ => compile.try_recv(),
        };
        let done = match done {
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err("the compile ended without a result".into()),
            Ok(done) => done,
        };
        *compiling = None;
        match done {
            Ok(code) => {
                crate::testing::jit_landed(&code.compile_times);
                let _ = self.code.set(code);
            }
            // shortcut: a lowering that fails here is a bug of the tier, reported on stderr;
            // the functions stay interpreted and `script.list` still calls them `jit`.
            Err(why) => {
                let why = format!("script module `{module}`: the typed tier: {why}");
                eprintln!("{why}");
                crate::testing::jit_failed(why);
            }
        }
    }
}

/// Types `typed` and gives the typed tier each function `linked` does not run from the
/// module's library: adds its part to `linked`, the rewrites of those functions to `plans`,
/// and their form and count to `report`. The code compiles on another thread.
pub(crate) fn link(
    typed: &luna_tsc::Module,
    program: &Program,
    linked: &mut Option<Linked>,
    plans: &mut HashMap<String, Vec<Rewrite>>,
    report: &mut Value,
) {
    let lowered = luna_tsc::typed(typed, TIER_IDS).and_then(|t| {
        let description: Value = serde_json::from_str(&t.description).map_err(|e| e.to_string())?;
        let lowered = luna_jit::lower::lower(&t, TIER_IDS, luna_jit::flat::T::I64)?;
        let functions = crate::library::described(&description)?;
        Ok((
            description,
            functions,
            lowered,
            crate::library::source(program)?,
        ))
    });
    let (description, functions, lowered, source) = match lowered {
        Ok(l) => l,
        Err(why) => {
            report["jit_error"] = json!(why);
            return;
        }
    };
    let by_key: HashMap<&str, &Function> = functions.iter().map(|f| (f.key.as_str(), f)).collect();
    // Without a library that linked, every function is listed as interpreted so far.
    let mut listed = match report["functions"].take() {
        Value::Array(listed) => listed,
        _ => (source.iter())
            .map(|f| crate::library::listing(program, f, "interpreted"))
            .collect(),
    };
    let mut ours: HashMap<String, Vec<Rewrite>> = HashMap::new();
    let mut tiered = Vec::new();
    for (f, entry) in source.iter().zip(&mut listed) {
        let Some(d) = by_key.get(f.key.as_str()) else {
            continue;
        };
        // An interpreted function the tier's code calls keeps its form.
        if d.kind != "script" {
            if entry["form"] == "compiled" {
                continue;
            }
            entry["form"] = json!("jit");
        }
        let rewrite = crate::library::rewrite(f, d);
        ours.entry(f.file.clone()).or_default().extend(rewrite);
        tiered.push((*d).clone());
    }
    let count = |form: &str| listed.iter().filter(|f| f["form"] == form).count();
    let (compiled, jit) = (count("compiled"), count("jit"));
    for form in ["jit", "stale", "interpreted"] {
        report[form] = json!(count(form));
    }
    report["functions"] = Value::Array(listed);
    if jit == 0 {
        return;
    }
    if compiled == 0 {
        report["form"] = json!("jit");
    }
    for (file, rewrites) in ours {
        plans.entry(file).or_default().extend(rewrites);
    }
    let (send, compiling) = channel();
    std::thread::spawn(move || {
        // The module may have unloaded meanwhile: then nobody takes the code.
        let _ = send.send(luna_jit::assemble(lowered, TIER_IDS));
    });
    let part = Part {
        code: Box::new(Tier {
            code: OnceLock::new(),
            compiling: Mutex::new(Some(compiling)),
        }),
        form: "jit",
        sites: crate::library::sites(&description, &source, program),
        layouts: description["layouts"].clone(),
        differs: OnceLock::new(),
    };
    let linked = linked.get_or_insert_with(|| Linked {
        module: typed.name.clone(),
        functions: HashMap::new(),
        keys: HashMap::new(),
        parts: Vec::new(),
    });
    for f in tiered {
        linked.keys.insert(f.key.clone(), f.id);
        linked.functions.insert(f.id, f);
    }
    linked.parts.push(part);
}
