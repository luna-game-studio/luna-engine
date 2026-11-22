//! The C ABI between the engine and hot modules, plus a Rust SDK for writing hot modules.
//!
//! Everything that crosses the boundary is an integer, a `(ptr, len)` byte range or JSON text,
//! so the signatures are plain C function pointers.
//!
//! A module implements [`HotModule`] and calls [`luna_module!`] once; the crate then builds as a
//! native `cdylib`, and as an `rlib` an App links in and adds with its `linked()`.

#[rustfmt::skip]
mod host;
mod json;

pub use host::{ABI_MINOR, LunaHostV2};
pub use json::{
    ApiEntry, Capability, Field, Query, System, Term, api_json, channel_json, component_json,
    component_json_flags, record_json,
};

/// Returned by `luna_module_abi`; the host refuses modules built against another version.
pub const ABI_VERSION: u32 = 2;

/// Names of the functions every hot module exports.
pub mod export {
    pub const ABI: &str = "luna_module_abi";
    pub const LOAD: &str = "luna_module_load";
    pub const UNLOAD: &str = "luna_module_unload";
    pub const RUN_CHUNK: &str = "luna_module_run_chunk";
    pub const INVOKE: &str = "luna_module_invoke";
    /// Optional: serves the entries of the API tables the module provides.
    pub const API_CALL: &str = "luna_module_api_call";
    /// Optional: the description of the functions compiled from the module's JavaScript.
    pub const COMPILED: &str = "luna_module_compiled";
    /// Optional: runs a function compiled from the module's JavaScript.
    pub const CALL: &str = "luna_module_call";
}

/// Systems a library compiled from a script module's JavaScript registers through
/// `luna.script`, and the functions of its description, have ids from this one up; the
/// `luna_module!` dispatch of a crate with a compiled table sends them to it and the rest to
/// the [`HotModule`], which gets every id in a crate without one.
pub const COMPILED_IDS: u32 = 0x8000_0000;

/// The site `fail` takes for a status that a function of a module crate's Rust part returned:
/// the reason is the host's when a host call of the same call failed (a trampoline into the
/// module's JavaScript, say), else the message.
pub const RUST_SITE: u32 = u32::MAX;

/// The function `call_script` takes to answer whether the call's App runs the module's
/// JavaScript compiled: 1 when it does ([`Host::script_compiled`]).
pub const SCRIPT_COMPILED: u32 = u32::MAX;

/// The function `call_script` takes for the compiled Registry's tag lookup. The result is
/// 0 or 1. Its arguments hold the entity as a little-endian f64 followed by the UTF-8 tag name.
pub const SCRIPT_HAS_TAG: u32 = u32::MAX - 1;

/// The function `call_script` takes for a compiled partial component update. Its arguments
/// are the entity (f64), component id and field count (u32), the field indices (u32), all
/// little-endian, then the component record in native layout.
pub const SCRIPT_SET: u32 = u32::MAX - 2;

/// The status table shared by host functions, the C API, capability errors and the agent link:
/// `0` is ok, negative is an error. Functions that return a size return it as a non-negative
/// value.
pub mod status {
    pub const OK: i32 = 0;
    /// Bad argument: null pointer, bad UTF-8 or JSON, wrong size, unknown constant.
    pub const INVALID: i32 = -1;
    /// The entity, component, channel, blob, module, API or capability does not exist.
    pub const NOT_FOUND: i32 = -2;
    /// Not allowed in this thread class or stage (e.g. `get` inside `run_chunk`).
    pub const WRONG_PHASE: i32 = -3;
    /// Not granted, or a write to an output or managed component.
    pub const DENIED: i32 = -4;
    /// Layout mismatch, access conflict, duplicate id, ordering cycle.
    pub const CONFLICT: i32 = -5;
    /// Capacity, memory, time or another bound reached.
    pub const LIMIT: i32 = -6;
    /// The operation failed for another reason.
    pub const FAILED: i32 = -7;
    /// A bug: a panic or trap caught at the boundary. A module returning it is faulted.
    pub const PANIC: i32 = -8;

    /// Every status as `(code, name)`, in table order.
    pub const ALL: [(i32, &str); 9] = [
        (OK, "OK"),
        (INVALID, "INVALID"),
        (NOT_FOUND, "NOT_FOUND"),
        (WRONG_PHASE, "WRONG_PHASE"),
        (DENIED, "DENIED"),
        (CONFLICT, "CONFLICT"),
        (LIMIT, "LIMIT"),
        (FAILED, "FAILED"),
        (PANIC, "PANIC"),
    ];

    /// The status's name, `None` for codes outside the table.
    pub fn name(code: i32) -> Option<&'static str> {
        ALL.iter().find(|s| s.0 == code).map(|s| s.1)
    }
}

/// Structured docs: entries kept inside each module (its docs directory, beside its crate or its
/// manifest file) that the engine loads with the module and serves to agents and C. An
/// operation is a Markdown file with TOML front matter; a component, channel, API entry, host
/// function and C function is one in the directory named for its kind (`component/<Name>.md`,
/// `api/<table>/<entry>.md`), its structure read from its declaration. Capabilities' and
/// singletons' entries are generated from their declarations, and translations are entries of
/// `<lang>.docs` tables. `docs.schema.json` beside `abi.json` gives every field of an entry
/// as it is served.
pub mod docs {
    use std::path::Path;

    /// What an entry documents. `id` is the code id of the thing: a capability id, a component,
    /// channel, blob or singleton name, `<API table>.<entry>`, a host or C function name, a
    /// symbol namespace, or a free id for an `operation` (a task-oriented guide).
    pub const KINDS: [&str; 10] = [
        "api",
        "component",
        "singleton",
        "channel",
        "blob",
        "symbols",
        "capability",
        "c_function",
        "host_function",
        "operation",
    ];

    /// The kinds whose entries are Markdown files in a directory named for the kind below a docs
    /// directory (`component/<Name>.md`), an API entry's one level further, in its table's
    /// directory (`api/<table>/<entry>.md`). A directory below a docs directory named otherwise
    /// is another module's docs directory.
    pub const FILE_KINDS: [&str; 5] =
        ["component", "channel", "api", "host_function", "c_function"];

    /// The reference files below docs directory `dir`, as paths relative to it: the `*.md`
    /// files of its kind directories ([`FILE_KINDS`]), and of each table's directory in `api/`.
    pub fn kind_files(dir: &Path) -> Vec<String> {
        let names = |dir: &Path| -> Vec<String> {
            let listed = std::fs::read_dir(dir).into_iter().flatten().flatten();
            listed
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        };
        let md = |dir: &Path, under: &str| -> Vec<String> {
            let files = names(dir).into_iter().filter(|n| n.ends_with(".md"));
            files.map(|n| format!("{under}/{n}")).collect()
        };
        let mut paths = Vec::new();
        for kind in FILE_KINDS {
            let at = dir.join(kind);
            match kind {
                "api" => {
                    let tables = names(&at).into_iter().filter(|t| at.join(t).is_dir());
                    for t in tables {
                        paths.extend(md(&at.join(&t), &format!("api/{t}")));
                    }
                }
                _ => paths.extend(md(&at, kind)),
            }
        }
        paths
    }

