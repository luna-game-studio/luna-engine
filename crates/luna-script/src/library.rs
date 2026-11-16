//! Module libraries: a script module's TypeScript compiled to Rust function by function, opened
//! when the module loads and linked, every function of it by its key, when the module loaded
//! has the fingerprint of the one the library was built from. Linked systems and
//! capability handlers run from the library; interpreted code enters linked helpers through
//! checked entries, and the library calls interpreted functions through the trampoline. Compiled
//! code reaches the host through `luna-app`'s host table, whose handle names a [`Call`]: it acts
//! on the scope of the call in progress with the checks interpreted calls get.

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, Weak};

use luna_abi::{LinkedModule, status};
use luna_app::{App, HostScope, NativeLibrary, with_handle};
use luna_ecs::{RawChunk, Registry};
use serde_json::{Value, json};

use crate::host::Host;
use crate::raw::{Fail, Scope};
use crate::source::Program;
use crate::transform::Rewrite;

/// The blob on the `luna.script` singleton that names each script module's library, as a JSON
/// object by module name: `{"file": path}` or `{"linked": n}`, with the `form` it runs in, and
/// `jit`, whether its loads use the typed tier, for a module that has it set.
pub const LIBRARIES: &str = "luna-script::libraries";

/// Marks a position compiled code reported, already in the TypeScript: source maps leave it.
pub(crate) const KEEP: &str = "\u{0}";

/// The `luna-tsc` major whose libraries this host links.
const LUNA_TSC: u64 = 0;

/// Where a script module's library comes from.
pub enum Library {
    /// A shared library, opened from a fresh shadow copy at every load of the module.
    File(PathBuf),
    /// A library linked into this binary (`linked()` of its `luna_module!`), as on the web.
    Linked(LinkedModule),
    /// None: the build has no library for the module, for the reason given, which
    /// `script.list` shows as its `library_error`.
    Missing(String),
}

/// The linked libraries `add_library` was given, by the number the blob names.
static LINKED: Mutex<Vec<LinkedModule>> = Mutex::new(Vec::new());

/// An id below the compiled functions' that names the library's part: the Rust part's own
/// systems, capabilities and API tables run in it.
const RUST_PART: u32 = 0;

/// The form a script module whose library the App names runs in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Form {
    /// Every function its library compiled runs compiled (the default).
    Compiled,
    /// Its TypeScript runs interpreted, or through the typed tier: no function of its library
    /// is linked. A module crate of Rust and TypeScript still opens its library for its Rust
    /// part.
    Interpreted,
}

impl Library {
    /// What the `LIBRARIES` blob holds of it.
    pub(crate) fn entry(self) -> Value {
        match self {
            Library::File(path) => json!({ "file": path.display().to_string() }),
            Library::Linked(m) => {
                let mut all = LINKED.lock().unwrap();
                all.push(m);
                json!({ "linked": all.len() - 1 })
            }
            Library::Missing(why) => json!({ "missing": why }),
        }
    }
}

/// Names `library` as script module `module`'s library: its next load links it. `luna.script`
/// must be added.
pub fn add_library(app: &mut App, module: &str, library: Library) {
    let entry = library.entry();
    update_entry(app, module, |e| *e = entry);
}

/// Runs script module `module` in `form` from its next load: the form of the library
/// [`add_library`] named for it, which must come first. `luna.script` must be added.
pub fn set_form(app: &mut App, module: &str, form: Form) -> Result<(), String> {
    if named(&app.registry, module).is_none_or(|e| e["file"].is_null() && e["linked"].is_null()) {
        return Err(format!(
            "script module `{module}` has no library to run in a form: name one first \
             (luna_script::add_library)"
        ));
    }
    let form = match form {
        Form::Compiled => "compiled",
        Form::Interpreted => "interpreted",
    };
    update_entry(app, module, |e| e["form"] = json!(form));
    Ok(())
}

/// Has the loads of script module `module` use the typed tier, or not, whatever
/// `ScriptSettings.jit` says, in a build that carries the tier. `luna.script` must be added.
pub fn set_jit(app: &mut App, module: &str, on: bool) {
    update_entry(app, module, |e| e["jit"] = json!(on));
}

/// Changes module `module`'s entry of the `LIBRARIES` blob with `f`.
fn update_entry(app: &mut App, module: &str, f: impl FnOnce(&mut Value)) {
    let registry = &mut app.registry;
    let (host, blob) = (
        registry.singleton(crate::MODULE),
        registry.register_blob(LIBRARIES),
    );
    let old = registry
        .blob(host, blob)
        .and_then(|b| serde_json::from_slice(b).ok());
    let mut all: serde_json::Map<String, Value> = old.unwrap_or_default();
    let entry = all.entry(module).or_insert_with(|| json!({}));
    let form = entry.get("form").cloned();
    let jit = entry.get("jit").cloned();
    f(entry);
    // A library named after the form or the tier keeps them.
    if let (Some(form), None) = (form, entry.get("form")) {
        entry["form"] = form;
    }
    if let (Some(jit), None) = (jit, entry.get("jit")) {
        entry["jit"] = jit;
    }
    registry.set_blob(
        host,
        blob,
        serde_json::to_vec(&all).expect("JSON serializes"),
    );
}

/// A luna type as the boundary encodes it, little-endian.
#[derive(Clone, Debug, PartialEq)]
enum Type {
    /// A number, an entity or a symbol: `f64`.
    Num,
    Entity,
    /// `u8` 0 or 1.
    Bool,
    /// A component or channel handle: its `u32` id.
    Handle,
    /// The current call's context: its `u32` slot, 0.
    Cx,
    Void,
    /// Its fields in order.
    Record(Vec<(String, Type)>),
    /// Its `u32` length, then its elements.
    Array(Box<Type>),
    /// A `Map`, which compiled code keeps to itself.
    Map,
}

impl Type {
    fn parse(v: &Value) -> Result<Type, String> {
        Ok(match v {
            Value::String(s) => match s.as_str() {
                "num" => Type::Num,
                "entity" => Type::Entity,
                "bool" => Type::Bool,
                "handle" => Type::Handle,
                "cx" => Type::Cx,
                "void" => Type::Void,
                other => return Err(format!("unknown type `{other}`")),
            },
            Value::Object(o) if o.contains_key("array") => {
                Type::Array(Box::new(Type::parse(&o["array"])?))
            }
            Value::Object(o) if o.contains_key("map") => Type::Map,
            Value::Object(o) => {
                let fields = o.get("record").and_then(Value::as_array);
                let fields = fields.ok_or_else(|| format!("unknown type {v}"))?;
                let field = |f: &Value| -> Result<(String, Type), String> {
                    let name = f[0].as_str().ok_or_else(|| format!("bad field {f}"))?;
                    Ok((name.to_string(), Type::parse(&f[1])?))
                };
                Type::Record(fields.iter().map(field).collect::<Result<_, _>>()?)
            }
            _ => return Err(format!("unknown type {v}")),
        })
    }

    /// Its letter in the runtime's checked entries and trampolines; records do not cross there.
    fn code(&self) -> Option<char> {
        Some(match self {
            Type::Num => 'n',
            Type::Entity => 'e',
            Type::Bool => 'b',
            Type::Handle => 'h',
            Type::Cx => 'c',
            Type::Void => 'v',
            Type::Record(_) | Type::Array(_) | Type::Map => return None,
        })
    }

    fn size(&self) -> usize {
        match self {
            Type::Num | Type::Entity => 8,
            Type::Bool => 1,
            Type::Handle | Type::Cx => 4,
            Type::Void | Type::Map => 0,
            Type::Record(fields) => fields.iter().map(|(_, t)| t.size()).sum(),
            // At least its length: a longer result is taken with a second call.
            Type::Array(_) => 4,
        }
    }

    /// Appends JSON `v` encoded as this type (a handle by its id); false when `v` is not of it.
    fn encode(&self, v: &Value, out: &mut Vec<u8>) -> bool {
        match (self, v) {
            (Type::Num | Type::Entity, Value::Number(n)) => {
                out.extend(n.as_f64().unwrap_or(f64::NAN).to_le_bytes());
                true
            }
            (Type::Bool, Value::Bool(b)) => {
                out.push(u8::from(*b));
                true
            }
            (Type::Handle, Value::Number(n)) => match n.as_u64().map(u32::try_from) {
                Some(Ok(id)) => {
                    out.extend(id.to_le_bytes());
                    true
                }
                _ => false,
            },
            (Type::Cx, _) => {
                out.extend(0u32.to_le_bytes());
                true
            }
            (Type::Record(fields), Value::Object(o)) => fields
                .iter()
                .all(|(name, t)| o.get(name).is_some_and(|v| t.encode(v, out))),
            _ => false,
        }
    }

