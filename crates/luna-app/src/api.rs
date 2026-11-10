//! API tables: per-frame calls between modules, brokered by the host. A module provides a table
//! from its description (an `api/<table>.luna` file); users get an [`Api`] handle and call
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

/// An API description file: `[api <table> minor=<n>]`, then a `[function <name> since=<n>
/// thread=<class>]` section per entry, in id order.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ApiText {
    name: String,
    #[serde(serialize_with = "luna_format::attr")]
    minor: u32,
    #[serde(default)]
    functions: Vec<Function>,
}

/// The same description in JSON, as C callers give it and agents and scripts see it.
#[derive(Serialize, Deserialize)]
struct ApiJson {
    api: ApiHead,
    functions: Vec<Function>,
}

#[derive(Serialize, Deserialize)]
struct ApiHead {
    name: String,
    minor: u32,
}

#[derive(Serialize, Deserialize)]
#[serde(rename = "function", deny_unknown_fields)]
struct Function {
    name: String,
    #[serde(serialize_with = "luna_format::attr")]
    since: u32,
    #[serde(serialize_with = "luna_format::attr_word")]
    thread: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    deprecated: Option<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    doc: String,
    #[serde(
        default,
        skip_serializing_if = "Vec::is_empty",
        serialize_with = "luna_format::word"
    )]
    status: Vec<String>,
    input: Layout,
    output: Layout,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Layout {
    #[serde(serialize_with = "luna_format::word")]
    name: String,
    size: u32,
    align: u32,
    fields: Vec<LayoutField>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct LayoutField {
    #[serde(serialize_with = "luna_format::word")]
    name: String,
    offset: u32,
    #[serde(serialize_with = "luna_format::word")]
    kind: String,
    count: u32,
}

/// A parsed API table description: `{api: {name, minor}, functions: [{name, since, thread,
/// input, output, status, doc}]}` with `input` and `output` as layout descriptors. An entry's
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
    /// Parses a description file's text (kind `api`), or the JSON form C callers give.
    pub fn parse(text: &str) -> Result<ApiDesc, String> {
        let v: Value = if text.trim_start().starts_with('{') {
            serde_json::from_str(text).map_err(|e| format!("invalid JSON: {e}"))?
        } else {
            let doc = luna_format::parse(text).map_err(|e| e.to_string())?;
            if doc.sections.first().is_none_or(|s| s.kind != "api") {
                return Err("an API description starts with `[api <table> minor=<n>]`".into());
            }
            let t: ApiText = luna_format::from_document(&doc).map_err(|e| e.to_string())?;
            let api = ApiHead {
                name: t.name,
                minor: t.minor,
            };
            let functions = t.functions;
            serde_json::to_value(ApiJson { api, functions }).expect("descriptions serialize")
        };
        let name = v["api"]["name"].as_str().ok_or("API needs `api.name`")?;
        let minor = v["api"]["minor"].as_u64().ok_or("API needs `api.minor`")? as u32;
        let size = |f: &Value, key: &str| {
            crate::reflect::parse_descriptor(&f[key])
                .map(|d| d.size as usize)
                .map_err(|e| format!("API `{name}`: `{key}` of `{}`: {}", f["name"], e.0))
        };
        let mut entries = Vec::new();
        for f in v["functions"].as_array().ok_or("API needs `functions`")? {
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
            name: name.to_string(),
            minor,
            entries,
            description: v.clone(),
        })
    }

    /// The description in its JSON form.
    pub fn description(&self) -> &Value {
        &self.description
    }

    /// The description file's canonical text.
    pub fn to_text(&self) -> Result<String, String> {
        let j: ApiJson = serde_json::from_value(self.description.clone())
            .map_err(|e| format!("API `{}`: {e}", self.name))?;
        let t = ApiText {
            name: j.api.name,
            minor: j.api.minor,
            functions: j.functions,
        };
        let doc = luna_format::to_document(&t, "api").map_err(|e| e.to_string())?;
        Ok(luna_format::write(&doc))
    }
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

    /// The table's JSON description, with each entry's input and output layouts and doc.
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
    providers: Arc<std::sync::RwLock<Vec<Api>>>,
}

static PROVIDED: crate::ModuleCache<std::sync::RwLock<Vec<Api>>> = crate::ModuleCache::new();

