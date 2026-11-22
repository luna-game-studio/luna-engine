//! API tables: per-frame calls between modules, brokered by the host. A module provides a table
//! from its description, which [`api!`] declares in Rust; users get an [`Api`] handle and call
//! entries by index with POD input and output bytes.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use luna_abi::status;
use luna_ecs::{Component, Registry};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::ModuleError;

/// Where an API entry may be called from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Thread {
    /// From parallel chunk callbacks and exclusive code; reads only, defers writes.
    Chunk,
    /// Only with the whole Registry: exclusive systems, capability handlers, C.
    Exclusive,
    Any,
}

#[derive(Clone, Debug)]
struct Entry {
    name: String,
    thread: Thread,
    input: usize,
    output: usize,
}

/// A table's description: `{api: {name, minor}, functions: [{name, since, thread, status?,
/// deprecated?, input, output}]}`, with `input` and `output` as record layouts.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ApiJson {
    api: ApiHead,
    functions: Vec<Function>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ApiHead {
    name: String,
    minor: u32,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Function {
    name: String,
    since: u32,
    thread: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    status: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    deprecated: Option<String>,
    input: Layout,
    output: Layout,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Layout {
    name: String,
    size: u32,
    align: u32,
    fields: Vec<LayoutField>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct LayoutField {
    name: String,
    offset: u32,
    kind: String,
    #[serde(default = "one")]
    count: u32,
}

fn one() -> u32 {
    1
}

/// A parsed API table description: `{api: {name, minor}, functions: [{name, since, thread,
/// input, output, status, deprecated?}]}` with `input` and `output` as layout descriptors. An entry's
/// index in `functions` is its id.
#[derive(Clone, Debug)]
pub struct ApiDesc {
    pub name: String,
    pub minor: u32,
    entries: Vec<Entry>,
    /// The description in its JSON form.
    description: Value,
}

impl ApiDesc {
    /// Parses a description in its JSON form, as `api!` generates it and C callers give it.
    pub fn parse(json: &str) -> Result<ApiDesc, String> {
        let v =
            serde_json::from_str(json).map_err(|e| format!("an API description is JSON: {e}"))?;
        Self::from_value(v)
    }

    fn from_value(v: Value) -> Result<ApiDesc, String> {
        let name = v["api"]["name"].as_str().unwrap_or("?").to_string();
        let parsed: ApiJson =
            serde_json::from_value(v).map_err(|e| format!("API `{name}`: {e}"))?;
        let v = serde_json::to_value(&parsed).expect("descriptions serialize");
        let size = |f: &Value, key: &str| {
            crate::reflect::parse_descriptor(&f[key])
                .map(|d| d.size as usize)
                .map_err(|e| format!("API `{name}`: `{key}` of `{}`: {}", f["name"], e.0))
        };
        let mut entries = Vec::new();
        for f in v["functions"].as_array().into_iter().flatten() {
            let thread = match f["thread"].as_str() {
                Some("chunk") => Thread::Chunk,
                Some("exclusive") => Thread::Exclusive,
                Some("any") => Thread::Any,
                t => return Err(format!("API `{name}`: unknown thread class {t:?}")),
            };
            entries.push(Entry {
                name: f["name"].as_str().unwrap_or_default().to_string(),
                thread,
                input: size(f, "input")?,
                output: size(f, "output")?,
            });
        }
        Ok(ApiDesc {
            name,
            minor: parsed.api.minor,
            entries,
            description: v,
        })
    }

    /// The description in its JSON form.
    pub fn description(&self) -> &Value {
        &self.description
    }

    /// The table `api!` declares; not part of the public API.
    #[doc(hidden)]
    pub fn __declared(name: &str, minor: u32, functions: Vec<Value>) -> ApiDesc {
        let v = serde_json::json!({"api": {"name": name, "minor": minor}, "functions": functions});
        Self::from_value(v).unwrap_or_else(|e| panic!("{e}"))
    }
}

/// An entry `api!` declares, its records from their descriptors; not part of the public API.
#[doc(hidden)]
pub fn __declared_entry<I: Component, O: Component>(
    name: &str,
    since: u32,
    thread: &str,
    status: &[&str],
    deprecated: Option<&str>,
) -> Value {
    let record = |d: luna_ecs::ComponentDesc| {
        let fields = d.fields.iter().map(|f| {
            let kind = crate::reflect::kind_name(f.kind);
            serde_json::json!({"name": f.name, "offset": f.offset, "kind": kind, "count": f.count})
        });
        let fields: Vec<Value> = fields.collect();
        serde_json::json!({"name": d.name, "size": d.size, "align": d.align, "fields": fields})
    };
    let mut f = serde_json::json!({
        "name": name, "since": since, "thread": thread, "status": status,
        "input": record(I::descriptor()), "output": record(O::descriptor()),
    });
    if let Some(note) = deprecated {
        f["deprecated"] = note.into();
    }
    f
}

/// The Registry an API call may use: shared from a chunk, exclusive otherwise.
pub enum ApiRegistry<'a> {
    Chunk(&'a Registry),
    Exclusive(&'a mut Registry),
}

impl ApiRegistry<'_> {
    pub fn read(&self) -> &Registry {
        match self {
            ApiRegistry::Chunk(w) => w,
            ApiRegistry::Exclusive(w) => w,
        }
    }

    /// The Registry for writing, in an exclusive call only.
    pub fn write(&mut self) -> Option<&mut Registry> {
        match self {
            ApiRegistry::Chunk(_) => None,
            ApiRegistry::Exclusive(w) => Some(w),
        }
    }
}

impl<'a> From<&'a Registry> for ApiRegistry<'a> {
    fn from(w: &'a Registry) -> Self {
        ApiRegistry::Chunk(w)
    }
}

impl<'a> From<&'a mut Registry> for ApiRegistry<'a> {
    fn from(w: &'a mut Registry) -> Self {
        ApiRegistry::Exclusive(w)
    }
}

/// One call of an API entry, as its provider sees it. `input` and `output` are exactly the
/// entry's described sizes.
pub struct ApiCall<'a> {
    pub entry: u32,
    pub input: &'a [u8],
    pub output: &'a mut [u8],
    pub registry: ApiRegistry<'a>,
}