    /// Decodes a value of this type from the front of `bytes` and writes it to `out` as
    /// `JSON.stringify` writes the interpreted value: the host parses both texts alike.
    fn json(&self, bytes: &mut &[u8], out: &mut String) -> Option<()> {
        fn take<'b>(bytes: &mut &'b [u8], n: usize) -> Option<&'b [u8]> {
            let (a, b) = bytes.split_at_checked(n)?;
            *bytes = b;
            Some(a)
        }
        match self {
            Type::Num | Type::Entity => {
                let x = f64::from_le_bytes(take(bytes, 8)?.try_into().ok()?);
                if x.is_finite() {
                    out.push_str(&luna_script_rt::num_to_string(x));
                } else {
                    out.push_str("null");
                }
            }
            Type::Bool => out.push_str(if take(bytes, 1)?[0] != 0 {
                "true"
            } else {
                "false"
            }),
            Type::Void => out.push_str("null"),
            Type::Record(fields) => {
                out.push('{');
                for (k, (name, t)) in fields.iter().enumerate() {
                    if k > 0 {
                        out.push(',');
                    }
                    out.push_str(&Value::from(name.as_str()).to_string());
                    out.push(':');
                    t.json(bytes, out)?;
                }
                out.push('}');
            }
            Type::Array(of) => {
                let n = u32::from_le_bytes(take(bytes, 4)?.try_into().ok()?);
                out.push('[');
                for k in 0..n {
                    if k > 0 {
                        out.push(',');
                    }
                    of.json(bytes, out)?;
                }
                out.push(']');
            }
            Type::Handle | Type::Cx | Type::Map => return None,
        }
        Some(())
    }
}

/// A function of the library's description.
#[derive(Clone, Debug)]
pub(crate) struct Function {
    pub(crate) key: String,
    /// `system`, `handler`, `api_entry`, `helper`, or `script` for an interpreted function
    /// the library calls through the trampoline.
    pub(crate) kind: String,
    pub(crate) id: u32,
    captures: Vec<(String, Type)>,
    params: Vec<Type>,
    result: Type,
    /// The module cells it reads or writes, by index.
    pub(crate) cells: Vec<usize>,
    /// The enums it was compiled against, by their place in the description.
    enums: Vec<u64>,
}

impl Function {
    fn parse(v: &Value) -> Result<Function, String> {
        let text = |k: &str| v[k].as_str().map(str::to_string);
        let key = text("key").ok_or("a function without a key")?;
        let id = v["id"].as_u64().and_then(|id| u32::try_from(id).ok());
        let types = |k: &str| {
            v.get(k)
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default()
        };
        let captures = types("captures");
        let captures = captures.iter().map(|c| {
            let name = c[0]
                .as_str()
                .ok_or_else(|| format!("`{key}`: bad capture {c}"))?;
            Ok((name.to_string(), Type::parse(&c[1])?))
        });
        Ok(Function {
            kind: text("kind").unwrap_or_default(),
            id: id.ok_or_else(|| format!("`{key}`: no id"))?,
            captures: captures.collect::<Result<_, String>>()?,
            params: types("params")
                .iter()
                .map(Type::parse)
                .collect::<Result<_, _>>()?,
            result: Type::parse(v.get("result").unwrap_or(&json!("void")))?,
            cells: (types("cells").iter())
                .filter_map(|k| k.as_u64().map(|k| k as usize))
                .collect(),
            enums: types("enums").iter().filter_map(Value::as_u64).collect(),
            key,
        })
    }

    /// Its parameters' and result's letters, `"enn:n"`; `None` if one does not cross.
    pub(crate) fn sig(&self) -> Option<String> {
        let params: Option<String> = self.params.iter().map(Type::code).collect();
        Some(format!("{}:{}", params?, self.result.code()?))
    }

    /// Its capture record from the values of its captures (JSON: numbers as their bits in 16
    /// hex digits, booleans, handles by id), in order.
    pub(crate) fn captures(&self, values: &Value) -> Result<Vec<u8>, String> {
        let values = values.as_array().map_or(&[][..], Vec::as_slice);
        let mut out = Vec::new();
        // A number comes as its bits in hex.
        let encode = |t: &Type, v: &Value, out: &mut Vec<u8>| match (t, v.as_str()) {
            (Type::Num | Type::Entity, Some(hex)) => match u64::from_str_radix(hex, 16) {
                Ok(bits) if hex.len() == 16 => {
                    out.extend(bits.to_le_bytes());
                    true
                }
                _ => false,
            },
            (Type::Num | Type::Entity, None) => false,
            _ => t.encode(v, out),
        };
        let fits = values.len() == self.captures.len()
            && (self.captures.iter().zip(values)).all(|((_, t), v)| encode(t, v, &mut out));
        if !fits {
            let names: Vec<&str> = self.captures.iter().map(|(n, _)| n.as_str()).collect();
            return Err(format!(
                "`{}` captures {names:?}, given {}",
                self.key,
                Value::from(values)
            ));
        }
        crate::testing::CAPTURES.set(crate::testing::CAPTURES.get() + 1);
        Ok(out)
    }
}

/// The first id of the functions the typed tier compiles; a library's are below it.
pub(crate) const TIER_IDS: u32 = 0xC000_0000;

/// Compiled code as a call into it uses it: a module library, or the typed tier's code.
pub(crate) trait Code: Send + Sync {
    /// Runs system `system` over `chunk` in the call `handle` names: 0 or a negative status.
    fn run_chunk(&self, system: u32, handle: u64, chunk: &RawChunk) -> i32;
    /// Runs function `function` with `args` encoded by its parameters: the length of its
    /// encoded result in `out`, or a negative status.
    fn call(&self, function: u32, handle: u64, args: &[u8], out: &mut [u8]) -> i32;
    /// Whether function `id` can run: the typed tier's do once their code landed.
    fn ready(&self, _id: u32) -> bool {
        true
    }
    /// At a frame boundary: links code that finished compiling. Why a compile's code did
    /// not arrive, once.
    fn land(&self, _module: &str) -> Option<String> {
        None
    }
    /// A module crate's Rust part's load in the call `handle` names: 0 or a negative status.
    fn load(&self, _handle: u64) -> i32 {
        status::OK
    }
    /// The Rust part's capability `capability` with the JSON `args`.
    fn invoke(&self, _capability: u32, _handle: u64, _args: &[u8]) -> i32 {
        status::NOT_FOUND
    }
    /// Entry `entry` of the Rust part's API table `api`.
    fn api_call(
        &self,
        _api: u32,
        _entry: u32,
        _handle: u64,
        _input: &[u8],
        _out: &mut [u8],
    ) -> i32 {
        status::NOT_FOUND
    }
    fn unload(&mut self) {}
}

impl Code for NativeLibrary {
    fn load(&self, handle: u64) -> i32 {
        NativeLibrary::load(self, handle)
    }

    fn run_chunk(&self, system: u32, handle: u64, chunk: &RawChunk) -> i32 {
        NativeLibrary::run_chunk(self, system, handle, chunk)
    }

    fn call(&self, function: u32, handle: u64, args: &[u8], out: &mut [u8]) -> i32 {
        NativeLibrary::call(self, function, handle, args, out)
    }

    fn invoke(&self, capability: u32, handle: u64, args: &[u8]) -> i32 {
        NativeLibrary::invoke(self, capability, handle, args)
    }

    fn api_call(&self, api: u32, entry: u32, handle: u64, input: &[u8], out: &mut [u8]) -> i32 {
        NativeLibrary::api_call(self, api, entry, handle, input, out)
    }

    fn unload(&mut self) {
        NativeLibrary::unload(self);
    }
}

/// Code linked against a module's source, with what its description says of it.
pub(crate) struct Part {
    pub(crate) code: Box<dyn Code>,
    /// The form of the functions it runs: `compiled` for a library, `jit` for the typed tier.
    pub(crate) form: &'static str,
    /// Each fault site's frame, `    at <name> (<file>:<line>:<column>)`, if its function is
    /// in the source.
    pub(crate) sites: Vec<Option<String>>,
    /// The component and channel layouts the code was typed against.
    pub(crate) layouts: Value,
    /// Why the layouts differ from the Registry's, once compared.
    pub(crate) differs: OnceLock<Option<String>>,
}

/// A module's compiled code linked against its source: its library, or the typed tier's code
/// when the library links nothing.
pub(crate) struct Linked {
    pub(crate) module: String,
    /// The linked functions, by id.
    pub(crate) functions: HashMap<u32, Function>,
    /// The linked functions' ids, by key.
    pub(crate) keys: HashMap<String, u32>,
    pub(crate) parts: Vec<Part>,
    /// The compiled helpers a call could not take the captures of, by key: how many calls ran
    /// the interpreted body for that, and why the last one did.
    mismatches: Mutex<BTreeMap<String, (u64, String)>>,
    /// The entries of provided tables that run interpreted since the runtime's table is not
    /// the one their code was typed against: why, by key.
    api_errors: Mutex<BTreeMap<String, String>>,
    /// The enums the code was compiled against: each one's file and variable.
    pub(crate) enums: Vec<(String, String)>,
    /// The copy of the library file the code was opened from, removed when the code is.
    pub(crate) shadow: Option<PathBuf>,
    /// How many module cells the library's description lists.
    pub(crate) cells: usize,
    /// Once the module's top level has run and the runtime has looked at each enum's object:
    /// why an enum is not the constants the code holds for it, by its place in `enums`.
    /// Every context of the module looks at its own objects, and an enum one of them finds
    /// unlike is unlike for all.
    unlike: Mutex<Option<BTreeMap<u64, String>>>,
    /// Whether the library's compiled TypeScript functions are linked.
    pub(crate) ts: bool,
    /// Whether the Rust part's load succeeded, after which its `unload` runs.
    rust_loaded: AtomicBool,
    /// For a module crate of Rust and TypeScript, its Rust part as the library's description
    /// gives it: its `layout!` components and public functions.
    pub(crate) rust: Option<Value>,
}

/// The code modules run with now, by the id of their App's Registry and the module's name:
/// what changes while a module runs is read from it when `script.list` is asked, since a
/// system may not write the host's blob. Nothing of it enters the Registry, whose contents
/// must not depend on what else the process ran.
static LIVE: Mutex<Vec<(u64, Weak<Linked>)>> = Mutex::new(Vec::new());