    /// The doc files of a crate's docs directories `dirs` (each relative to `crate_dir`, another
    /// crate's as `../<crate>/docs`), one list per directory: the directory's path under the
    /// docs root, then the paths under that root of its `*.md` files, of its reference files
    /// ([`kind_files`]) and of its translation tables (`<lang>.docs`), sorted. Files are
    /// picked by name and never opened, and another directory below it (another module's docs
    /// directory) is not entered.
    // shortcut: the docs root is two directories above the crate, where every module crate of
    // the workspace sits (`crates/<name>`, `examples/<name>`); take the root as an argument when
    // a module crate sits elsewhere.
    pub fn files(crate_dir: &Path, dirs: &[&str]) -> Vec<(String, Vec<String>)> {
        let mut parts = crate_dir.iter().rev().take(2);
        let (name, parent) = (parts.next(), parts.next());
        let under_root = |dir: &str| {
            let parts = [parent, name].map(|p| p.unwrap_or_default().to_string_lossy());
            let mut path: Vec<&str> = Vec::new();
            for part in parts.iter().map(|p| &**p).chain(dir.split('/')) {
                match part {
                    ".." => drop(path.pop()),
                    "." | "" => {}
                    _ => path.push(part),
                }
            }
            path.join("/")
        };
        let list = |dir: &&str| {
            let at = crate_dir.join(dir);
            let listed = std::fs::read_dir(&at).into_iter().flatten().flatten();
            let own = listed.map(|e| e.file_name().to_string_lossy().into_owned());
            let mut paths: Vec<String> = own
                .filter(|n| n.ends_with(".md") || n.ends_with(".docs"))
                .collect();
            paths.extend(kind_files(&at));
            paths.sort();
            let dir = under_root(dir);
            let paths = paths.iter().map(|p| format!("{dir}/{p}")).collect();
            (dir, paths)
        };
        dirs.iter().map(list).collect()
    }

    /// For a module crate's `build.rs`: writes `OUT_DIR/doc_files.rs`, the list [`files`] gives
    /// for the crate's docs directories `dirs` with each file's text included, for
    /// `luna_app::doc_files!` and [`luna_module!`](crate::luna_module) to embed. Cargo runs the
    /// build script again when a file below one of the directories changes.
    pub fn embed_files(dirs: &[&str]) {
        let var = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("{name} is not set"));
        let crate_dir = std::path::PathBuf::from(var("CARGO_MANIFEST_DIR"));
        let root = crate_dir.join("../..");
        let mut source = String::from("&[\n");
        for (dir, paths) in files(&crate_dir, dirs) {
            source += &format!("    ({dir:?}, &[\n");
            for path in paths {
                let file = root.join(&path);
                source += &format!("        ({path:?}, include_str!({file:?})),\n");
            }
            source += "    ]),\n";
        }
        source += "]\n";
        let out = Path::new(&var("OUT_DIR")).join("doc_files.rs");
        std::fs::write(&out, source).unwrap_or_else(|e| panic!("writing {}: {e}", out.display()));
        for dir in dirs {
            println!("cargo:rerun-if-changed={dir}");
        }
    }
}

/// Log levels for [`log`].
pub mod level {
    pub const ERROR: u32 = 0;
    pub const WARN: u32 = 1;
    pub const INFO: u32 = 2;
    pub const DEBUG: u32 = 3;
}

pub type AbiFn = unsafe extern "C" fn() -> u32;
pub type LoadFn = unsafe extern "C" fn(host: *const LunaHostV2, ctx: u64) -> i32;
pub type UnloadFn = unsafe extern "C" fn() -> i32;
pub type RunChunkFn = unsafe extern "C" fn(
    system: u32,
    run: u64,
    len: u32,
    entities: *const u64,
    columns: *const *mut u8,
    column_count: u32,
) -> i32;
pub type InvokeFn =
    unsafe extern "C" fn(capability: u32, run: u64, args: *const u8, args_len: u32) -> i32;
pub type ApiCallFn = unsafe extern "C" fn(
    api: u32,
    entry: u32,
    run: u64,
    input: *const u8,
    input_len: u32,
    output: *mut u8,
    output_cap: u32,
) -> i32;

pub type CompiledFn = unsafe extern "C" fn(out_len: *mut u32) -> *const u8;
pub type CallFn = unsafe extern "C" fn(
    function: u32,
    run: u64,
    args: *const u8,
    args_len: u32,
    out: *mut u8,
    out_cap: u32,
) -> i32;

/// A module's `luna_module_*` entry points as function pointers.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct ModuleEntries {
    pub abi: AbiFn,
    pub load: LoadFn,
    pub unload: UnloadFn,
    pub run_chunk: RunChunkFn,
    pub invoke: InvokeFn,
    pub api_call: Option<ApiCallFn>,
    /// Absent unless the module's JavaScript was compiled into it.
    pub compiled: Option<CompiledFn>,
    pub call: Option<CallFn>,
}

/// Runs a compiled function: its id, the call, its encoded arguments and where its encoded
/// result goes; returns the result's length.
pub type CompiledCall =
    fn(function: u32, host: Host, args: &[u8], out: &mut [u8]) -> Result<usize, i32>;