impl ApiCall<'_> {
    /// The input as `T`; `INVALID` if the sizes differ.
    pub fn input<T: Component>(&self) -> Result<T, i32> {
        if self.input.len() != size_of::<T>() {
            return Err(status::INVALID);
        }
        // SAFETY: `T` is plain data of exactly this many bytes.
        Ok(unsafe { (self.input.as_ptr() as *const T).read_unaligned() })
    }

    /// Writes `v` as the output; returns `OK`, or `INVALID` if the sizes differ.
    pub fn output<T: Component>(&mut self, v: &T) -> i32 {
        if self.output.len() != size_of::<T>() {
            return status::INVALID;
        }
        self.output.copy_from_slice(bytes_of(v));
        status::OK
    }
}

fn bytes_of<T: Component>(v: &T) -> &[u8] {
    // SAFETY: components are plain data.
    unsafe { std::slice::from_raw_parts(v as *const T as *const u8, size_of::<T>()) }
}

/// A provider's implementation of every entry of its table; returns a status.
pub type ApiFn = dyn Fn(&mut ApiCall) -> i32 + Send + Sync;

pub(crate) struct Provider {
    pub(crate) module: String,
    desc: ApiDesc,
    imp: Box<ApiFn>,
    /// An entry panicked: the provider's module faults, and calls fail until it is unloaded.
    panicked: AtomicBool,
}

/// A handle to the enabled provider of an API table. Its user is unloaded before the provider
/// is, so a handle never outlives the provider it names.
#[derive(Clone)]
pub struct Api(pub(crate) Arc<Provider>);

impl Api {
    pub fn name(&self) -> &str {
        &self.0.desc.name
    }

    /// The table's JSON description, with each entry's input and output layouts.
    pub fn description(&self) -> &Value {
        &self.0.desc.description
    }