/// Lets `script.list` of the Registry numbered `registry` read `linked` for as long as its
/// module keeps it, in place of the module's earlier code.
pub(crate) fn watch(registry: u64, linked: &Arc<Linked>) {
    let mut live = LIVE.lock().unwrap();
    live.retain(|(r, l)| {
        l.upgrade()
            .is_some_and(|l| (*r, &l.module) != (registry, &linked.module))
    });
    live.push((registry, Arc::downgrade(linked)));
}

/// The code module `module` of the Registry numbered `registry` runs with, if it runs with
/// linked code.
pub(crate) fn live(registry: u64, module: &str) -> Option<Arc<Linked>> {
    let live = LIVE.lock().unwrap();
    (live.iter().filter(|(r, _)| *r == registry))
        .filter_map(|(_, l)| l.upgrade())
        .find(|l| l.module == module)
}

/// A library that links nothing: the module runs interpreted and `script.list` says why.
fn unlinked(library: Value, why: String) -> (Option<Linked>, HashMap<String, Vec<Rewrite>>, Value) {
    let report = json!({ "form": "interpreted", "library": library, "library_error": why });
    (None, HashMap::new(), report)
}

/// What the `LIBRARIES` blob names as module `module`'s library, or the check in progress
/// gives it.
fn named(registry: &Registry, module: &str) -> Option<Value> {
    let named = entry(registry, module).filter(|e| !e["file"].is_null() || !e["linked"].is_null());
    named.or_else(|| crate::testing::library(module))
}

/// Module `module`'s entry of the `LIBRARIES` blob, which may set its typed tier and name no
/// library.
fn entry(registry: &Registry, module: &str) -> Option<Value> {
    (registry.find_singleton(crate::MODULE))
        .zip(registry.blob_id(LIBRARIES))
        .and_then(|(e, b)| registry.blob(e, b))
        .and_then(|b| serde_json::from_slice::<Value>(b).ok())
        .and_then(|all| all.get(module).cloned())
}

/// The library file the `LIBRARIES` blob names for script module `module`, if it names one.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn file(registry: &Registry, module: &str) -> Option<String> {
    named(registry, module)?["file"]
        .as_str()
        .map(str::to_string)
}

/// Whether script module `module` ships compiled: a library is named for it. Its interpreted
/// runs then use `luna.math` and `**` is `Math.pow`, so both forms compute the same bits.
pub(crate) fn ships(registry: &Registry, module: &str) -> bool {
    named(registry, module).is_some() || crate::testing::ships(module)
}

/// The name QuickJS-NG gives the function of `key` in a stack: its binding or property name,
/// `<anonymous>` for a callback passed by argument.
fn frame_name(key: &str) -> &str {
    let last = key.rsplit(['#', '/']).next().unwrap_or(key);
    if last.ends_with(']') {
        "<anonymous>"
    } else {
        last.rsplit('.').next().unwrap_or(last)
    }
}

/// The targets the typed tier compiles for: WebAssembly on the web; natively x86-64 and
/// aarch64 on Linux, Windows, macOS and Android. Never iOS or a console, which forbid code
/// generated while the game runs.
const TIER_TARGET: bool = cfg!(any(
    target_arch = "wasm32",
    all(
        any(target_arch = "x86_64", target_arch = "aarch64"),
        any(
            target_os = "linux",
            target_os = "windows",
            target_os = "macos",
            target_os = "android"
        )
    )
));

/// Whether the loads of script module `module` use the typed tier: never a sandboxed one's,
/// and otherwise as [`set_jit`] set for it or else `ScriptSettings.jit` says, in a build that
/// carries it for its target.
pub(crate) fn tiered(registry: &Registry, sandboxed: bool, module: &str) -> bool {
    if !cfg!(feature = "jit") || !TIER_TARGET || sandboxed {
        return false;
    }
    // A page that refused the tier's code once is not asked again.
    #[cfg(all(feature = "jit", target_arch = "wasm32"))]
    if crate::web::tier_refused() {
        return false;
    }
    let set = entry(registry, module).and_then(|e| e["jit"].as_bool());
    match crate::testing::jit() {
        Some(mode) => mode != crate::testing::Jit::Off,
        None if set.is_some() => set == Some(true),
        None => match crate::settings(registry).jit {
            crate::JIT_ON => true,
            crate::JIT_OFF => false,
            _ => cfg!(debug_assertions),
        },
    }
}

/// Adds to `plans` the rewrite of each cell of `description` in `used`, the cells the linked
/// functions use: the description names each, and the source, which is the code's own, says
/// where its declaration and uses are. How many cells the description lists.
pub(crate) fn cell_rewrites(
    description: &Value,
    used: impl IntoIterator<Item = usize>,
    program: &Program,
    source: &[luna_tsc::front::Function],
    plans: &mut HashMap<String, Vec<Rewrite>>,
) -> Result<usize, String> {
    let cell_list = description["cells"].as_array().cloned().unwrap_or_default();
    for k in used {
        let found = cell_list.get(k).and_then(|c| {
            let file = c["file"].as_str()?;
            let (file, text) = program.sources.iter().find(|(p, _)| p == file)?;
            let same = |x: &luna_tsc::front::Cell| {
                Some(x.name.as_str()) == c["name"].as_str()
                    && x.function.as_deref() == c["function"].as_str()
            };
            let cell = luna_tsc::front::cells(file, text, source)
                .into_iter()
                .find(same)?;
            Some((file, cell))
        });
        let Some((file, cell)) = found else {
            return Err(format!("the library's cell {k} is no cell of the module"));
        };
        plans.entry(file.clone()).or_default().push(Rewrite::Cell {
            index: k as u32,
            init: cell.init.0,
            uses: cell.uses.clone(),
        });
    }
    Ok(cell_list.len())
}

/// The module's functions as its source names them, in the order `luna-tsc` numbers them.
pub(crate) fn source(program: &Program) -> Result<Vec<luna_tsc::front::Function>, String> {
    let files: Vec<(&str, &str)> = (program.sources.iter())
        .map(|(p, t)| (p.as_str(), t.as_str()))
        .collect();
    luna_tsc::front::functions(&files).map_err(|why| format!("reading the source: {why}"))
}

/// The text of the program's file `file`.
fn text<'p>(program: &'p Program, file: &str) -> Option<&'p String> {
    let found = program.sources.iter().find(|(p, _)| p == file);
    found.map(|(_, t)| t)
}

/// `script.describe`'s entry of source function `f`, which runs in `form`.
pub(crate) fn listing(program: &Program, f: &luna_tsc::front::Function, form: &str) -> Value {
    let at = text(program, &f.file).map(|t| crate::transform::line_col(t, f.start));
    let at = at.map_or(String::new(), |(l, c)| format!("{}:{l}:{c}", f.file));
    json!({ "key": f.key, "at": at, "form": form, "reason": null })
}

/// What linking `d`, the compiled body of source function `f` or the description of an
/// interpreted one compiled code calls, changes in the function's file.
pub(crate) fn rewrite(f: &luna_tsc::front::Function, d: &Function) -> Option<Rewrite> {
    let names = || d.captures.iter().map(|(n, _)| n.clone()).collect();
    // Declared inside another function: its key's path past the file is not a bare name.
    let nested = f.key[f.file.len() + 1..].contains('/');
    match (d.kind.as_str(), d.sig()) {
        ("system" | "handler" | "api_entry", _) => Some(Rewrite::Tag {
            start: f.start,
            key: f.key.clone(),
            captures: names(),
        }),
        ("helper", Some(sig)) => Some(Rewrite::Entry {
            start: f.start,
            id: d.id,
            sig,
            captures: names(),
            nested,
        }),
        // Only a top-level function is in scope where the registration goes.
        ("script", Some(sig)) if !nested => Some(Rewrite::Script {
            id: d.id,
            sig,
            name: frame_name(&f.key).to_string(),
        }),
        _ => None,
    }
}

/// The frame of each fault site `description` lists, by the functions of `source`.
pub(crate) fn sites(
    description: &Value,
    source: &[luna_tsc::front::Function],
    program: &Program,
) -> Vec<Option<String>> {
    let starts: HashMap<&str, (&str, u32)> = source
        .iter()
        .map(|f| (f.key.as_str(), (f.file.as_str(), f.start)))
        .collect();
    let sites = description["sites"].as_array().cloned().unwrap_or_default();
    let sites = sites.iter().map(|s| {
        let (key, offset) = (s[0].as_str()?, s[1].as_u64()? as u32);
        let (file, start) = *starts.get(key)?;
        let (line, col) = crate::transform::line_col(text(program, file)?, start + offset);
        let (file, line, col) = program.author(file, line, col);
        Some(format!(
            "    at {} ({file}{KEEP}:{line}:{col})",
            frame_name(key)
        ))
    });
    sites.collect()
}

/// The enums `description` says its code was compiled against, each one's file and
/// variable; adds to `plans` the rewrite of each one's file that checks its object.
pub(crate) fn enums(
    description: &Value,
    plans: &mut HashMap<String, Vec<Rewrite>>,
) -> Vec<(String, String)> {
    let described = description["enums"].as_array().cloned().unwrap_or_default();
    let mut enums = Vec::new();
    for (id, e) in described.iter().enumerate() {
        let text = |k: &str| e[k].as_str().unwrap_or_default().to_string();
        let (file, name) = (text("file"), text("name"));
        plans.entry(file.clone()).or_default().push(Rewrite::Enum {
            id: id as u32,
            name: name.clone(),
            members: e["members"].to_string(),
        });
        enums.push((file, name));
    }
    enums
}