/// The functions compiled from a script module's JavaScript, as `luna_module!(…, compiled = …)`
/// takes them: what `luna.script` links and calls.
pub struct Compiled {
    /// The library's description (JSON): the module, its fingerprint, the build and each
    /// compiled function's key, kind, id, signature, captures, and the fallible sites.
    pub description: &'static str,
    /// Runs compiled system `system` (an id from [`COMPILED_IDS`] up) over one chunk.
    pub run_chunk: fn(system: u32, chunk: Chunk<'_>) -> Result<(), i32>,
    /// Runs compiled function `function` with `args` encoded by its signature; writes its
    /// encoded result to the first bytes of `out` and returns their length.
    pub call: CompiledCall,
}

/// The doc files a crate's build script lists with [`docs::embed_files`]: each docs directory's
/// path under the docs root, with the path and text of each of its files.
pub type DocFiles = &'static [(&'static str, &'static [(&'static str, &'static str)])];

/// The list [`docs::embed_files`] wrote for this crate: natively the files with their text, none
/// on wasm32, where docs come from the pack.
#[macro_export]
macro_rules! embedded_docs {
    () => {{
        #[cfg(not(target_arch = "wasm32"))]
        const FILES: $crate::DocFiles = include!(concat!(env!("OUT_DIR"), "/doc_files.rs"));
        #[cfg(target_arch = "wasm32")]
        const FILES: $crate::DocFiles = &[];
        FILES
    }};
}

/// A module crate linked into the App's binary, as `linked()` of [`luna_module!`] returns it.
#[derive(Clone, Copy, Debug)]
pub struct LinkedModule {
    /// The module's manifest in its JSON form, which the crate's build script wrote from its
    /// `luna.module`.
    pub manifest: &'static str,
    /// The Markdown files and translation tables its build script lists, by docs directory,
    /// natively; none on wasm32, where docs come from the pack.
    pub doc_files: DocFiles,
    pub entries: ModuleEntries,
}

/// What a hot module implements. A hot module keeps no state of its own: everything lives in
/// the Registry, so the functions take no `self`.
pub trait HotModule {
    /// Registers components, systems and capabilities through `host`.
    fn load(host: Host) -> Result<(), i32>;
    /// The last call before the code goes away.
    fn unload() {}
    /// Processes one chunk of the rows matched by the system registered with id `system`.
    fn run_chunk(system: u32, chunk: Chunk<'_>) -> Result<(), i32>;
    /// Runs the capability registered with id `capability`; report the result with
    /// [`Host::set_result`]. Return [`status::INVALID`] for bad arguments.
    fn invoke(capability: u32, host: Host, args: &str) -> Result<(), i32>;
    /// Serves entry `entry` of the API table provided with id `api`: reads `input` (the entry's
    /// input layout) and writes `output` (exactly its output layout). Inside a `chunk` entry
    /// `host` may only read.
    fn api_call(
        _api: u32,
        _entry: u32,
        _host: Host,
        _input: &[u8],
        _output: &mut [u8],
    ) -> Result<(), i32> {
        Err(status::NOT_FOUND)
    }
}

/// A handle to the host for one call (`load`, `run_chunk` or `invoke`). Never keep it after the
/// call returns.
#[derive(Clone, Copy, Debug)]
pub struct Host(u64);

static HOST_TABLE: std::sync::atomic::AtomicPtr<LunaHostV2> =
    std::sync::atomic::AtomicPtr::new(std::ptr::null_mut());

/// Calls a host function through the table stored at load.
macro_rules! host {
    ($f:ident($($a:expr),*)) => {{
        unsafe {
            let t = HOST_TABLE.load(std::sync::atomic::Ordering::Acquire);
            assert!(!t.is_null(), "host functions are only available after luna_module_load");
            ((*t).$f)($($a),*)
        }
    }};
}

fn check(s: i32) -> Result<(), i32> {
    if s < 0 { Err(s) } else { Ok(()) }
}

/// Logs a message through the host.
pub fn log(level: u32, msg: &str) {
    host!(log(level, msg.as_ptr(), msg.len() as u32))
}

impl Host {
    /// Registers (or re-binds by name) a component; returns its id.
    pub fn register_component(self, json: &str) -> Result<u32, i32> {
        let mut id = 0;
        check(host!(register_component(
            self.0,
            json.as_ptr(),
            json.len() as u32,
            &mut id
        )))?;
        Ok(id)
    }

    /// The host calls `run_chunk(system, ..)` for this system's chunks.
    pub fn register_system(self, json: &str, system: u32) -> Result<(), i32> {
        check(host!(register_system(
            self.0,
            json.as_ptr(),
            json.len() as u32,
            system
        )))
    }

    /// The host calls `invoke(capability, ..)` when the capability runs.
    pub fn register_capability(self, json: &str, capability: u32) -> Result<(), i32> {
        check(host!(register_capability(
            self.0,
            json.as_ptr(),
            json.len() as u32,
            capability
        )))
    }

    /// Provides the API table described by `json`; the host calls `api_call(api, ..)` for its
    /// entries.
    pub fn provide_api(self, json: &str, api: u32) -> Result<(), i32> {
        check(host!(provide_api(
            self.0,
            json.as_ptr(),
            json.len() as u32,
            api
        )))
    }

    /// A handle to the provider of API table `name` at `minor` or later; the provider becomes a
    /// dependency. During `load` only.
    pub fn use_api(self, name: &str, minor: u32) -> Result<u32, i32> {
        let mut id = 0;
        check(host!(use_api(
            self.0,
            name.as_ptr(),
            name.len() as u32,
            minor,
            &mut id
        )))?;
        Ok(id)
    }

    /// Calls entry `entry` of the API table behind `api` (from [`Host::use_api`]); `input` and
    /// `output` are the entry's layouts. Inside `run_chunk` only `chunk` and `any` entries.
    pub fn api_call(
        self,
        api: u32,
        entry: u32,
        input: &[u8],
        output: &mut [u8],
    ) -> Result<(), i32> {
        check(host!(api_call(
            self.0,
            api,
            entry,
            input.as_ptr(),
            input.len() as u32,
            output.as_mut_ptr(),
            output.len() as u32
        )))
    }

    /// Spawns an entity with the given `(component id, bytes)` once the call's commands apply.
    pub fn spawn(self, components: &[(u32, &[u8])]) -> Result<(), i32> {
        let ids: Vec<u32> = components.iter().map(|c| c.0).collect();
        let data: Vec<u8> = components
            .iter()
            .flat_map(|c| c.1.iter().copied())
            .collect();
        check(host!(spawn(
            self.0,
            ids.as_ptr(),
            data.as_ptr(),
            ids.len() as u32
        )))
    }

    pub fn despawn(self, entity: u64) -> Result<(), i32> {
        check(host!(despawn(self.0, entity)))
    }

    /// Makes `child` a child of `parent`, in front of `before` or last, once the call's
    /// commands apply.
    pub fn attach(self, child: u64, parent: u64, before: Option<u64>) -> Result<(), i32> {
        check(host!(attach(self.0, child, parent, before.unwrap_or(0))))
    }

    /// Takes `entity` out of its parent once the call's commands apply.
    pub fn detach(self, entity: u64) -> Result<(), i32> {
        check(host!(detach(self.0, entity)))
    }

    pub fn insert(self, entity: u64, component: u32, bytes: &[u8]) -> Result<(), i32> {
        check(host!(insert(
            self.0,
            entity,
            component,
            bytes.as_ptr(),
            bytes.len() as u32
        )))
    }

    pub fn remove(self, entity: u64, component: u32) -> Result<(), i32> {
        check(host!(remove(self.0, entity, component)))
    }

    /// Copies a component of `entity` into `dst` (exactly the component's size). Inside
    /// `run_chunk` only components the system declares reading and its query does not write.
    pub fn get(self, entity: u64, component: u32, dst: &mut [u8]) -> Result<(), i32> {
        check(host!(read_component(
            self.0,
            entity,
            component,
            dst.as_mut_ptr(),
            dst.len() as u32
        )))
    }

    pub fn component_id(self, name: &str) -> Result<u32, i32> {
        let mut id = 0;
        check(host!(component_id(
            self.0,
            name.as_ptr(),
            name.len() as u32,
            &mut id
        )))?;
        Ok(id)
    }

