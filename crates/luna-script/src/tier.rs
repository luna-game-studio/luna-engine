//! The typed tier: at a trusted script module's load, the functions `luna-tsc` types
//! completely are lowered by `luna-jit` and compiled off the frame: to machine code on another
//! thread natively, to WebAssembly by the browser on the web. They are linked by key as a
//! module library's are, after the library's own; until their code lands at a frame boundary
//! they run interpreted.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(not(target_arch = "wasm32"))]
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::sync::{Arc, Mutex, OnceLock};

use luna_abi::status;
use luna_app::host_table;
use luna_ecs::RawChunk;
use serde_json::{Value, json};

use crate::library::{Code, Function, Kept, Linked, Part, TIER_IDS};
use crate::source::Program;
use crate::testing::Jit;
use crate::transform::Rewrite;

#[cfg(target_arch = "wasm32")]
use crate::web::TierCompile as Compile;

/// A compile's code and how long it took in milliseconds, or why there is none.
pub(crate) type Compiled = Result<(luna_jit::Library, f64), String>;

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
    /// Starts compiling the functions of `lowered` that `reuse` does not keep.
    fn start(lowered: luna_jit::flat::Lowered, reuse: Option<luna_jit::Reuse>) -> Compile {
        let (send, compiling) = channel();
        std::thread::spawn(move || {
            let code = luna_jit::assemble(lowered, TIER_IDS, reuse.as_ref());
            let timed = code.map(|c| {
                let ms = c
                    .compile_times
                    .iter()
                    .sum::<std::time::Duration>()
                    .as_secs_f64()
                    * 1e3;
                (c, ms)
            });
            // The module may have unloaded meanwhile: then nobody takes the code.
            let _ = send.send(timed);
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

/// The first id of the interpreted functions the typed tier's code calls. A function keeps
/// its id across the loads that keep code, which names it by that id.
const SCRIPT_IDS: u32 = 0xE000_0000;

/// A module's functions in the typed tier.
struct Tier {
    /// The functions kept from the module's last load, whose code is there from the start.
    kept: Option<Arc<luna_jit::Library>>,
    /// Every function, once the compile landed.
    code: OnceLock<Arc<luna_jit::Library>>,
    /// The compile, and whether what it ended with was taken.
    compiling: Mutex<Option<Compile>>,
    landed: AtomicBool,
    /// What the module's next load keeps code by. Each typed function's place in the
    /// library, by its key and fingerprint.
    functions: HashMap<(String, u64), usize>,
    /// The declarations the functions were typed against.
    environment: String,
    /// The fault sites (a function's key and an offset in it), the interpreted functions the
    /// code calls (key and signature) and the thrown texts, in the order of the numbers the
    /// code names them by.
    sites: Vec<(String, u32)>,
    scripts: Vec<(String, String)>,
    texts: Vec<String>,
}

impl Tier {
    /// The code that runs now.
    fn current(&self) -> Option<&Arc<luna_jit::Library>> {
        self.code.get().or(self.kept.as_ref())
    }
}

impl Code for Arc<Tier> {
    fn run_chunk(&self, system: u32, handle: u64, chunk: &RawChunk) -> i32 {
        let Some(code) = self.current() else {
            return status::NOT_FOUND;
        };
        let (entities, columns) = (chunk.entities.as_ptr().cast(), chunk.columns.as_ptr());
        // SAFETY: `handle` names the call in progress, and the chunk holds `len` entities
        // and the columns of the system's query terms, as a library's system takes them.
        unsafe { code.run_chunk(host_table(), system, handle, chunk.len, entities, columns) }
    }

    fn call(&self, function: u32, handle: u64, args: &[u8], out: &mut [u8]) -> i32 {
        match self.current() {
            // SAFETY: `handle` names the call in progress.
            Some(code) => unsafe { code.call(host_table(), function, handle, args, out) },
            None => status::NOT_FOUND,
        }
    }

    fn ready(&self, id: u32) -> bool {
        let place = id.checked_sub(TIER_IDS).map(|k| k as usize);
        place.is_some_and(|k| self.current().is_some_and(|code| code.has(k)))
    }

    fn land(&self, module: &str) -> Option<Result<f64, String>> {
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
        Some(match done {
            Ok((code, ms)) => {
                crate::testing::jit_landed(&code.compile_times);
                let _ = self.code.set(Arc::new(code));
                Ok(ms)
            }
            // The functions stay interpreted.
            Err(why) => {
                let why = format!("script module `{module}`: the typed tier: {why}");
                crate::testing::jit_failed(why.clone());
                Err(why)
            }
        })
    }
}

/// The place of `item` in `all`, added at the end when it is not there.
fn place<T: PartialEq>(all: &mut Vec<T>, item: T) -> u32 {
    let at = all.iter().position(|x| *x == item).unwrap_or_else(|| {
        all.push(item);
        all.len() - 1
    });
    at as u32
}

/// Types `typed` and gives the typed tier each function `linked` does not run from the
/// module's library: adds its part to `linked`, the rewrites of those functions to `plans`,
/// and their form and count to `report`. A function whose key and fingerprint `previous` (the
/// tier of the load a save replaces) has code for keeps that code, if both were typed against
/// the same declarations; the rest compiles on another thread.
pub(crate) fn link(
    typed: &luna_tsc::Module,
    program: &Program,
    previous: Option<Kept>,
    linked: &mut Option<Linked>,
    plans: &mut HashMap<String, Vec<Rewrite>>,
    report: &mut Value,
) {
    let previous = previous.and_then(|p| p.downcast::<Tier>().ok());
    let lowered = luna_tsc::typed(typed, TIER_IDS).and_then(|t| {
        let description: Value = serde_json::from_str(&t.description).map_err(|e| e.to_string())?;
        let mut functions = crate::library::described(&description)?;
        let environment = format!(
            "{:?}{:?}{}",
            typed.contracts, typed.provides, description["layouts"]
        );
        let previous = previous.filter(|p| p.environment == environment);
        let (mut sites, mut scripts, texts) = match &previous {
            Some(p) => (p.sites.clone(), p.scripts.clone(), p.texts.clone()),
            None => Default::default(),
        };
        let described = description["sites"].as_array().cloned().unwrap_or_default();
        let site = |s: &Value| {
            let key = s[0].as_str().unwrap_or_default().to_string();
            place(&mut sites, (key, s[1].as_u64().unwrap_or(0) as u32))
        };
        let mut names = luna_jit::lower::Names {
            sites: described.iter().map(site).collect(),
            scripts: Vec::new(),
            texts,
        };
        for f in functions.iter_mut().filter(|f| f.kind == "script") {
            let script = (f.key.clone(), f.sig().unwrap_or_default());
            f.id = SCRIPT_IDS + place(&mut scripts, script);
            names.scripts.push(f.id);
        }
        let lowered = luna_jit::lower::lower(&t, POINTER, names)?;
        let source = crate::library::source(program)?;
        let tier = Tier {
            kept: None,
            code: OnceLock::new(),
            compiling: Mutex::new(None),
            landed: AtomicBool::new(false),
            functions: HashMap::new(),
            environment,
            sites,
            scripts,
            texts: lowered.texts.clone(),
        };
        let layouts = description["layouts"].clone();
        Ok((tier, previous, functions, lowered, source, layouts))
    });
    let (mut tier, previous, functions, lowered, source, layouts) = match lowered {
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
    // The typed functions, in the order of their ids, by key and fingerprint.
    let typed_functions = functions.iter().filter(|f| f.kind != "script");
    let places = typed_functions
        .filter_map(|f| Some(((f.key.clone(), f.fingerprint?), (f.id - TIER_IDS) as usize)));
    tier.functions = places.collect();
    #[cfg(not(target_arch = "wasm32"))]
    let compile = {
        let reuse = previous.and_then(|p| {
            let library = p.current()?.clone();
            let mut keep = vec![None; tier.functions.len()];
            for (function, k) in &tier.functions {
                keep[*k] = p
                    .functions
                    .get(function)
                    .copied()
                    .filter(|j| library.has(*j));
            }
            Some(luna_jit::Reuse { library, keep })
        });
        if let Some(reuse) = &reuse {
            let kept = luna_jit::Library::keeping(&lowered, TIER_IDS, Some(reuse));
            tier.kept = Some(Arc::new(kept));
        }
        Compile::start(lowered, reuse)
    };
    // Nothing reloads a module for a save there, so no load keeps code.
    #[cfg(target_arch = "wasm32")]
    let compile = {
        let _ = previous;
        Compile::start(lowered)
    };
    tier.compiling = Mutex::new(Some(compile));
    let sites = json!({ "sites": tier.sites });
    let tier = Arc::new(tier);
    let part = Part {
        code: Box::new(tier.clone()),
        form: "jit",
        sites: crate::library::sites(&sites, &source, program),
        layouts,
        differs: OnceLock::new(),
    };
    let linked = linked.get_or_insert_with(|| Linked {
        module: typed.name.clone(),
        functions: HashMap::new(),
        keys: HashMap::new(),
        parts: Vec::new(),
        kept: None,
    });
    for f in tiered {
        linked.keys.insert(f.key.clone(), f.id);
        linked.functions.insert(f.id, f);
    }
    linked.parts.push(part);
    linked.kept = Some(tier);
}