/// The functions `description` lists.
pub(crate) fn described(description: &Value) -> Result<Vec<Function>, String> {
    let functions = description["functions"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    functions.iter().map(Function::parse).collect()
}

/// Links module `module`'s compiled code: its library when the App names one and it was built
/// from the module `program` is, else with `tier` (the module as `luna-tsc` types it) the
/// typed tier's code. Gives the code (none for a sandboxed module, whose code stays
/// interpreted), the rewrites of the files whose functions are linked, and what `script.list`
/// and `script.describe` show of it. `contract` gives the contract of a module this one
/// requires, as the compiler takes it.
pub(crate) fn link(
    registry: &Registry,
    module: &str,
    sandboxed: bool,
    program: &Program,
    contract: &dyn Fn(&str) -> Option<luna_tsc::Contract>,
    tier: Option<luna_tsc::Module>,
) -> (Option<Linked>, HashMap<String, Vec<Rewrite>>, Value) {
    #[cfg_attr(not(feature = "jit"), allow(unused_mut))]
    let (mut linked, mut plans, mut report) =
        link_library(registry, module, sandboxed, program, contract);
    #[cfg(feature = "jit")]
    if linked.as_ref().is_none_or(|l| !l.ts)
        && let Some(typed) = tier
    {
        // Typed without the Rust part of a module crate, whose calls the tier does not lower:
        // the functions that make one keep their interpreted bodies.
        crate::tier::link(&typed, program, &mut linked, &mut plans, &mut report);
    }
    #[cfg(not(feature = "jit"))]
    let _ = tier;
    (linked, plans, report)
}

/// Opens and links module `module`'s library when the App names one: none for a sandboxed
/// module, and none for a library built from another module than `program` is.
fn link_library(
    registry: &Registry,
    module: &str,
    sandboxed: bool,
    program: &Program,
    contract: &dyn Fn(&str) -> Option<luna_tsc::Contract>,
) -> (Option<Linked>, HashMap<String, Vec<Rewrite>>, Value) {
    let Some(entry) = named(registry, module) else {
        let mut report = json!({ "form": "interpreted", "library": null });
        if let Some(why) = entry(registry, module).filter(|e| e["missing"].is_string()) {
            report["library_error"] = why["missing"].clone();
        }
        return (None, HashMap::new(), report);
    };
    let linked = entry["linked"].as_u64();
    let linked = linked.and_then(|n| LINKED.lock().unwrap().get(n as usize).copied());
    let library = match (entry["file"].as_str(), linked) {
        (Some(path), _) => json!(path),
        (None, Some(_)) => json!(module),
        (None, None) => return unlinked(entry, "the library is not linked into this build".into()),
    };
    // Checked before anything is opened: opening a library runs its initialisers.
    if sandboxed {
        let why = "compiled code is trusted native code, and the App sandboxes script modules \
                   (ScriptSettings.trust is 1): the module runs interpreted";
        return unlinked(library, why.into());
    }
    let opened = match (entry["file"].as_str(), linked) {
        (Some(path), _) => {
            crate::testing::OPENED.set(crate::testing::OPENED.get() + 1);
            NativeLibrary::open(path.as_ref())
        }
        (None, m) => Ok(NativeLibrary::linked(&m.expect("a linked library").entries)),
    };
    let lib = match opened {
        Ok(lib) => lib,
        Err(why) => return unlinked(library, why),
    };
    let described = lib
        .compiled()
        .ok_or("the library has no compiled functions".to_string());
    let described = described.and_then(|d| {
        let d: Value = serde_json::from_slice(d).map_err(|e| format!("its description: {e}"))?;
        let functions = self::described(&d)?;
        Ok((d, functions))
    });
    let (description, functions) = match described {
        Ok(d) => d,
        Err(why) => return unlinked(library, why),
    };
    let build = description["build"].clone();
    let (major, built_for) = (description["luna_tsc"].as_u64(), &description["module"]);
    if major != Some(LUNA_TSC) {
        let why = format!(
            "the library was built by luna-tsc {}, and this host links luna-tsc {LUNA_TSC}",
            major.map_or("?".into(), |m| m.to_string())
        );
        return unlinked(library, why);
    }
    if built_for != module {
        let why = format!("the library was built for module {built_for}, not `{module}`");
        return unlinked(library, why);
    }
    // Checked before any of its code runs: on a CPU without them it would fault.
    if !luna_app::cpu::runs(description["cpu"].as_str().unwrap_or("baseline")) {
        let why = "the library was built for x86-64-v3 (AVX2, FMA, BMI1, BMI2, LZCNT, MOVBE), \
                   which this CPU lacks: build it with `cpu = \"baseline\"` to run it compiled";
        return unlinked(library, why.into());
    }
    let files: Vec<(&str, &str)> = (program.sources.iter())
        .map(|(p, t)| (p.as_str(), t.as_str()))
        .collect();
    let source = match source(program) {
        Ok(f) => f,
        Err(why) => return unlinked(library, why),
    };
    let by_key: HashMap<&str, &Function> = functions.iter().map(|f| (f.key.as_str(), f)).collect();
    // The module's functions as `script.describe` lists them, each in the form `form` gives
    // the library's function of its key.
    let reasons = description["interpreted"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let list = |form_of: &dyn Fn(&Function) -> &'static str| -> Vec<Value> {
        let listed = source.iter().map(|f| {
            let ours = by_key.get(f.key.as_str());
            let form = ours.map_or("interpreted", |d| form_of(d));
            let mut entry = listing(program, f, form);
            // Why the build left it interpreted; a function the library does not know was
            // added or renamed since.
            let why = reasons.iter().find(|w| w[0] == f.key.as_str());
            let (reason, detail) = match (form, why) {
                ("interpreted", Some(w)) => (w[1].clone(), w[2].clone()),
                ("interpreted", None) if ours.is_none() => {
                    (Value::Null, json!("the library was built without it"))
                }
                ("stale", _) => (
                    Value::Null,
                    json!("compiled, but the module changed since the library was built"),
                ),
                _ => (Value::Null, Value::Null),
            };
            entry["reason"] = reason;
            entry["detail"] = detail;
            entry
        });
        listed.collect()
    };
    let count = |listed: &[Value], form: &str| listed.iter().filter(|f| f["form"] == form).count();
    // What the library holds of the module is true of the module it was built from, and of
    // no other: the same name, files and contracts, byte for byte.
    let typed = description["contracts"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let typed: Option<Vec<luna_tsc::Contract>> =
        typed.iter().map(|m| contract(m.as_str()?)).collect();
    let ours = typed.map(|typed| luna_tsc::fingerprint(module, &files, &typed));
    let theirs = description["fingerprint"].as_str();
    let theirs = theirs.and_then(|f| u64::from_str_radix(f, 16).ok());
    if theirs.is_none() || ours != theirs {
        let listed = list(&|d| {
            if d.kind == "script" {
                "interpreted"
            } else {
                "stale"
            }
        });
        let hex = |f: Option<u64>| f.map_or("none".into(), |f| format!("{f:016x}"));
        let why = format!(
            "the library is stale: it was built from another module than the one loaded, which \
             differs in a file, a contract it is typed against or the compiler (the library's \
             fingerprint is {}, the module's {}); every function runs interpreted until the \
             library is built again",
            hex(theirs),
            hex(ours)
        );
        let report = json!({
            "form": "interpreted",
            "library": library,
            "build": build,
            "compiled": 0,
            // Every function the library compiled, in the source still or not.
            "stale": functions.iter().filter(|f| f.kind != "script").count(),
            "interpreted": count(&listed, "interpreted"),
            "functions": listed,
            "library_error": why,
        });
        return rust_only(module, lib, &description, &source, report);
    }
    // Run interpreted, as the App says: a module crate's Rust part still runs.
    if entry["form"] == "interpreted" {
        let listed = list(&|_| "interpreted");
        let report = json!({
            "form": "interpreted",
            "library": library,
            "build": build,
            "compiled": 0,
            "stale": 0,
            "interpreted": listed.len(),
            "functions": listed,
        });
        return rust_only(module, lib, &description, &source, report);
    }
    let mixed = !description["rust"].is_null();
    // A TypeScript-only library's load calls nothing: its scope refuses every host call. A
    // module crate's Rust part loads with the module (`Linked::load_rust`).
    struct Refuse;
    impl HostScope for Refuse {}
    let loaded = if mixed {
        0
    } else {
        with_handle(&mut Refuse, |h| lib.load(h))
    };
    if loaded < 0 {
        return unlinked(library, format!("the library's load returned {loaded}"));
    }

    let mut plans: HashMap<String, Vec<Rewrite>> = HashMap::new();
    let mut linked = HashMap::new();
    let mut used = std::collections::BTreeSet::new();
    let listed = list(&|d| {
        if d.kind == "script" {
            "interpreted"
        } else {
            "compiled"
        }
    });
    let compiled = count(&listed, "compiled");
    for f in &source {
        let Some(d) = by_key.get(f.key.as_str()) else {
            continue;
        };
        plans
            .entry(f.file.clone())
            .or_default()
            .extend(rewrite(f, d));
        used.extend(d.cells.iter().copied());
        linked.insert(d.id, (*d).clone());
    }
    let cells = match cell_rewrites(&description, used, program, &source, &mut plans) {
        Ok(n) => n,
        Err(why) => return unlinked(library, why),
    };
    let enums = enums(&description, &mut plans);
    let mut code = Linked::new(module);
    code.cells = cells;
    code.shadow = lib.shadow().map(Into::into);
    let report = json!({
        "form": if compiled > 0 { "compiled" } else { "interpreted" },
        "library": library,
        "build": build,
        "compiled": compiled,
        "stale": 0,
        "interpreted": source.len() - compiled,
        "functions": listed,
    });
    let part = Part {
        sites: sites(&description, &source, program),
        layouts: description["layouts"].clone(),
        differs: OnceLock::new(),
        form: "compiled",
        code: Box::new(lib),
    };
    code.keys = linked.values().map(|f| (f.key.clone(), f.id)).collect();
    code.functions = linked;
    code.parts.push(part);
    code.enums = enums;
    code.ts = true;
    if mixed {
        code.mixed(&description, &source, &mut plans);
    }
    (Some(code), plans, report)
}

/// A library whose TypeScript functions are not linked: for a module crate of Rust and
/// TypeScript, its Rust part; else nothing, and the module runs interpreted.
fn rust_only(
    module: &str,
    lib: NativeLibrary,
    description: &Value,
    source: &[luna_tsc::front::Function],
    report: Value,
) -> (Option<Linked>, HashMap<String, Vec<Rewrite>>, Value) {
    let mut plans = HashMap::new();
    if description["rust"].is_null() {
        return (None, plans, report);
    }
    let mut code = Linked::new(module);
    code.shadow = lib.shadow().map(Into::into);
    code.parts.push(Part {
        code: Box::new(lib),
        form: "compiled",
        sites: Vec::new(),
        // No compiled TypeScript runs: nothing typed against the Registry's layouts.
        layouts: Value::Null,
        differs: OnceLock::new(),
    });
    code.mixed(description, source, &mut plans);
    (Some(code), plans, report)
}

/// Failure `why` of an exported TypeScript function the Rust part of `module` called, as
/// compiled code reports one: its first line and the innermost frame in the module's own
/// files. The interpreted function runs nested in the call that reached the Rust part, so its
/// stack also holds the runtime's frames and the frames of that call.
fn innermost(why: &str, module: &str) -> String {
    let binding = luna_tsc::rust::specifier(module);
    let mut lines = why.lines();
    let head = lines.next().unwrap_or_default();
    let own = |frame: &&str| {
        let at = frame.rsplit_once('(').map_or("", |(_, at)| at);
        let file = at.rsplitn(3, ':').nth(2).unwrap_or_default();
        frame.trim_start().starts_with("at ")
            && !(file == "luna" || file.starts_with("luna:") || file == binding)
    };
    match lines.find(own) {
        Some(frame) => format!("{head}\n{frame}"),
        None => head.to_string(),
    }
}

/// A layout as the description gives it: the descriptor without hints and defaults.
pub(crate) fn layout(d: &Value) -> Value {
    let fields = d["fields"].as_array().into_iter().flatten();
    let fields: Vec<Value> = fields
        .map(|f| json!({ "name": f["name"], "offset": f["offset"], "kind": f["kind"], "count": f["count"] }))
        .collect();
    json!({ "name": d["name"], "size": d["size"], "align": d["align"], "fields": fields })
}

impl Part {
    /// Why a layout the code was typed against differs from the Registry's (compared at the
    /// first use).
    fn layout_error(&self, registry: &Registry) -> Option<&String> {
        let differs = self.differs.get_or_init(|| {
            let all = ["components", "channels"].into_iter().flat_map(|k| {
                let list = self.layouts[k].as_array().cloned().unwrap_or_default();
                list.into_iter().map(move |l| (k, l))
            });
            for (kind, want) in all {
                let name = want["name"].as_str().unwrap_or_default();
                let have = if kind == "components" {
                    let id = registry.component_id_by_name(name);
                    id.and_then(|id| registry.component_desc(id))
                        .map(luna_app::reflect::describe)
                } else {
                    let id = registry.channel_id(name);
                    let d = id.and_then(|id| registry.channel_desc(id));
                    d.map(|d| luna_app::reflect::describe(&d.record))
                };
                if have.as_ref().map(layout) != Some(layout(&want)) {
                    return Some(format!(
                        "the library was typed against another layout of `{name}`: the module \
                         runs interpreted"
                    ));
                }
            }
            None
        });
        differs.as_ref()
    }
}

impl Linked {
    /// The part that holds function `id`: the typed tier's ids are the high ones.
    fn part(&self, id: u32) -> Option<&Part> {
        let tier = id >= TIER_IDS;
        self.parts.iter().find(|p| (p.form == "jit") == tier)
    }

    /// Whether function `id`'s code can run now: the typed tier's can once it landed.
    pub(crate) fn ready(&self, id: u32) -> bool {
        self.part(id).is_some_and(|p| p.code.ready(id))
    }

    /// Module `module`'s code with nothing linked yet.
    pub(crate) fn new(module: &str) -> Linked {
        Linked {
            module: module.to_string(),
            functions: HashMap::new(),
            keys: HashMap::new(),
            parts: Vec::new(),
            mismatches: Mutex::default(),
            api_errors: Mutex::default(),
            enums: Vec::new(),
            shadow: None,
            cells: 0,
            unlike: Mutex::default(),
            ts: false,
            rust_loaded: AtomicBool::new(false),
            rust: None,
        }
    }

    /// Links what a module crate's library gives beside its TypeScript functions: the Rust
    /// part's public functions, which the TypeScript's bindings call, and the trampolines of
    /// the functions the entry file exports, whose results are checked at their returns.
    fn mixed(
        &mut self,
        description: &Value,
        source: &[luna_tsc::front::Function],
        plans: &mut HashMap<String, Vec<Rewrite>>,
    ) {
        let rust = &description["rust"];
        let functions = rust["functions"].as_array().into_iter().flatten();
        for f in functions {
            let (Some(name), Some(id)) = (f["name"].as_str(), f["id"].as_u64()) else {
                continue;
            };
            let f = Function {
                key: format!("{}/rust#{name}", self.module),
                kind: "rust".into(),
                id: id as u32,
                captures: Vec::new(),
                params: Vec::new(),
                result: Type::Void,
                cells: Vec::new(),
                enums: Vec::new(),
            };
            self.functions.insert(f.id, f);
        }
        let exports = description["exports"].as_array().into_iter().flatten();
        for e in exports {
            let (Some(key), Some(id), Some(sig)) =
                (e["key"].as_str(), e["id"].as_u64(), e["sig"].as_str())
            else {
                continue;
            };
            // The function as the source loaded now has it; gone, a call of it is NOT_FOUND.
            let Some(f) = source.iter().find(|f| f.key == key) else {
                continue;
            };
            let name = frame_name(key).to_string();
            let code = sig.chars().last().unwrap_or('v');
            plans.entry(f.file.clone()).or_default().extend([
                Rewrite::Script {
                    id: id as u32,
                    sig: sig.to_string(),
                    name: name.clone(),
                },
                Rewrite::Returns {
                    start: f.start,
                    code,
                    name,
                },
            ]);
        }
        self.rust = Some(rust.clone());
    }

    /// For a module crate of Rust and TypeScript, the JavaScript of the module its
    /// TypeScript imports as `"<module>/rust"`: a handle per `layout!` component, registered
    /// if the Rust part did not, and a binding per public function, which calls it in the
    /// library with its arguments encoded by its parameters' types.
    pub(crate) fn binding(&self) -> Option<String> {
        let rust = self.rust.as_ref()?;
        // The glue and the parameters have names no Rust name takes.
        let mut js = format!(
            "import {{ registered as __luna_registered, rust as __luna_rust, view as __luna_view, \
             outView as __luna_out }} from \"{}\";\n",
            crate::source::CONTRACT_RUNTIME
        );
        let components = rust["components"].as_array().cloned().unwrap_or_default();
        for d in &components {
            let path = d["rust"].as_str().unwrap_or_default();
            let name = path.rsplit("::").next().unwrap_or(path);
            let mut desc = d.clone();
            if let Some(o) = desc.as_object_mut() {
                o.remove("rust");
            }
            js += &format!("export const {name} = __luna_registered({desc});\n");
        }
        let functions = rust["functions"].as_array().cloned().unwrap_or_default();
        for f in &functions {
            let name = f["name"].as_str().unwrap_or_default();
            let params = f["params"].as_array().cloned().unwrap_or_default();
            let mut body = String::new();
            let mut at = 0u64;
            for (k, p) in params.iter().enumerate() {
                let (shown, arg) = (p[0].as_str().unwrap_or_default(), format!("p{k}"));
                let ty = &p[1];
                let wrong = |what: &str| {
                    format!("throw new TypeError(\"`{name}` takes {what} as `{shown}`\");")
                };
                match ty.as_str() {
                    Some("bool") => {
                        body += &format!(
                            "  if (typeof {arg} !== \"boolean\") {}\n  __luna_view.setUint8({at}, {arg} ? 1 : 0);\n",
                            wrong("a boolean")
                        );
                        at += 1;
                    }
                    Some(_) => {
                        body += &format!(
                            "  if (typeof {arg} !== \"number\") {}\n  __luna_view.setFloat64({at}, {arg}, true);\n",
                            wrong("a number")
                        );
                        at += 8;
                    }
                    None => {
                        // A record of the component, its fields at their offsets; a field it
                        // lacks is 0, as compiled code builds it from the layout's default.
                        let path = ty["rust"].as_str().unwrap_or_default();
                        let d = components.iter().find(|d| d["rust"] == path);
                        let Some(d) = d else { continue };
                        let component = d["name"].as_str().unwrap_or_default();
                        body += &format!(
                            "  if ({arg} === null || typeof {arg} !== \"object\") {}\n",
                            wrong(&format!("a record of `{component}`"))
                        );
                        for field in d["fields"].as_array().into_iter().flatten() {
                            let (fname, kind) = (
                                field["name"].as_str().unwrap_or_default(),
                                field["kind"].as_str().unwrap_or_default(),
                            );
                            let offset = at + field["offset"].as_u64().unwrap_or(0);
                            let get = format!("{arg}[{}]", Value::from(fname));
                            if kind == "u64" || kind == "i64" {
                                // As a view's setter takes it: a number or a BigInt.
                                let set = if kind == "u64" {
                                    "setBigUint64"
                                } else {
                                    "setBigInt64"
                                };
                                body += &format!(
                                    "  {{ const v = {get} ?? 0; if (typeof v !== \"number\" && typeof v !== \"bigint\") {} __luna_view.{set}({offset}, BigInt(v), true); }}\n",
                                    wrong(&format!(
                                        "a record of `{component}` whose `{fname}` is a number or a bigint"
                                    ))
                                );
                                continue;
                            }
                            let set = match kind {
                                "u8" => "setUint8",
                                "i8" => "setInt8",
                                "u16" => "setUint16",
                                "i16" => "setInt16",
                                "u32" => "setUint32",
                                "i32" => "setInt32",
                                "f32" => "setFloat32",
                                _ => "setFloat64",
                            };
                            body += &format!(
                                "  {{ const v = {get} ?? 0; if (typeof v !== \"number\") {} __luna_view.{set}({offset}, v, true); }}\n",
                                wrong(&format!(
                                    "a record of `{component}` whose `{fname}` is a number"
                                ))
                            );
                        }
                        at += d["size"].as_u64().unwrap_or(0);
                    }
                }
            }
            let id = f["id"].as_u64().unwrap_or_default();
            body += &format!("  __luna_rust({id}, {at});\n");
            body += match f["result"].as_str() {
                Some("bool") => "  return __luna_out.getUint8(0) !== 0;\n",
                Some("void") => "",
                _ => "  return __luna_out.getFloat64(0, true);\n",
            };
            let names: Vec<String> = (0..params.len()).map(|k| format!("p{k}")).collect();
            js += &format!(
                "export function {name}({}) {{\n{body}}}\n",
                names.join(", ")
            );
        }
        Some(js)
    }

    /// Runs the Rust part's load, when the library has one, in the module's load: what it
    /// registers is the module's.
    pub(crate) fn load_rust(&self, scope: &mut Scope) -> Result<(), String> {
        if self.rust.is_none() {
            return Ok(());
        }
        let Some(part) = self.parts.iter().find(|p| p.form == "compiled") else {
            return Ok(());
        };
        let mut load = RustLoad {
            scope,
            error: String::new(),
        };
        let s = with_handle(&mut load, |h| part.code.load(h));
        if s < 0 {
            let name = status::name(s).unwrap_or("FAILED");
            return Err(format!(
                "the Rust part's load returned {name}: {}",
                load.error
            ));
        }
        self.rust_loaded.store(true, Ordering::Release);
        Ok(())
    }

    /// Linked function `id` if its code can run, the Registry's layouts are the ones it was
    /// typed against and its enums are the constants it was compiled with.
    pub(crate) fn function(&self, id: u32, registry: &Registry) -> Option<&Function> {
        let f = self.by_id(id, registry)?;
        self.part(id)?.code.ready(id).then_some(f)
    }

    /// Linked function `key`, for a registration, as [`Linked::function`] but for its code,
    /// which may still be compiling.
    pub(crate) fn by_key(&self, key: &str, registry: &Registry) -> Option<&Function> {
        self.by_id(*self.keys.get(key)?, registry)
    }

    fn by_id(&self, id: u32, registry: &Registry) -> Option<&Function> {
        // The Rust part's functions are the crate's own: nothing typed them against anything.
        if let Some(f) = self.functions.get(&id).filter(|f| f.kind == "rust") {
            return Some(f);
        }
        let part = self.part(id)?;
        let f = (part.layout_error(registry).is_none()).then(|| self.functions.get(&id))??;
        // Its enums' values are written into its code: every one must have been found to be
        // those values.
        if f.enums.is_empty() {
            return Some(f);
        }
        let unlike = self.unlike.lock().unwrap();
        let constant = |e| unlike.as_ref().is_some_and(|u| !u.contains_key(e));
        f.enums.iter().all(constant).then_some(f)
    }

    /// Takes what the runtime found of each enum's object once the module's top level had
    /// run, `[[enum, why it is not its constants or null], …]`. An enum it says nothing of is
    /// not its constants either.
    pub(crate) fn checked(&self, found: &Value) {
        let found = found.as_array().map_or(&[][..], Vec::as_slice);
        let unlike = (0..self.enums.len() as u64).filter_map(|e| {
            let said = found.iter().find(|f| f[0].as_u64() == Some(e));
            match said.map(|f| &f[1]) {
                Some(Value::Null) => None,
                Some(why) => Some((e, why.as_str().unwrap_or("it is not its constants").into())),
                None => Some((e, "its file does not declare it".to_string())),
            }
        });
        let mut all = self.unlike.lock().unwrap();
        all.get_or_insert_default().extend(unlike);
    }

    /// The enums that are not the constants the code holds for them, each with why, and the
    /// keys of the functions that run interpreted for it; `None` when every enum is, or the
    /// code has none.
    /// Why function `key` may not serve `entry` of the table `table` describes, as the runtime
    /// built it from the module's declaration: its code was typed against another input or
    /// output. The module's report gets the reason.
    pub(crate) fn api_error(&self, key: &str, table: &Value, entry: &Value) -> Option<String> {
        let part = self.part(*self.keys.get(key)?)?;
        let name = table["api"]["name"].as_str().unwrap_or_default();
        let typed = (part.layouts["apis"].as_array().into_iter().flatten())
            .find(|t| t["api"]["name"] == name)
            .and_then(|t| {
                t["functions"]
                    .as_array()?
                    .iter()
                    .find(|f| f["name"] == entry["name"])
            });
        let same = |f: &Value| {
            ["input", "output"]
                .into_iter()
                .all(|k| layout(&f[k]) == layout(&entry[k]))
        };
        if typed.is_some_and(same) {
            return None;
        }
        let why = format!(
            "the library was typed against another layout of `{name}`: the entry runs interpreted"
        );
        let mut all = self.api_errors.lock().unwrap();
        all.insert(key.to_string(), why.clone());
        Some(why)
    }

    /// The entries [`Linked::api_error`] keeps interpreted: why, by key.
    pub(crate) fn api_errors(&self) -> BTreeMap<String, String> {
        self.api_errors.lock().unwrap().clone()
    }

    pub(crate) fn enum_errors(&self) -> Option<(Vec<String>, Vec<&str>)> {
        if self.enums.is_empty() {
            return None;
        }
        let unchecked = || (0..self.enums.len() as u64).map(|e| (e, "it was not checked".into()));
        let unlike = self.unlike.lock().unwrap().clone();
        let unlike = unlike.unwrap_or_else(|| unchecked().collect());
        let errors = unlike.iter().map(|(e, why)| {
            let (file, name) = &self.enums[*e as usize];
            format!("the enum `{name}` of `{file}` is not the constants the library was compiled against: {why}")
        });
        let errors: Vec<String> = errors.collect();
        let reads = |f: &&Function| f.enums.iter().any(|e| unlike.contains_key(e));
        let readers = self.functions.values().filter(reads);
        (!errors.is_empty()).then(|| (errors, readers.map(|f| f.key.as_str()).collect()))
    }

    /// Counts a call of compiled helper `key` that ran the interpreted body because its
    /// captures could not be read or were not what it was compiled for, `why`.
    pub(crate) fn mismatch(&self, key: &str, why: String) {
        let mut all = self.mismatches.lock().unwrap();
        let entry = all.entry(key.to_string()).or_default();
        *entry = (entry.0 + 1, why);
    }

    /// The helpers whose captures a call could not take, as `script.list` shows them.
    pub(crate) fn mismatches(&self) -> Option<Value> {
        let all = self.mismatches.lock().unwrap();
        let listed = all
            .iter()
            .map(|(key, (calls, why))| json!({ "key": key, "calls": calls, "reason": why }));
        (!all.is_empty()).then(|| listed.collect())
    }

    /// Per part whose layouts differ from the Registry's, the form of its functions and why.
    pub(crate) fn layout_errors(&self, registry: &Registry) -> Vec<(&'static str, &String)> {
        let parts = self.parts.iter();
        let differ = parts.filter_map(|p| Some((p.form, p.layout_error(registry)?)));
        differ.collect()
    }

    /// At a frame boundary: links code that finished compiling. Why the typed tier's code
    /// did not arrive, once.
    pub(crate) fn land(&self) -> Option<String> {
        let mut parts = self.parts.iter();
        parts.find_map(|p| p.code.land(&self.module))
    }

    /// Function `id` run by `run`, which gets its code and the handle of `call`.
    fn enter(&self, call: &mut Call, id: u32, run: impl FnOnce(&dyn Code, u64) -> i32) -> i32 {
        match self.part(id) {
            Some(p) => with_handle(call, |h| run(&*p.code, h)),
            None => status::NOT_FOUND,
        }
    }

    /// Runs compiled system `system` over `chunk` in the call's scope, or in `part`'s for a
    /// parallel part, whose trampolines take the module's call lock.
    pub(crate) fn run_chunk(
        &self,
        host: &Host,
        system: u32,
        captures: &[u8],
        clock: (f64, u64),
        chunk: &RawChunk,
        part: Option<*mut Scope>,
    ) -> Result<(), Fail> {
        let scope = match part {
            Some(p) => p.cast(),
            None => host.shared.current(),
        };
        let mut call = Call::new(scope, host, captures);
        call.part = part.is_some();
        call.clock = Some(clock);
        (call.marks, call.rows) = (chunk.marks, chunk.len);
        let s = self.enter(&mut call, system, |c, h| c.run_chunk(system, h, chunk));
        if s < 0 {
            return Err(call.failure(self, system, s));
        }
        Ok(())
    }

    /// Runs compiled function `function` with `args` encoded by its parameters in `scope`, the
    /// call's; returns the length of its encoded result in `out`.
    pub(crate) fn call(
        &self,
        host: &Host,
        scope: *mut Scope,
        function: u32,
        captures: &[u8],
        args: &[u8],
        out: &mut [u8],
    ) -> Result<usize, Fail> {
        let mut call = Call::new(scope, host, captures);
        let s = self.enter(&mut call, function, |c, h| c.call(function, h, args, out));
        if s < 0 {
            return Err(call.failure(self, function, s));
        }
        Ok(s as usize)
    }

    /// Runs capability `capability` of the Rust part with `args` (JSON) in `scope`: the JSON
    /// of the result it set, `null` without one.
    pub(crate) fn invoke(
        &self,
        host: &Host,
        scope: *mut Scope,
        capability: u32,
        args: &str,
    ) -> Result<String, Fail> {
        let mut call = Call::new(scope, host, &[]);
        let run = |c: &dyn Code, h| c.invoke(capability, h, args.as_bytes());
        let s = self.enter(&mut call, RUST_PART, run);
        if s < 0 {
            return Err(call.failure(self, RUST_PART, s));
        }
        Ok(call.result.take().unwrap_or_else(|| "null".into()))
    }

    /// Serves entry `entry` of the Rust part's API table `api` with `input` into `output`, in
    /// `scope`.
    pub(crate) fn serve(
        &self,
        host: &Host,
        scope: *mut Scope,
        api: u32,
        entry: u32,
        input: &[u8],
        output: &mut [u8],
    ) -> Result<(), Fail> {
        let mut call = Call::new(scope, host, &[]);
        let run = |c: &dyn Code, h| c.api_call(api, entry, h, input, output);
        let s = self.enter(&mut call, RUST_PART, run);
        if s < 0 {
            return Err(call.failure(self, RUST_PART, s));
        }
        Ok(())
    }

    /// Runs compiled capability handler `f` with the invoke's `args` in `scope`: its result's
    /// JSON text; `None` when the arguments are not of its parameters' types, and the
    /// interpreted handler runs.
    pub(crate) fn handle(
        &self,
        host: &Host,
        scope: *mut Scope,
        f: &Function,
        captures: &[u8],
        args: &Value,
    ) -> Option<Result<String, Fail>> {
        let mut bytes = Vec::new();
        let values = [Value::Null, args.clone()];
        if !(f.params.iter().zip(&values)).all(|(t, v)| t.encode(v, &mut bytes)) {
            return None;
        }
        let mut out = vec![0; f.result.size()];
        let r = self.call(host, scope, f.id, captures, &bytes, &mut out);
        // A result longer than the buffer was kept by the library: taken with one that fits.
        let r = r.and_then(|n| {
            if n <= out.len() {
                return Ok(n);
            }
            out.resize(n, 0);
            // The code that kept it, which the id of the call names.
            let pending = luna_script_rt::Writer::PENDING;
            let mut call = Call::new(scope, host, captures);
            let s = self.enter(&mut call, f.id, |c, h| c.call(pending, h, &[], &mut out));
            if s < 0 {
                return Err(call.failure(self, f.id, s));
            }
            Ok(s as usize)
        });
        Some(r.map(|n| {
            let mut text = String::new();
            match f.result.json(&mut &out[..n], &mut text) {
                Some(()) => text,
                None => "null".into(),
            }
        }))
    }
}

impl Drop for Linked {
    fn drop(&mut self) {
        // A Rust part's `unload` follows only a load of it that succeeded.
        let loaded = self.rust.is_none() || *self.rust_loaded.get_mut();
        for p in &mut self.parts {
            if loaded || p.form != "compiled" {
                p.code.unload();
            }
        }
    }
}

/// The load of a module crate's Rust part: it registers into the module as its TypeScript does.
struct RustLoad<'s, 'a, 'c> {
    scope: &'s mut Scope<'a, 'c>,
    /// Why the last registration failed.
    error: String,
}

impl RustLoad<'_, '_, '_> {
    fn on(
        &mut self,
        f: impl FnOnce(&mut Scope, &str) -> Result<f64, Fail>,
        arg: &[u8],
    ) -> Result<u32, i32> {
        let arg = String::from_utf8_lossy(arg);
        f(self.scope, &arg).map(|v| v as u32).map_err(|(s, why)| {
            self.error = why;
            s
        })
    }
}