    pub fn set_result(self, json: &str) -> Result<(), i32> {
        check(host!(set_result(self.0, json.as_ptr(), json.len() as u32)))
    }

    /// Runs `query` (see [`Query::to_json`]) and calls `run_chunk(system, ..)` for every chunk.
    pub fn query(self, json: &str, system: u32) -> Result<(), i32> {
        check(host!(query(
            self.0,
            json.as_ptr(),
            json.len() as u32,
            system
        )))
    }

    /// Registers (or finds) an event channel from [`channel_json`]; returns its id.
    pub fn register_channel(self, json: &str) -> Result<u32, i32> {
        let mut id = 0;
        check(host!(register_channel(
            self.0,
            json.as_ptr(),
            json.len() as u32,
            &mut id
        )))?;
        Ok(id)
    }

    pub fn channel_id(self, record_name: &str) -> Result<u32, i32> {
        let mut id = 0;
        check(host!(channel_id(
            self.0,
            record_name.as_ptr(),
            record_name.len() as u32,
            &mut id
        )))?;
        Ok(id)
    }

    /// Sends an event once the call's commands apply.
    pub fn send_event(self, channel: u32, record: &[u8], payload: &[u8]) -> Result<(), i32> {
        check(host!(events_send(
            self.0,
            channel,
            record.as_ptr(),
            record.len() as u32,
            payload.as_ptr(),
            payload.len() as u32
        )))
    }

    /// The events from sequence number `*cursor` on; moves the cursor past them. A first event
    /// whose `seq` is above the old cursor means the channel dropped the ones in between.
    /// Inside `run_chunk` only channels the system declares in `reads_events`.
    pub fn read_events(self, channel: u32, cursor: &mut u64) -> Result<Vec<Event>, i32> {
        let mut buf = Vec::new();
        loop {
            let need = host!(read_events(
                self.0,
                channel,
                *cursor,
                buf.as_mut_ptr(),
                buf.len() as u32,
                cursor
            ));
            check(need)?;
            if need as usize <= buf.len() {
                return Ok(unpack_read_events(&buf[..need as usize]));
            }
            buf.resize(need as usize, 0);
        }
    }

    /// Registers (or finds) a blob name; returns its id.
    pub fn blob_id(self, name: &str) -> Result<u32, i32> {
        let mut id = 0;
        check(host!(blob_id(
            self.0,
            name.as_ptr(),
            name.len() as u32,
            &mut id
        )))?;
        Ok(id)
    }

    /// The bytes of `entity`'s blob; `Err(NOT_FOUND)` if it holds none. Inside `run_chunk`
    /// only blobs the system declares.
    pub fn blob(self, entity: u64, blob: u32) -> Result<Vec<u8>, i32> {
        let mut buf = Vec::new();
        loop {
            let len = host!(read_blob(
                self.0,
                entity,
                blob,
                buf.as_mut_ptr(),
                buf.len() as u32
            ));
            check(len)?;
            if len as usize <= buf.len() {
                buf.truncate(len as usize);
                return Ok(buf);
            }
            buf.resize(len as usize, 0);
        }
    }

    /// The singleton entity named `name`, created if there is none.
    pub fn singleton(self, name: &str) -> Result<u64, i32> {
        let mut e = 0;
        check(host!(singleton(
            self.0,
            name.as_ptr(),
            name.len() as u32,
            &mut e
        )))?;
        Ok(e)
    }

    /// The singleton entity named `name`; `Err(NOT_FOUND)` if there is none. Also inside
    /// `run_chunk`.
    pub fn find_singleton(self, name: &str) -> Result<u64, i32> {
        let mut e = 0;
        check(host!(find_singleton(
            self.0,
            name.as_ptr(),
            name.len() as u32,
            &mut e
        )))?;
        Ok(e)
    }

    /// The symbol id of `name`, interned if it is new.
    pub fn intern(self, name: &str) -> Result<u32, i32> {
        let mut id = 0;
        check(host!(symbol_intern(
            self.0,
            name.as_ptr(),
            name.len() as u32,
            &mut id
        )))?;
        Ok(id)
    }

    /// The name of symbol `id`; `Err(NOT_FOUND)` for an unknown id.
    pub fn symbol_name(self, id: u32) -> Result<String, i32> {
        let mut buf = Vec::new();
        loop {
            let len = host!(symbol_name(self.0, id, buf.as_mut_ptr(), buf.len() as u32));
            check(len)?;
            if len as usize <= buf.len() {
                buf.truncate(len as usize);
                return String::from_utf8(buf).map_err(|_| status::INVALID);
            }
            buf.resize(len as usize, 0);
        }
    }

    /// Spawns an entity with the given `(component id, bytes)` once the call's commands apply,
    /// and returns the entity it will have.
    pub fn spawn_entity(self, components: &[(u32, &[u8])]) -> Result<u64, i32> {
        let ids: Vec<u32> = components.iter().map(|c| c.0).collect();
        let data: Vec<u8> = components
            .iter()
            .flat_map(|c| c.1.iter().copied())
            .collect();
        let mut e = 0;
        check(host!(spawn_entity(
            self.0,
            ids.as_ptr(),
            ids.len() as u32,
            data.as_ptr(),
            data.len() as u32,
            &mut e
        )))?;
        Ok(e)
    }

    /// Inside `run_chunk`: `(dt, step)`, the fixed clock in the `fixed` stage, else the frame
    /// clock.
    pub fn chunk_time(self) -> Result<(f64, u64), i32> {
        let (mut dt, mut step) = (0.0, 0);
        check(host!(chunk_time(self.0, &mut dt, &mut step)))?;
        Ok((dt, step))
    }

    /// The capture record of the compiled callback this call runs, borrowed from the call's
    /// handle: valid until the call returns.
    ///
    /// ```compile_fail
    /// // The record does not outlive the handle.
    /// fn keep(host: luna_abi::Host) -> &'static [u8] {
    ///     host.closure().unwrap()
    /// }
    /// ```
    pub fn closure(&self) -> Result<&[u8], i32> {
        let (mut p, mut len) = (std::ptr::null(), 0);
        check(host!(closure(self.0, &mut p, &mut len)))?;
        // SAFETY: the host keeps the record alive and unchanged for the call, which the handle
        // borrowed here does not outlive.
        Ok(if len == 0 {
            &[]
        } else {
            unsafe { std::slice::from_raw_parts(p, len as usize) }
        })
    }

    /// The cell block of the script module this call runs. Valid until the call returns.
    pub fn cells(self) -> Result<*mut u8, i32> {
        let mut p = std::ptr::null_mut();
        check(host!(cells(self.0, &mut p)))?;
        Ok(p)
    }

    /// Calls the interpreted function `function` with `args` encoded by its signature, nested
    /// in this call; returns the length of its encoded result, written to `out` if it fits.
    pub fn call_script(self, function: u32, args: &[u8], out: &mut [u8]) -> Result<usize, i32> {
        let n = host!(call_script(
            self.0,
            function,
            args.as_ptr(),
            args.len() as u32,
            out.as_mut_ptr(),
            out.len() as u32
        ));
        check(n)?;
        Ok(n as usize)
    }

