//! The typed tier: at a trusted script module's load, the functions `luna-tsc` types
//! completely are lowered by `luna-jit` and compiled off the frame: to machine code on another
//! thread natively, to WebAssembly by the browser on the web. They are linked by key as a
//! module library's are, after the library's own; until their code lands at a frame boundary
//! they run interpreted.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(not(target_arch = "wasm32"))]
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

#[cfg(target_arch = "wasm32")]
use crate::web::TierCompile as Compile;

/// A compile's code, or why there is none.
pub(crate) type Compiled = Result<luna_jit::Library, String>;

/// The width of a pointer in the code the tier generates.
const POINTER: luna_jit::flat::T = if cfg!(target_arch = "wasm32") {
    luna_jit::flat::T::I32
} else {
    luna_jit::flat::T::I64
};

/// A load's functions compiling on another thread.
#[cfg(not(target_arch = "wasm32"))]
struct Compile(Receiver<Compiled>);

#[cfg(not(target_arch = "wasm32"))]
impl Compile {
    /// Starts compiling the functions of `lowered`.
    fn start(lowered: luna_jit::flat::Lowered) -> Compile {
        let (send, compiling) = channel();
        std::thread::spawn(move || {
            // The module may have unloaded meanwhile: then nobody takes the code.
            let _ = send.send(luna_jit::assemble(lowered, TIER_IDS));
        });
        Compile(compiling)
    }

    /// What the compile ended with, once it has; `wait` blocks until then.
    fn done(&self, wait: bool) -> Option<Compiled> {
        let done = match wait {
            true => self.0.recv().map_err(|_| TryRecvError::Disconnected),
            false => self.0.try_recv(),
        };
        match done {
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => {
                Some(Err("the compile ended without a result".into()))
            }
            Ok(done) => Some(done),
        }
    }
}

/// A module's functions in the typed tier. Every load compiles all of them from its own
/// source: no code of an earlier load runs in a later one.
struct Tier {
    /// The functions' code, once the compile landed.
    code: OnceLock<luna_jit::Library>,
    /// The compile, and whether what it ended with was taken.
    compiling: Mutex<Option<Compile>>,
    landed: AtomicBool,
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

    fn ready(&self, _id: u32) -> bool {
        self.code.get().is_some()
    }

    fn land(&self, module: &str) -> Option<String> {
        if self.landed.load(Ordering::Relaxed) {
            return None;
        }
        let compiling = self.compiling.lock().unwrap();
        let wait = match crate::testing::jit() {
            Some(Jit::Hold) => return None,
            mode => mode == Some(Jit::Wait),
        };
        let done = compiling.as_ref()?.done(wait)?;
        self.landed.store(true, Ordering::Relaxed);
        match done {
            Ok(code) => {
                crate::testing::jit_landed(&code.compile_times);
                let _ = self.code.set(code);
                None
            }
            // The functions stay interpreted.
            Err(why) => {
                let why = format!("script module `{module}`: the typed tier: {why}");
                crate::testing::jit_failed(why.clone());
                Some(why)
            }
        }
    }
}