impl HostScope for RustLoad<'_, '_, '_> {
    fn register_component(&mut self, json: &[u8]) -> Result<u32, i32> {
        let id = self.on(|sc, j| sc.register_component(j), json)?;
        if let Scope::Load { host, .. } = &*self.scope {
            host.shared.rust.lock().unwrap().push(id);
        }
        Ok(id)
    }

    fn register_channel(&mut self, json: &[u8]) -> Result<u32, i32> {
        self.on(|sc, j| sc.register_channel(j), json)
    }

    fn component_id(&mut self, name: &[u8]) -> Result<u32, i32> {
        let name = String::from_utf8_lossy(name);
        let id = self.scope.reader().component_id_by_name(&name);
        id.map(|id| id.0).ok_or(status::NOT_FOUND)
    }

    fn channel_id(&mut self, name: &[u8]) -> Result<u32, i32> {
        let name = String::from_utf8_lossy(name);
        let id = self.scope.reader().channel_id(&name);
        id.map(|id| id.0).ok_or(status::NOT_FOUND)
    }

    fn blob_id(&mut self, name: &[u8]) -> Result<u32, i32> {
        self.on(|sc, n| sc.blob_id(n), name)
    }

    fn symbol_intern(&mut self, name: &[u8]) -> Result<u32, i32> {
        self.on(|sc, n| sc.symbol_intern(n), name)
    }

    fn singleton(&mut self, name: &[u8]) -> Result<u64, i32> {
        let name = String::from_utf8_lossy(name);
        let e = self.scope.singleton(&name).map_err(|(s, why)| {
            self.error = why;
            s
        })?;
        Ok(e as u64)
    }

    fn find_singleton(&mut self, name: &[u8]) -> Result<u64, i32> {
        let name = String::from_utf8_lossy(name);
        let e = self.scope.reader().find_singleton(&name);
        e.map(|e| e.to_bits()).ok_or(status::NOT_FOUND)
    }

    fn register_system(&mut self, json: &[u8], system: u32) -> i32 {
        let r = self.on(|sc, j| sc.register_rust_system(j, system), json);
        r.map_or_else(|s| s, |_| status::OK)
    }

    fn register_capability(&mut self, json: &[u8], capability: u32) -> i32 {
        let r = self.on(|sc, j| sc.register_rust_capability(j, capability), json);
        r.map_or_else(|s| s, |_| status::OK)
    }

    fn provide_api(&mut self, json: &[u8], api: u32) -> i32 {
        let r = self.on(|sc, t| sc.provide_rust_api(t, api), json);
        r.map_or_else(|s| s, |_| status::OK)
    }
}