    /// Whether the App this call runs in runs the module's JavaScript compiled: the library's
    /// compiled functions are those of the module's source as loaded, so Rust may call them
    /// directly. False in a host that runs no script part.
    pub fn script_compiled(self) -> bool {
        let none = std::ptr::null_mut();
        let n = host!(call_script(self.0, SCRIPT_COMPILED, none, 0, none, 0));
        n == 1
    }

    /// Inside `run_chunk`: marks `row` of the chunk written in every `write_marked` term of the
    /// system's query.
    pub fn mark_changed(self, row: usize) -> Result<(), i32> {
        check(host!(mark_changed(self.0, row as u32)))
    }

    /// Says why the call is about to return the negative `status`: fallible site `site` and
    /// `msg` (empty keeps the reason of the last host call that failed).
    pub fn fail(self, status: i32, site: u32, msg: &str) {
        host!(fail(self.0, status, site, msg.as_ptr(), msg.len() as u32));
    }

    /// Sets `entity`'s blob once the call's commands apply.
    pub fn set_blob(self, entity: u64, blob: u32, bytes: &[u8]) -> Result<(), i32> {
        check(host!(blob_set(
            self.0,
            entity,
            blob,
            bytes.as_ptr(),
            bytes.len() as u32
        )))
    }
}

/// One event read with [`Host::read_events`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Event {
    pub seq: u64,
    /// The fixed step the event was sent in.
    pub step: u64,
    /// Sent during a rollback re-run.
    pub resimulating: bool,
    pub record: Vec<u8>,
    pub payload: Vec<u8>,
}

/// Bytes of the header before each packed event: `seq: u64, record_len: u32, payload_len: u32`.
pub const EVENT_HEADER: usize = 16;

/// Packs events as `events_read` returns them: per event a header (`seq: u64`, `record_len:
/// u32`, `payload_len: u32`, native byte order), the record, the payload, then zeros up to the
/// next multiple of 8 bytes.
pub fn pack_events<'a>(events: impl IntoIterator<Item = (u64, &'a [u8], &'a [u8])>) -> Vec<u8> {
    let mut out = Vec::new();
    for (seq, record, payload) in events {
        out.extend_from_slice(&seq.to_ne_bytes());
        out.extend_from_slice(&(record.len() as u32).to_ne_bytes());
        out.extend_from_slice(&(payload.len() as u32).to_ne_bytes());
        out.extend_from_slice(record);
        out.extend_from_slice(payload);
        out.resize(out.len().next_multiple_of(8), 0);
    }
    out
}

/// Bytes of the header before each event `read_events` packs: `seq: u64`, `step: u64`,
/// `record_len: u32`, `payload_len: u32`, `flags: u32` (bit 0 resimulating), 4 zero bytes.
pub const READ_EVENT_HEADER: usize = 32;

/// Packs events as `read_events` returns them: per event a [`READ_EVENT_HEADER`] (native byte
/// order), the record, the payload, then zeros up to the next multiple of 8 bytes.
pub fn pack_read_events<'a>(
    events: impl IntoIterator<Item = (u64, u64, bool, &'a [u8], &'a [u8])>,
) -> Vec<u8> {
    let mut out = Vec::new();
    for (seq, step, resimulating, record, payload) in events {
        out.extend_from_slice(&seq.to_ne_bytes());
        out.extend_from_slice(&step.to_ne_bytes());
        out.extend_from_slice(&(record.len() as u32).to_ne_bytes());
        out.extend_from_slice(&(payload.len() as u32).to_ne_bytes());
        out.extend_from_slice(&(resimulating as u32).to_ne_bytes());
        out.extend_from_slice(&[0; 4]);
        out.extend_from_slice(record);
        out.extend_from_slice(payload);
        out.resize(out.len().next_multiple_of(8), 0);
    }
    out
}

/// Reads events packed by [`pack_read_events`]; stops at the first truncated event.
pub fn unpack_read_events(mut bytes: &[u8]) -> Vec<Event> {
    let mut out = Vec::new();
    while bytes.len() >= READ_EVENT_HEADER {
        let u64_at = |i: usize| u64::from_ne_bytes(bytes[i..i + 8].try_into().unwrap());
        let u32_at = |i: usize| u32::from_ne_bytes(bytes[i..i + 4].try_into().unwrap());
        let (r, p) = (u32_at(16) as usize, u32_at(20) as usize);
        let end = READ_EVENT_HEADER + r + p;
        if bytes.len() < end {
            break;
        }
        out.push(Event {
            seq: u64_at(0),
            step: u64_at(8),
            resimulating: u32_at(24) & 1 != 0,
            record: bytes[READ_EVENT_HEADER..READ_EVENT_HEADER + r].to_vec(),
            payload: bytes[READ_EVENT_HEADER + r..end].to_vec(),
        });
        bytes = &bytes[end.next_multiple_of(8).min(bytes.len())..];
    }
    out
}

/// The rows of one chunk: `columns[i]` belongs to term `i` of the system's query.
pub struct Chunk<'a> {
    pub host: Host,
    entities: &'a [u64],
    columns: &'a [*mut u8],
}

impl<'a> Chunk<'a> {
    pub fn len(&self) -> usize {
        self.entities.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entities.is_empty()
    }

    pub fn entities(&self) -> &'a [u64] {
        self.entities
    }

    /// The column of query term `term` (any access).
    ///
    /// # Safety
    /// `T` must match the term's component layout (or be `u64` for an entity term).
    pub unsafe fn column<T>(&self, term: usize) -> &'a [T] {
        unsafe { std::slice::from_raw_parts(self.columns[term] as *const T, self.len()) }
    }

    /// Marks `row` written in every `write_marked` term of the system's query; unmarked rows
    /// keep their changed tick.
    pub fn mark_changed(&self, row: usize) -> Result<(), i32> {
        self.host.mark_changed(row)
    }

    /// The column of a `write` or `write_marked` query term.
    ///
    /// # Safety
    /// As for [`Chunk::column`]; the term must have write access and the slice must not be
    /// taken twice at the same time.
    #[allow(clippy::mut_from_ref)]
    pub unsafe fn column_mut<T>(&self, term: usize) -> &'a mut [T] {
        unsafe { std::slice::from_raw_parts_mut(self.columns[term] as *mut T, self.len()) }
    }
}

/// The bytes of a plain value, for [`Host::spawn`] and [`Host::insert`].
///
/// # Safety
/// `T` must have no padding bytes.
pub unsafe fn bytes_of<T: Copy>(v: &T) -> &[u8] {
    unsafe { std::slice::from_raw_parts(v as *const T as *const u8, size_of::<T>()) }
}

/// Runtime support for [`luna_module!`]; not part of the public API.
#[doc(hidden)]
pub mod rt {
    use super::*;
    use std::panic::{AssertUnwindSafe, catch_unwind};