    /// Calls entry `entry`. `input` must be the entry's input size and `output` at least its
    /// output size (`INVALID`); an `exclusive` entry needs an exclusive Registry (`WRONG_PHASE`).
    /// A panicking provider returns `PANIC` and faults its module; until the App unloads it
    /// (after the current system or invoke), its entries return `FAILED`.
    pub fn call_raw(
        &self,
        entry: u32,
        registry: ApiRegistry,
        input: &[u8],
        output: &mut [u8],
    ) -> i32 {
        let Some(e) = self.0.desc.entries.get(entry as usize) else {
            return status::NOT_FOUND;
        };
        if input.len() != e.input || output.len() < e.output {
            return status::INVALID;
        }
        if e.thread == Thread::Exclusive && matches!(registry, ApiRegistry::Chunk(_)) {
            return status::WRONG_PHASE;
        }
        if self.0.panicked.load(Ordering::Acquire) {
            return status::FAILED;
        }
        let mut call = ApiCall {
            entry,
            input,
            output: &mut output[..e.output],
            registry,
        };
        catch_unwind(AssertUnwindSafe(|| (self.0.imp)(&mut call))).unwrap_or_else(|_| {
            self.0.panicked.store(true, Ordering::Release);
            status::PANIC
        })
    }

    /// Calls entry `entry` with typed input and output; the generated facades call this.
    pub fn call<I: Component, O: Component + Default>(
        &self,
        entry: u32,
        registry: ApiRegistry,
        input: &I,
    ) -> Result<O, i32> {
        let mut out = O::default();
        // SAFETY: `O` is plain data; any bytes the provider writes are a value of it.
        let bytes = unsafe {
            std::slice::from_raw_parts_mut(&mut out as *mut O as *mut u8, size_of::<O>())
        };
        match self.call_raw(entry, registry, bytes_of(input), bytes) {
            s if s < 0 => Err(s),
            _ => Ok(out),
        }
    }
}

/// The enabled providers, one per API name. The list is shared with [`provided_api`], which
/// finds it from the App's Registry.
#[derive(Default)]
pub(crate) struct ApiBroker {
    providers: Arc<std::sync::RwLock<Providers>>,
}

#[derive(Default)]
struct Providers {
    apis: Vec<Api>,
    revision: u64,
}

static PROVIDED: crate::ModuleCache<std::sync::RwLock<Providers>> = crate::ModuleCache::new();

/// A revision that changes when the Registry's App adds or removes an API provider.
pub fn provided_api_revision(registry: &Registry) -> u64 {
    PROVIDED
        .get(registry)
        .map_or(0, |p| p.read().unwrap_or_else(|e| e.into_inner()).revision)
}

/// The enabled provider of API table `name` in the App whose Registry is `registry`, for code that
/// holds only the Registry (an API entry, a system) and needs a table it cannot name in advance:
/// the blob codecs of `luna.scene`, the importers of `luna.assets`. Like [`crate::App::api`] it
/// does not make the caller depend on the provider, so the handle must not be kept past the
/// call that looked it up.
pub fn provided_api(registry: &Registry, name: &str) -> Option<Api> {
    let providers = PROVIDED.get(registry)?;
    let p = providers.read().unwrap_or_else(|e| e.into_inner());
    p.apis.iter().find(|p| p.name() == name).cloned()
}

impl ApiBroker {
    /// Makes [`provided_api`] find these providers from `registry`.
    pub(crate) fn publish(&self, registry: &Registry) {
        PROVIDED.set(registry, &self.providers);
    }