/// One call into a library. Compiled code's host calls act on the call's scope with the checks
/// interpreted code's raw calls get, and fail with the same statuses and reasons.
pub(crate) struct Call<'h> {
    /// The scope of the call in progress. Nothing else uses it while compiled code runs; a
    /// trampoline's interpreted code uses it only within the trampoline.
    scope: *mut Scope<'static, 'static>,
    host: &'h Host,
    /// A parallel part's call holds no call lock; its trampolines take it.
    part: bool,
    captures: &'h [u8],
    /// `(dt, step)` of a system's chunk.
    clock: Option<(f64, u64)>,
    marks: *mut u8,
    rows: usize,
    /// The bytes the last read returned.
    read: Vec<u8>,
    /// Why the last host call failed.
    error: String,
    /// The status and reason of the last call of an exported TypeScript function that failed,
    /// until the Rust part goes on past it.
    trampoline: Option<(i32, String)>,
    /// The JSON a capability of the Rust part set as its result.
    result: Option<String>,
    /// The status, site and message compiled code reported before it returned, until the Rust
    /// part goes on past it.
    failed: Option<(i32, u32, String)>,
}

impl<'h> Call<'h> {
    fn new(scope: *mut Scope, host: &'h Host, captures: &'h [u8]) -> Call<'h> {
        crate::testing::CALLS.set(crate::testing::CALLS.get() + 1);
        Call {
            scope: scope.cast(),
            host,
            part: false,
            captures,
            clock: None,
            marks: std::ptr::null_mut(),
            rows: 0,
            read: Vec::new(),
            error: String::new(),
            trampoline: None,
            result: None,
            failed: None,
        }
    }

    /// A host call after a failure: the code that called what failed went on past it, so a
    /// status it returns later is its own.
    fn went_on(&mut self) {
        self.failed = None;
        self.trampoline = None;
    }

    /// `f` on the call's scope; a failure's reason is kept for `fail` and the fault.
    fn on<T>(&mut self, f: impl FnOnce(&mut Scope) -> Result<T, Fail>) -> Result<T, i32> {
        self.went_on();
        // SAFETY: see `scope`.
        let r = match unsafe { self.scope.as_mut() } {
            Some(scope) => f(scope),
            None => Err((status::WRONG_PHASE, "a host call outside a call".into())),
        };
        r.map_err(|(s, why)| {
            self.error = why;
            s
        })
    }

    fn done<T>(&mut self, f: impl FnOnce(&mut Scope) -> Result<T, Fail>) -> i32 {
        self.on(f).map_or_else(|s| s, |_| status::OK)
    }

    /// The failure a call of `function` that returned `code` ends with: a throw's message and
    /// the TypeScript position of its site, a thrown status, or a host call's status and reason.
    fn failure(&mut self, linked: &Linked, function: u32, code: i32) -> Fail {
        match self.failed.take() {
            Some((s, site, msg)) => {
                let msg = if msg.is_empty() {
                    std::mem::take(&mut self.error)
                } else {
                    msg
                };
                let sites = linked.part(function).map_or(&[][..], |p| &p.sites);
                match sites.get(site as usize) {
                    Some(Some(at)) if s == status::PANIC => (s, format!("{msg}\n{at}")),
                    _ => (s, msg),
                }
            }
            None if code == status::PANIC => {
                let key = linked
                    .functions
                    .get(&function)
                    .map_or("?", |f| f.key.as_str());
                let why = format!(
                    "the library of script module `{}` panicked in `{key}`",
                    linked.module
                );
                (code, why)
            }
            None => (code, std::mem::take(&mut self.error)),
        }
    }
}