    fn guard(f: impl FnOnce() -> Result<(), i32>) -> i32 {
        match catch_unwind(AssertUnwindSafe(f)) {
            Ok(Ok(())) => status::OK,
            Ok(Err(s)) if s < 0 => s,
            Ok(Err(_)) => status::FAILED,
            Err(_) => status::PANIC,
        }
    }

    /// The handle of call `run` of the host whose table is `host`, for code that is given
    /// neither by `luna_module_load`: the functions the engine generates at run time.
    ///
    /// # Safety
    /// `host` must point to a host table that outlives every use of the handle.
    pub unsafe fn host(host: *const LunaHostV2, run: u64) -> Host {
        HOST_TABLE.store(host as *mut _, std::sync::atomic::Ordering::Release);
        Host(run)
    }

    /// # Safety
    /// `host` must point to a host table that outlives the module.
    pub unsafe fn load<M: HotModule>(host: *const LunaHostV2, ctx: u64) -> i32 {
        HOST_TABLE.store(host as *mut _, std::sync::atomic::Ordering::Release);
        guard(|| M::load(Host(ctx)))
    }

    pub fn unload<M: HotModule>() -> i32 {
        guard(|| {
            M::unload();
            Ok(())
        })
    }

    /// # Safety
    /// The pointers must describe a valid chunk of `len` rows and `column_count` columns.
    pub unsafe fn run_chunk<M: HotModule>(
        compiled: Option<&Compiled>,
        system: u32,
        run: u64,
        len: u32,
        entities: *const u64,
        columns: *const *mut u8,
        column_count: u32,
    ) -> i32 {
        guard(|| {
            let (entities, columns) = unsafe {
                (
                    slice(entities, len as usize),
                    slice(columns, column_count as usize),
                )
            };
            let chunk = Chunk {
                host: Host(run),
                entities,
                columns,
            };
            match compiled {
                Some(c) if system >= COMPILED_IDS => (c.run_chunk)(system, chunk),
                _ => M::run_chunk(system, chunk),
            }
        })
    }

    /// # Safety
    /// `out_len` must point to a writable `u32`.
    pub unsafe fn compiled(c: &Compiled, out_len: *mut u32) -> *const u8 {
        unsafe { *out_len = c.description.len() as u32 };
        c.description.as_ptr()
    }

    /// # Safety
    /// `args` must point to `args_len` readable bytes and `out` to `out_cap` writable ones.
    pub unsafe fn call(
        c: &Compiled,
        function: u32,
        run: u64,
        args: *const u8,
        args_len: u32,
        out: *mut u8,
        out_cap: u32,
    ) -> i32 {
        let mut written = 0;
        let s = guard(|| {
            let args = unsafe { slice(args, args_len as usize) };
            let out: &mut [u8] = if out_cap == 0 {
                &mut []
            } else {
                unsafe { std::slice::from_raw_parts_mut(out, out_cap as usize) }
            };
            written = (c.call)(function, Host(run), args, out)?;
            Ok(())
        });
        if s < 0 { s } else { written as i32 }
    }

    /// # Safety
    /// `args` must point to `args_len` readable bytes.
    pub unsafe fn invoke<M: HotModule>(
        capability: u32,
        run: u64,
        args: *const u8,
        args_len: u32,
    ) -> i32 {
        guard(|| {
            let args = unsafe { slice(args, args_len as usize) };
            let args = std::str::from_utf8(args).map_err(|_| status::INVALID)?;
            M::invoke(capability, Host(run), args)
        })
    }

    /// # Safety
    /// `input` must point to `input_len` readable bytes and `output` to `output_cap` writable ones.
    pub unsafe fn api_call<M: HotModule>(
        api: u32,
        entry: u32,
        run: u64,
        input: *const u8,
        input_len: u32,
        output: *mut u8,
        output_cap: u32,
    ) -> i32 {
        guard(|| {
            let input = unsafe { slice(input, input_len as usize) };
            let output: &mut [u8] = if output_cap == 0 {
                &mut []
            } else {
                unsafe { std::slice::from_raw_parts_mut(output, output_cap as usize) }
            };
            M::api_call(api, entry, Host(run), input, output)
        })
    }

    unsafe fn slice<'a, T>(ptr: *const T, len: usize) -> &'a [T] {
        if len == 0 {
            &[]
        } else {
            unsafe { std::slice::from_raw_parts(ptr, len) }
        }
    }
}