    fn list(&self) -> std::sync::RwLockReadGuard<'_, Providers> {
        self.providers.read().unwrap_or_else(|e| e.into_inner())
    }

    pub(crate) fn insert(
        &mut self,
        module: &str,
        desc: ApiDesc,
        imp: Box<ApiFn>,
    ) -> Result<(), ModuleError> {
        let mut providers = self.providers.write().unwrap_or_else(|e| e.into_inner());
        if let Some(p) = providers.apis.iter().find(|p| p.name() == desc.name) {
            return Err(ModuleError::DuplicateApi {
                api: desc.name,
                owner: p.0.module.clone(),
            });
        }
        providers.apis.push(Api(Arc::new(Provider {
            module: module.to_string(),
            desc,
            imp,
            panicked: AtomicBool::new(false),
        })));
        providers.revision = providers.revision.wrapping_add(1);
        Ok(())
    }

    /// The enabled provider of `name` at `minor` or later.
    pub(crate) fn get(&self, name: &str, minor: u32) -> Option<Api> {
        let p = self.list().apis.iter().find(|p| p.name() == name)?.clone();
        (p.0.desc.minor >= minor).then_some(p)
    }

    /// The modules whose provided entries panicked.
    pub(crate) fn panicked(&self) -> Vec<String> {
        let list = self.list();
        let panicked = list.apis.iter().map(|p| &p.0);
        let panicked = panicked.filter(|p| p.panicked.load(Ordering::Acquire));
        panicked.map(|p| p.module.clone()).collect()
    }

    /// The descriptions of the tables `module` provides.
    pub(crate) fn descriptions(&self, module: &str) -> Vec<Value> {
        let list = self.list();
        let tables = list.apis.iter().filter(|p| p.0.module == module);
        tables.map(|p| p.description().clone()).collect()
    }

    pub(crate) fn tables_of(&self, module: &str) -> Vec<Api> {
        self.list()
            .apis
            .iter()
            .filter(|p| p.0.module == module)
            .cloned()
            .collect()
    }

    pub(crate) fn remove_module(&mut self, module: &str) {
        let mut providers = self.providers.write().unwrap_or_else(|e| e.into_inner());
        let was = providers.apis.len();
        providers.apis.retain(|p| p.0.module != module);
        if providers.apis.len() != was {
            providers.revision = providers.revision.wrapping_add(1);
        }
    }

    /// `<table>.<entry>` for every entry of the tables `module` provides.
    pub(crate) fn entry_ids(&self, module: &str) -> Vec<String> {
        let list = self.list();
        let tables = list.apis.iter().map(|p| &p.0);
        let tables = tables.filter(|p| p.module == module);
        let ids = tables.flat_map(|p| {
            let table = &p.desc.name;
            p.desc
                .entries
                .iter()
                .map(move |e| format!("{table}.{}", e.name))
        });
        ids.collect()
    }
}

/// Declares an API table: the module `NAME`, a typed call per entry taking the [`Api`] handle,
/// the Registry (`&Registry` from a chunk, `&mut Registry` for exclusive entries) and the input,
/// returning the output or a status, and `table()`, the description a provider passes to
/// [`crate::ModuleContext::provide`]. Records are `component!` types, so their sizes and offsets
/// are the compiler's. Entries are numbered in order from 0; `#[status(…)]` names
/// `luna_abi::status` codes and `#[deprecated(note = "…")]` deprecates the call too. Doc
/// comments are for readers of the code: the description holds none.
///
/// ```ignore
/// luna_app::api! {
///     pub mod math = "game.math.v1", minor 0 {
///         0 => #[since(0)] #[thread(chunk)] #[status(OK, INVALID)]
///             fn double(Number) -> Number;
///     }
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

            $(
                $(#[$fm])*
                $(#[deprecated(note = $note)])?
                pub fn $f<'w>(
                    api: &$crate::Api,
                    registry: impl Into<$crate::ApiRegistry<'w>>,
                    input: &$in,
                ) -> Result<$out, i32> {
                    api.call($id, registry.into(), input)
                }
            )*

            /// The table's description.
            pub fn table() -> $crate::ApiDesc {
                $($($(let _: i32 = $crate::__status::$st;)*)?)*
                $crate::ApiDesc::__declared($name, $minor, vec![$(
                    $crate::__declared_entry::<$in, $out>(
                        stringify!($f),
                        $since,
                        $crate::__thread::$thread,
                        &[$($(stringify!($st)),*)?],
                        None $(.or(Some($note)))?,
                    )
                ),*])
            }
        }
    };
}
