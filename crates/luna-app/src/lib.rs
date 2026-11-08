//! App: World + Schedule + modules, plugins and the capability catalog.

mod api;
mod app;
mod capability;
mod core_module;
mod hot;
mod module;
pub mod reflect;
pub mod testing;

pub use api::{Api, ApiCall, ApiDesc, ApiFn, ApiWorld, Thread};
pub use app::App;
pub use capability::{
    CapError, CapabilityDesc, CapabilityFn, CapabilityRegistry, Effects, Example,
};
pub use core_module::CORE;
pub use module::{
    ApiRef, Build, Contract, Determinism, Grants, Limits, Module, ModuleContext, ModuleError,
    ModuleInfo, ModuleManifest, ModuleState, Plugin, Provides, Requirement, Uses, set_state_blob,
    state_blob,
};