/// Generates the `luna_module_*` entry points for a type implementing [`HotModule`], and
/// `pub fn linked() -> LinkedModule` with them and the manifest:
///
/// ```ignore
/// luna_abi::luna_module!(CounterModule, manifest = "luna.module");
/// ```
///
/// `manifest =` takes a path inside the crate's directory, and the crate's build script writes
/// its JSON form to `OUT_DIR/<path>.json` (`luna_data::build::json("luna.module")`), which the
/// macro includes, so no TOML is read where the module is linked. A manifest anywhere else, or
/// JSON generated code has at hand, is passed as `manifest_json = include_str!(...)`.
///
/// A crate whose build script lists its Markdown doc files and tables
/// ([`docs::embed_files`]) passes them too, `doc_files = luna_abi::embedded_docs!()`.
///
/// A library compiled from a script module's JavaScript also passes its [`Compiled`] table,
/// `compiled = TABLE`: the macro then exports `luna_module_compiled` and `luna_module_call`,
/// and sends systems from [`COMPILED_IDS`] up to the table.
///
/// A module crate of Rust and JavaScript, whose build script compiles the script part with
/// `luna_js2rs::build`, names its entry file, `script = "<entry>.js"`: the macro includes
/// `OUT_DIR/luna_compiled.rs` (the compiled functions, and the module `ts` of the script
/// part's components and exported functions in Rust) and passes its table as `compiled`.
///
/// The entry points are exported unmangled, for the host to find in the shared library, except
/// on wasm32 and with the crate's feature `linked`: modules linked into one binary would collide.
#[macro_export]
macro_rules! luna_module {
    ($m:ty, manifest = $manifest:literal, script = $script:literal
        $(, doc_files = $files:expr)? $(,)?) => {
        include!(concat!(env!("OUT_DIR"), "/luna_compiled.rs"));
        // The entry file is the crate's: a build without it fails here.
        const _: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/", $script));
        $crate::luna_module!($m, manifest = $manifest $(, doc_files = $files)?, compiled = COMPILED);
    };
    ($m:ty, manifest = $manifest:literal
        $(, doc_files = $files:expr)? $(, compiled = $compiled:expr)? $(,)?) => {
        $crate::luna_module!($m,
            manifest_json = include_str!(concat!(env!("OUT_DIR"), "/", $manifest, ".json"))
            $(, doc_files = $files)? $(, compiled = $compiled)?);
    };
    ($m:ty, manifest_json = $manifest:expr
        $(, doc_files = $files:expr)? $(, compiled = $compiled:expr)? $(,)?) => {
        const LUNA_COMPILED: Option<&$crate::Compiled> = {
            let c: Option<&$crate::Compiled> = None;
            $(let c = Some(&$compiled);)?
            c
        };

        $(
            /// # Safety
            /// Called by the host only.
            #[cfg_attr(not(any(target_arch = "wasm32", feature = "linked")), unsafe(no_mangle))]
            pub unsafe extern "C" fn luna_module_compiled(out_len: *mut u32) -> *const u8 {
                unsafe { $crate::rt::compiled(&$compiled, out_len) }
            }

            /// # Safety
            /// Called by the host only.
            #[cfg_attr(not(any(target_arch = "wasm32", feature = "linked")), unsafe(no_mangle))]
            pub unsafe extern "C" fn luna_module_call(
                function: u32,
                run: u64,
                args: *const u8,
                args_len: u32,
                out: *mut u8,
                out_cap: u32,
            ) -> i32 {
                unsafe {
                    $crate::rt::call(&$compiled, function, run, args, args_len, out, out_cap)
                }
            }
        )?

        /// The module linked into this binary: its manifest, docs and entry points.
        pub fn linked() -> $crate::LinkedModule {
            $crate::LinkedModule {
                manifest: $manifest,
                doc_files: {
                    let f: $crate::DocFiles = &[];
                    $(let f: $crate::DocFiles = $files;)?
                    f
                },
                entries: $crate::ModuleEntries {
                    abi: luna_module_abi,
                    load: luna_module_load,
                    unload: luna_module_unload,
                    run_chunk: luna_module_run_chunk,
                    invoke: luna_module_invoke,
                    api_call: Some(luna_module_api_call),
                    compiled: {
                        let f: Option<$crate::CompiledFn> = None;
                        $(let _ = &$compiled; let f = Some(luna_module_compiled as $crate::CompiledFn);)?
                        f
                    },
                    call: {
                        let f: Option<$crate::CallFn> = None;
                        $(let _ = &$compiled; let f = Some(luna_module_call as $crate::CallFn);)?
                        f
                    },
                },
            }
        }

        #[cfg_attr(not(any(target_arch = "wasm32", feature = "linked")), unsafe(no_mangle))]
        pub extern "C" fn luna_module_abi() -> u32 {
            $crate::ABI_VERSION
        }

        /// # Safety
        /// Called by the host only.
        #[cfg_attr(not(any(target_arch = "wasm32", feature = "linked")), unsafe(no_mangle))]
        pub unsafe extern "C" fn luna_module_load(
            host: *const $crate::LunaHostV2,
            ctx: u64,
        ) -> i32 {
            unsafe { $crate::rt::load::<$m>(host, ctx) }
        }

        #[cfg_attr(not(any(target_arch = "wasm32", feature = "linked")), unsafe(no_mangle))]
        pub extern "C" fn luna_module_unload() -> i32 {
            $crate::rt::unload::<$m>()
        }

        /// # Safety
        /// Called by the host only.
        #[cfg_attr(not(any(target_arch = "wasm32", feature = "linked")), unsafe(no_mangle))]
        pub unsafe extern "C" fn luna_module_run_chunk(
            system: u32,
            run: u64,
            len: u32,
            entities: *const u64,
            columns: *const *mut u8,
            column_count: u32,
        ) -> i32 {
            unsafe {
                $crate::rt::run_chunk::<$m>(
                    LUNA_COMPILED, system, run, len, entities, columns, column_count,
                )
            }
        }

        /// # Safety
        /// Called by the host only.
        #[cfg_attr(not(any(target_arch = "wasm32", feature = "linked")), unsafe(no_mangle))]
        pub unsafe extern "C" fn luna_module_invoke(
            capability: u32,
            run: u64,
            args: *const u8,
            args_len: u32,
        ) -> i32 {
            unsafe { $crate::rt::invoke::<$m>(capability, run, args, args_len) }
        }

        /// # Safety
        /// Called by the host only.
        #[cfg_attr(not(any(target_arch = "wasm32", feature = "linked")), unsafe(no_mangle))]
        pub unsafe extern "C" fn luna_module_api_call(
            api: u32,
            entry: u32,
            run: u64,
            input: *const u8,
            input_len: u32,
            output: *mut u8,
            output_cap: u32,
        ) -> i32 {
            unsafe {
                $crate::rt::api_call::<$m>(api, entry, run, input, input_len, output, output_cap)
            }
        }
    };
}

/// A scalar a [`layout!`] field holds, by the descriptor's name of its kind.
///
/// # Safety
/// Every bit pattern of the type's size is a value of it, and it has no padding: script code
/// builds the records of a [`layout!`] from any bytes of the kind `KIND` names.
///
/// ```compile_fail
/// #[derive(Clone, Copy)]
/// struct Odd(bool);
/// impl luna_abi::Scalar for Odd {
///     const KIND: &'static str = "u8";
/// }
/// ```
pub unsafe trait Scalar: Copy {
    const KIND: &'static str;
}