impl HostScope for Call<'_> {
    fn component_size(&mut self, id: u32) -> Result<usize, i32> {
        self.on(|sc| sc.writable(id))
    }

    fn spawn_entity(&mut self, ids: &[u32], data: &[u8]) -> Result<u64, i32> {
        self.on(|sc| sc.spawn(ids, data)).map(|e| e as u64)
    }

    fn despawn(&mut self, entity: u64) -> i32 {
        self.done(|sc| {
            let e = sc.target(entity as f64)?;
            sc.cmds("despawn")?.despawn(e);
            Ok(())
        })
    }

    fn insert(&mut self, entity: u64, component: u32, bytes: &[u8]) -> i32 {
        self.done(|sc| sc.insert(entity as f64, component, bytes))
    }

    fn remove(&mut self, entity: u64, component: u32) -> i32 {
        self.done(|sc| sc.remove(entity as f64, component))
    }

    fn events_send(&mut self, channel: u32, record: &[u8], payload: &[u8]) -> i32 {
        self.done(|sc| sc.events_send(channel, record, payload))
    }

    fn read_events(&mut self, channel: u32, since: u64) -> Result<(Vec<u8>, u64), i32> {
        let e = self.on(|sc| sc.read_events(channel, since as f64))?;
        let number = |b: &[u8]| f64::from_ne_bytes(b.try_into().expect("eight bytes"));
        let offset = |k: usize| {
            let b = &e.offsets[4 * k..4 * k + 4];
            u32::from_ne_bytes(b.try_into().expect("four bytes")) as usize
        };
        let size = e.size as usize;
        let events = e
            .headers
            .as_chunks::<24>()
            .0
            .iter()
            .enumerate()
            .map(|(k, h)| {
                let (seq, step) = (number(&h[..8]) as u64, number(&h[8..16]) as u64);
                let record = &e.records[k * size..(k + 1) * size];
                let payload = &e.payloads[offset(k)..offset(k + 1)];
                (seq, step, number(&h[16..]) != 0.0, record, payload)
            });
        Ok((luna_abi::pack_read_events(events), e.next as u64))
    }

    fn read_component(&mut self, entity: u64, component: u32) -> Result<&[u8], i32> {
        let mut buf = std::mem::take(&mut self.read);
        let r = self.on(|sc| {
            let d = sc.reader().component_desc(luna_ecs::ComponentId(component));
            buf.resize(d.map_or(0, |d| d.size as usize), 0);
            sc.read_component(entity as f64, component, &mut buf)
        });
        self.read = buf;
        r.map(|_| &self.read[..])
    }

    fn get(&mut self, entity: u64, component: u32) -> Result<&[u8], i32> {
        self.read_component(entity, component)
    }

    fn read_blob(&mut self, entity: u64, blob: u32) -> Result<&[u8], i32> {
        self.read = self.on(|sc| sc.read_blob(entity as f64, blob))?;
        Ok(&self.read)
    }

    fn blob_get(&mut self, entity: u64, blob: u32) -> Result<&[u8], i32> {
        self.read_blob(entity, blob)
    }

    fn blob_set(&mut self, entity: u64, blob: u32, bytes: &[u8]) -> i32 {
        self.done(|sc| sc.set_blob(entity as f64, blob, bytes))
    }

    fn find_singleton(&mut self, name: &[u8]) -> Result<u64, i32> {
        let name = String::from_utf8_lossy(name);
        let e = self.on(|sc| Ok(sc.reader().find_singleton(&name)))?;
        e.map(|e| e.to_bits()).ok_or(status::NOT_FOUND)
    }

    fn mark_changed(&mut self, row: u32) -> i32 {
        if self.clock.is_none() {
            return status::WRONG_PHASE;
        }
        let row = row as usize;
        if row >= self.rows {
            return status::INVALID;
        }
        if !self.marks.is_null() {
            // SAFETY: `marks` holds one byte per row of the chunk.
            unsafe { *self.marks.add(row) = 1 };
        }
        status::OK
    }

    fn attach(&mut self, child: u64, parent: u64, before: u64) -> i32 {
        self.done(|sc| {
            let (c, p) = (sc.target(child as f64)?, crate::raw::entity(parent as f64)?);
            let before = match before {
                0 => None,
                b => Some(crate::raw::entity(b as f64)?),
            };
            sc.cmds("attach")?.attach(c, p, before);
            Ok(())
        })
    }

    fn detach(&mut self, entity: u64) -> i32 {
        self.done(|sc| {
            let e = sc.target(entity as f64)?;
            sc.cmds("detach")?.detach(e);
            Ok(())
        })
    }

    fn api_call(&mut self, api: u32, entry: u32, input: &[u8], output: &mut [u8]) -> i32 {
        let host = self.host;
        let apis = host.shared.apis.get().map_or(&[][..], Vec::as_slice);
        self.done(|sc| sc.api_call(apis, api, entry, input, output))
    }

    fn chunk_time(&mut self) -> Result<(f64, u64), i32> {
        self.clock.ok_or(status::WRONG_PHASE)
    }

    fn cells(&mut self) -> Result<*mut u8, i32> {
        let cells = self.host.shared.cells().ok_or(status::NOT_FOUND)?;
        Ok(cells.as_ptr().cast_mut().cast())
    }

    fn closure(&mut self) -> Result<&[u8], i32> {
        Ok(self.captures)
    }

    fn call_script(&mut self, function: u32, args: &[u8], out: &mut [u8]) -> i32 {
        if function == luna_abi::SCRIPT_COMPILED {
            // The library's TypeScript functions are linked and run with the Registry's
            // layouts: they are the module's as loaded.
            let library = self.host.library.get().filter(|l| l.ts);
            let compiled = library.is_some_and(|l| {
                let errors = self.on(|sc| Ok(l.layout_errors(sc.reader()).is_empty()));
                errors.unwrap_or(false)
            });
            return i32::from(compiled);
        }
        crate::testing::TRAMPOLINES.set(crate::testing::TRAMPOLINES.get() + 1);
        self.went_on();
        let host = self.host;
        let r = if self.part {
            // SAFETY: see `scope`; the part's scope is the call's while the trampoline runs.
            let scope = unsafe { &mut *self.scope };
            host.enter(Some(scope), |e| e.call_script(function, args))
        } else {
            host.engine.call_script(function, args)
        };
        match r {
            Ok(bytes) => {
                if let Some(to) = out.get_mut(..bytes.len()) {
                    to.copy_from_slice(&bytes);
                }
                bytes.len() as i32
            }
            Err((s, why)) => {
                self.trampoline = Some((s, innermost(&why, &self.host.name)));
                // Compiled code that called it reports the reason with its own fault.
                self.error = why;
                s
            }
        }
    }

    fn set_result(&mut self, json: &[u8]) -> i32 {
        self.result = Some(String::from_utf8_lossy(json).into_owned());
        status::OK
    }

    fn fail(&mut self, status: i32, site: u32, msg: &[u8]) -> i32 {
        // A status the Rust part returned keeps the reason of what failed under it with that
        // status, unless it went on past it: compiled code's fault, or a call of an exported
        // TypeScript function.
        if site == luna_abi::RUST_SITE {
            if self.failed.as_ref().is_some_and(|(s, ..)| *s == status) {
                return status::OK;
            }
            if let Some((_, why)) = self.trampoline.take().filter(|(s, _)| *s == status) {
                self.failed = Some((status, site, why));
                return status::OK;
            }
        }
        let msg = String::from_utf8_lossy(msg).into_owned();
        self.failed = Some((status, site, msg));
        status::OK
    }
}
