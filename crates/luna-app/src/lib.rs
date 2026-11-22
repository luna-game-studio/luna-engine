//! App: Registry + Schedule + modules, plugins and the capability catalog.

mod api;
mod app;
mod boundary;
mod cache;
mod capability;
mod core_module;
pub mod cpu;
mod docs;
mod file_change;
mod hot;
mod invoke;
pub mod lang;
mod module;
pub mod reflect;
pub mod testing;

#[doc(hidden)]
pub use api::__declared_entry;
pub use api::{
    Api, ApiCall, ApiDesc, ApiFn, ApiRegistry, Thread, provided_api, provided_api_revision,
};
pub use app::App;
pub use boundary::{Boundary, READ, SystemAccess, WRITE};
pub use cache::{ModuleCache, Slot, SlotMut, SlotOwner, SlotRef};
pub use capability::{
    CapError, CapabilityDesc, CapabilityFn, CapabilityRegistry, Effects, Example, ResultSink,
    ScriptView,
};
pub use core_module::CORE;
#[cfg(not(target_arch = "wasm32"))]
pub use docs::parse_operation;
pub use docs::{DocEntry, DocError, DocExample, DocField, DocFile, NotLoadedDocs, tokenize};
pub use file_change::{ProjectFileChanged, report_file_change};
pub use hot::{HostScope, NativeLibrary, clock, host_table, parse_system, with_handle};
pub use invoke::{
    AGENT_LINK_ORIGIN, Catalog, InvokeRequest, InvokeResult, catalog_async, catalog_version,
    invoke_async, invoke_async_from, invoke_result, next_invoke_tag,
};
pub use luna_abi::LinkedModule;
#[doc(hidden)]
pub use luna_abi::{__entry_ids, __thread, status as __status};
pub use module::{
    Apis, Build, Contract, Determinism, Grants, Limits, Module, ModuleContext, ModuleError,
    ModuleExports, ModuleInfo, ModuleManifest, ModuleState, Plugin, Provides, StringsFile,
    TAGS_BLOB, Uses, builtin_tags, set_state_blob, set_tags, state_blob, tags,
};
pub use parking_lot::RwLock;