macro_rules! scalars {
    ($($t:ty),*) => {$(
        // SAFETY: an integer or a float of every bit pattern, without padding.
        unsafe impl Scalar for $t { const KIND: &'static str = stringify!($t); }
    )*};
}
scalars!(u8, i8, u16, i16, u32, i32, u64, i64, f32, f64);

/// An entity id as a [`record!`] field, of kind `entity`.
#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Entity(pub u64);

// SAFETY: a `u64`.
unsafe impl Scalar for Entity {
    const KIND: &'static str = "entity";
}

/// A struct [`layout!`] declared: [`Scalar`] fields laid out without padding, so every bit
/// pattern of it is a value. Code compiled from a module's script part builds such records
/// from bytes, and requires the marker of each record it does.
///
/// # Safety
/// Only [`layout!`] implements it.
pub unsafe trait Layout: Copy {}

/// Compiles only for a [`Layout`]: the check compiled code makes of a struct before it builds
/// it from bytes.
pub const fn is_layout<T: Layout>() {}

/// Declares the functions of a module crate's script part that its Rust part calls: each one's
/// name, parameters and result, as the entry file exports it by `export function`. The macro
/// expands to nothing; `luna-js2rs` reads it from `src/script.rs` when the crate builds and gives
/// each as `crate::ts::<name>(host, …) -> Result<T, i32>`. Parameters and results are `f64`
/// (a number), `bool` and `luna_js_rt::Entity`, and a result may be `()`. A declared
/// function the entry file does not export, or exports with another number of parameters, is a
/// build error naming both; the script's `return`s are checked against the declared result. An
/// exported function without a declaration has no Rust symbol.
///
/// ```
/// luna_abi::script_exports! {
///     /// The share of a hit armor of `reduction` takes off.
///     fn absorbed(reduction: f64) -> f64;
/// }
/// ```
#[macro_export]
macro_rules! script_exports {
    ($($declarations:tt)*) => {};
}

/// A component's layout in Rust: a `#[repr(C)]` struct of scalars ([`Scalar`]), with its
/// component name as `NAME` and the descriptor a module registers it by as `descriptor()`.
/// The fields are laid out in order without padding (order them by size, largest first), so
/// every byte of the struct is a field's. In a module crate with a script part, `luna-js2rs`
/// reads each `layout!` and gives the script a handle and declaration of it.
///
/// ```
/// luna_abi::layout! {
///     /// Damage taken is multiplied by `1 - reduction`.
///     pub struct Armor = "game.armor::Armor" { reduction: f32 }
/// }
/// assert_eq!(Armor::NAME, "game.armor::Armor");
/// ```
#[macro_export]
macro_rules! layout {
    ($(#[$meta:meta])* $vis:vis struct $name:ident = $component:literal {
        $($(#[$fmeta:meta])* $field:ident: $ty:ty),* $(,)?
    }) => {
        $crate::record! {
            $(#[$meta])*
            $vis struct $name = $component { $($(#[$fmeta])* $field: $ty),* }
        }

        const _: () = assert!(
            size_of::<$name>() == 0 $(+ size_of::<$ty>())*,
            concat!("`", stringify!($name), "` has padding: order its fields by size, largest first")
        );

        // SAFETY: `Scalar` fields without padding, which the assertion above checks.
        unsafe impl $crate::Layout for $name {}
    };
}

/// A record in Rust: a `#[repr(C)]` struct of scalars ([`Scalar`]), with its name as `NAME`,
/// its fields as `FIELDS` and the descriptor a module registers it by as `descriptor()`. Unlike
/// a [`layout!`] it may have padding, so script code does not build it: an API table's input or
/// output that a hot module reads and writes as bytes.
///
/// ```
/// luna_abi::record! {
///     pub struct Add = "counter.v1::Add" { entity: luna_abi::Entity, amount: u32 }
/// }
/// assert_eq!((Add::NAME, Add::FIELDS[1].offset, size_of::<Add>()), ("counter.v1::Add", 8, 16));
/// ```
#[macro_export]
macro_rules! record {
    ($(#[$meta:meta])* $vis:vis struct $name:ident = $component:literal {
        $($(#[$fmeta:meta])* $field:ident: $ty:ty),* $(,)?
    }) => {
        $(#[$meta])*
        #[repr(C)]
        #[derive(Clone, Copy, Debug, Default, PartialEq)]
        $vis struct $name {
            $($(#[$fmeta])* pub $field: $ty),*
        }

        impl $name {
            /// The record's name.
            pub const NAME: &'static str = $component;

            /// The record's fields, in order.
            pub const FIELDS: &'static [$crate::Field<'static>] = &[$($crate::Field {
                name: stringify!($field),
                offset: std::mem::offset_of!(Self, $field),
                kind: <$ty as $crate::Scalar>::KIND,
                count: 1,
                hint: "",
            }),*];

            /// The descriptor the component is registered by.
            pub fn descriptor() -> String {
                $crate::component_json(Self::NAME, size_of::<Self>(), align_of::<Self>(), Self::FIELDS)
            }
        }
    };
}

/// Declares an API table a hot module provides: the module `NAME` and `table()`, the JSON
/// description it passes to [`Host::provide_api`]. Records are [`record!`] or [`layout!`]
/// structs, so their sizes and offsets are the compiler's. Entries are numbered in order from
/// 0; `#[status(…)]` names [`status`] codes. Doc comments are for readers of the code: the
/// description holds none.
///
/// ```
/// luna_abi::record! { pub struct Ref = "counter.v1::Ref" { entity: luna_abi::Entity } }
/// luna_abi::record! { pub struct Value = "counter.v1::Value" { value: u32 } }
/// luna_abi::api! {
///     pub mod counter = "counter.v1", minor 0 {
///         0 => #[since(0)] #[thread(chunk)] #[status(OK, NOT_FOUND)] fn value(Ref) -> Value;
///     }
/// }
/// fn main() {
///     assert!(counter::table().starts_with(r#"{"api":{"name":"counter.v1","minor":0}"#));
/// }
/// ```
///
/// A status is one of the codes, not another item of [`status`]:
///
/// ```compile_fail
/// luna_abi::record! { pub struct V = "t.v1::V" { value: u32 } }
/// luna_abi::api! {
///     pub mod t = "t.v1", minor 0 {
///         0 => #[since(0)] #[thread(chunk)] #[status(OK, name)] fn get(V) -> V;
///     }
/// }
/// fn main() {
///     t::table();
/// }
/// ```
#[macro_export]
macro_rules! api {
    ($(#[$m:meta])* $vis:vis mod $module:ident = $name:literal, minor $minor:literal {
        $($(#[$fm:meta])* $id:literal => #[since($since:literal)] #[thread($thread:ident)]
            $(#[status($($st:ident),* $(,)?)])? $(#[deprecated(note = $note:literal)])?
            fn $f:ident($in:ty) -> $out:ty;)*
    }) => {
        $(#[$m])*
        $vis mod $module {
            #[allow(unused_imports)]
            use super::*;

            /// The table's versioned name.
            pub const NAME: &str = $name;

            const _: () = $crate::__entry_ids(&[$($id),*]);

            /// The table's description.
            pub fn table() -> String {
                $($($(let _: i32 = $crate::status::$st;)*)?)*
                $crate::api_json($name, $minor, &[$($crate::ApiEntry {
                    name: stringify!($f),
                    since: $since,
                    thread: $crate::__thread::$thread,
                    status: &[$($(stringify!($st)),*)?],
                    deprecated: None $(.or(Some($note)))?,
                    input: $crate::record_json(
                        <$in>::NAME, size_of::<$in>(), align_of::<$in>(), <$in>::FIELDS,
                    ),
                    output: $crate::record_json(
                        <$out>::NAME, size_of::<$out>(), align_of::<$out>(), <$out>::FIELDS,
                    ),
                }),*])
            }
        }
    };
}

/// Fails to compile unless API entry ids count up from 0 in order; not part of the public API.
#[doc(hidden)]
pub const fn __entry_ids(ids: &[u32]) {
    let mut i = 0;
    while i < ids.len() {
        assert!(
            ids[i] == i as u32,
            "API entries are numbered 0, 1, 2, … in order"
        );
        i += 1;
    }
}

/// The thread classes an API entry's `#[thread(…)]` names; not part of the public API.
#[doc(hidden)]
#[allow(non_upper_case_globals)]
pub mod __thread {
    pub const chunk: &str = "chunk";
    pub const exclusive: &str = "exclusive";
    pub const any: &str = "any";
}

/// `abi.json`: the host functions and the C API with their params and C types, results,
/// `since`, threads and deprecations. Natively only: the browser takes their docs from the pack.
#[cfg(not(target_arch = "wasm32"))]
pub const ABI_JSON: &str = include_str!("../abi.json");