/// The enabled provider of API table `name` in the App whose Registry is `registry`, for code that
/// holds only the Registry (an API entry, a system) and needs a table it cannot name in advance:
/// the blob codecs of `luna.scene`, the importers of `luna.assets`. Like [`crate::App::api`] it
/// does not make the caller depend on the provider, so the handle must not be kept past the
/// call that looked it up.
pub fn provided_api(registry: &Registry, name: &str) -> Option<Api> {
    let providers = PROVIDED.get(registry)?;
    let p = providers.read().unwrap_or_else(|e| e.into_inner());
    p.iter().find(|p| p.name() == name).cloned()
}

impl ApiBroker {
    /// Makes [`provided_api`] find these providers from `registry`.
    pub(crate) fn publish(&self, registry: &Registry) {
        PROVIDED.set(registry, &self.providers);
    }

    fn list(&self) -> std::sync::RwLockReadGuard<'_, Vec<Api>> {
        self.providers.read().unwrap_or_else(|e| e.into_inner())
    }

    pub(crate) fn insert(
        &mut self,
        module: &str,
        desc: ApiDesc,
        imp: Box<ApiFn>,
    ) -> Result<(), ModuleError> {
        let mut providers = self.providers.write().unwrap_or_else(|e| e.into_inner());
        if let Some(p) = providers.iter().find(|p| p.name() == desc.name) {
            return Err(ModuleError::DuplicateApi {
                api: desc.name,
                owner: p.0.module.clone(),
            });
        }
        providers.push(Api(Arc::new(Provider {
            module: module.to_string(),
            desc,
            imp,
            panicked: AtomicBool::new(false),
        })));
        Ok(())
    }

    /// The enabled provider of `name` at `minor` or later.
    pub(crate) fn get(&self, name: &str, minor: u32) -> Option<Api> {
        let p = self.list().iter().find(|p| p.name() == name)?.clone();
        (p.0.desc.minor >= minor).then_some(p)
    }

    /// The modules whose provided entries panicked.
    pub(crate) fn panicked(&self) -> Vec<String> {
        let list = self.list();
        let panicked = list.iter().map(|p| &p.0);
        let panicked = panicked.filter(|p| p.panicked.load(Ordering::Acquire));
        panicked.map(|p| p.module.clone()).collect()
    }

    /// The descriptions of the tables `module` provides.
    pub(crate) fn descriptions(&self, module: &str) -> Vec<Value> {
        let list = self.list();
        let tables = list.iter().filter(|p| p.0.module == module);
        tables.map(|p| p.description().clone()).collect()
    }

    pub(crate) fn remove_module(&mut self, module: &str) {
        let mut providers = self.providers.write().unwrap_or_else(|e| e.into_inner());
        providers.retain(|p| p.0.module != module);
    }

    /// `<table>.<entry>` for every entry of the tables `module` provides.
    pub(crate) fn entry_ids(&self, module: &str) -> Vec<String> {
        let list = self.list();
        let tables = list.iter().map(|p| &p.0);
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

/// Generates typed calls over an API table's entries: one function per entry taking the
/// [`Api`] handle, the Registry (`&Registry` from a chunk, `&mut Registry` for exclusive entries) and the
/// input, returning the output or a status.
///
/// ```ignore
/// luna_app::api_facade! {
///     pub mod math = "game.math.v1" {
///         0 => fn double(Number) -> Number;
///     }
/// }
/// ```
#[macro_export]
macro_rules! api_facade {
    ($(#[$m:meta])* $vis:vis mod $module:ident = $name:literal {
        $($(#[$fm:meta])* $id:literal => fn $f:ident($in:ty) -> $out:ty;)*
    }) => {
        $(#[$m])*
        $vis mod $module {
            #[allow(unused_imports)]
            use super::*;

            /// The table's versioned name.
            pub const NAME: &str = $name;

            $(
                $(#[$fm])*
                pub fn $f<'w>(
                    api: &$crate::Api,
                    registry: impl Into<$crate::ApiRegistry<'w>>,
                    input: &$in,
                ) -> Result<$out, i32> {
                    api.call($id, registry.into(), input)
                }
            )*
        }
    };
}