/// Types `typed` and gives the typed tier its functions, for a module whose library linked
/// no function (a library links every function or none; a module crate's still runs its Rust
/// part): makes `linked` of them, or adds them to it, adds their
/// rewrites to `plans`, and their form and count to `report`. The functions compile off the
/// frame, all of them at every load.
pub(crate) fn link(
    typed: &luna_tsc::Module,
    program: &Program,
    linked: &mut Option<Linked>,
    plans: &mut HashMap<String, Vec<Rewrite>>,
    report: &mut Value,
) {
    let lowered = luna_tsc::typed(typed, TIER_IDS).and_then(|t| {
        let description: Value = serde_json::from_str(&t.description).map_err(|e| e.to_string())?;
        let functions = crate::library::described(&description)?;
        let lowered = luna_jit::lower::lower(&t, TIER_IDS, POINTER)?;
        let source = crate::library::source(program)?;
        Ok((description, functions, lowered, source))
    });
    let (description, functions, mut lowered, source) = match lowered {
        Ok(l) => l,
        Err(why) => {
            let name = &typed.name;
            crate::testing::jit_failed(format!("script module `{name}`: the typed tier: {why}"));
            report["jit_error"] = json!(why);
            return;
        }
    };
    let by_key: HashMap<&str, &Function> = functions.iter().map(|f| (f.key.as_str(), f)).collect();
    // Refused on both targets, so a module runs the same functions compiled natively and on
    // the web.
    let refused: HashMap<u32, String> = (luna_jit::wasm::refuse(&mut lowered).into_iter())
        .map(|(k, why)| (TIER_IDS + k as u32, why))
        .collect();
    // Every function is listed as interpreted so far, or stale for a stale library.
    let mut listed = match report["functions"].take() {
        Value::Array(listed) => listed,
        _ => (source.iter())
            .map(|f| crate::library::listing(program, f, "interpreted"))
            .collect(),
    };
    let mut ours: HashMap<String, Vec<Rewrite>> = HashMap::new();
    let mut tiered = Vec::new();
    let reasons = description["interpreted"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    for (f, entry) in source.iter().zip(&mut listed) {
        let Some(d) = by_key.get(f.key.as_str()) else {
            // Why the typer left it interpreted.
            if let Some(w) = reasons.iter().find(|w| w[0] == f.key.as_str()) {
                (entry["reason"], entry["detail"]) = (w[1].clone(), w[2].clone());
            }
            continue;
        };
        // An interpreted function the tier's code calls keeps its form.
        if d.kind != "script" {
            if let Some(why) = refused.get(&d.id) {
                entry["reason"] = json!(format!("the typed tier: {why}"));
                continue;
            }
            entry["form"] = json!("jit");
        }
        let rewrite = crate::library::rewrite(f, d);
        ours.entry(f.file.clone()).or_default().extend(rewrite);
        tiered.push((*d).clone());
    }
    // The cells the tier's functions use are the cell block's, wherever the source uses them.
    // Without them nothing links, and every function is listed as it then runs: interpreted.
    let used = tiered.iter().flat_map(|f| f.cells.iter().copied());
    let used: std::collections::BTreeSet<usize> = used.collect();
    let cells = match tiered.is_empty() {
        true => Ok(0),
        false => crate::library::cell_rewrites(&description, used, program, &source, &mut ours),
    };
    let cells = cells.inspect_err(|why| {
        report["jit_error"] = json!(why);
        for f in listed.iter_mut().filter(|f| f["form"] == "jit") {
            f["form"] = json!("interpreted");
        }
    });
    let count = |form: &str| listed.iter().filter(|f| f["form"] == form).count();
    let jit = count("jit");
    // A stale library's count stays what it was: every function it compiled.
    for form in ["jit", "interpreted"] {
        report[form] = json!(count(form));
    }
    report["functions"] = Value::Array(listed);
    let Ok(cells) = cells else {
        return;
    };
    if jit == 0 {
        return;
    }
    report["form"] = json!("jit");
    for (file, rewrites) in ours {
        plans.entry(file).or_default().extend(rewrites);
    }
    let tier = Tier {
        code: OnceLock::new(),
        compiling: Mutex::new(Some(Compile::start(lowered))),
        landed: AtomicBool::new(false),
    };
    let part = Part {
        code: Box::new(tier),
        form: "jit",
        sites: crate::library::sites(&description, &source, program),
        layouts: description["layouts"].clone(),
        differs: OnceLock::new(),
    };
    // A module crate's library stays linked for its Rust part.
    let linked = linked.get_or_insert_with(|| Linked::new(&typed.name));
    linked.enums = crate::library::enums(&description, plans);
    linked.cells = cells;
    report["link"] = json!(linked.link);
    for f in tiered {
        linked.keys.insert(f.key.clone(), f.id);
        linked.functions.insert(f.id, f);
    }
    linked.parts.push(part);
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::sync::Arc;

    use super::*;
    use crate::source::Source;

    #[test]
    fn a_module_the_tier_cannot_lower_is_a_failure_the_checks_of_a_module_collect() {
        let file = |text: &str| ("main.ts".to_string(), text.to_string());
        let files = BTreeMap::from([file("export function load() {}")]);
        let source = Source::Files(Arc::new(files));
        let no_import = |_: &str| Err(String::new());
        let program = Program::build(&source, "main.ts", false, true, no_import).unwrap();
        // The tier is handed text the typer refuses, as a lowering that fails is refused.
        let typed = luna_tsc::Module {
            name: "t.refused".into(),
            files: vec![file("export function load() {")],
            contracts: Vec::new(),
            provides: Vec::new(),
        };
        crate::testing::jit_failures();
        let (mut linked, mut plans, mut report) = (None, HashMap::new(), json!({}));
        link(&typed, &program, &mut linked, &mut plans, &mut report);
        assert!(linked.is_none());
        let why = report["jit_error"]
            .as_str()
            .expect("why the tier compiles nothing");
        let failures = crate::testing::jit_failures();
        assert_eq!(failures.len(), 1, "{failures:?}");
        assert!(
            failures[0].contains("`t.refused`") && failures[0].contains(why),
            "{failures:?}"
        );
    }
}
