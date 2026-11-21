//! Modules, C-owned modules (`luna_module_begin` / `luna_module_end`) and capabilities.

use std::collections::HashMap;
use std::ffi::{c_char, c_void};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use luna_app::{
    App, CapError, CapabilityDesc, Module, ModuleContext, ModuleError, ModuleManifest, ModuleState,
};
use luna_ecs::{ComponentId, QueryState, Registry, SystemDesc, SystemId};
use serde_json::{Value, json};

use crate::ecs::{ChunkFn, run_chunks};
use crate::*;

/// A pointer handed back to C callbacks untouched.
#[derive(Clone, Copy)]
pub(crate) struct UserData(pub *mut c_void);

// SAFETY: the library never dereferences it; C promises it may be used from any thread.
unsafe impl Send for UserData {}
unsafe impl Sync for UserData {}

impl UserData {
    /// A method so closures capture the whole `UserData` (Send + Sync), not the raw field.
    pub fn ptr(self) -> *mut c_void {
        self.0
    }
}

/// Collects the JSON result of a capability callback.
pub struct LunaResult {
    json: Option<String>,
}

/// Runs a capability: `args` is the JSON arguments (NUL-terminated, `args_len` excludes the NUL).
/// Set the JSON result with `luna_result_set` and return `LUNA_OK`. On failure return an error
/// status; text set with `luna_result_set` then becomes the error message. `app` may be used for
/// any `luna_*` call during the callback.
pub type LunaCapabilityFn = Option<
    unsafe extern "C" fn(
        user_data: *mut c_void,
        app: *mut LunaApp,
        args: *const c_char,
        args_len: usize,
        result: *mut LunaResult,
    ) -> LunaStatus,
>;

type CapFn = unsafe extern "C" fn(
    *mut c_void,
    *mut LunaApp,
    *const c_char,
    usize,
    *mut LunaResult,
) -> LunaStatus;

pub(crate) struct SystemReg {
    pub id: u64,
    /// Exclusive for `luna_system_add`; declared for `luna_system_register`.
    pub desc: SystemDesc,
    pub cb: ChunkFn,
    pub user: UserData,
    /// The schedule's id while the module is enabled.
    pub live: Option<SystemId>,
}

pub(crate) enum Reg {
    System(SystemReg),
    Capability {
        desc: CapabilityDesc,
        cb: CapFn,
        user: UserData,
    },
}

type Regs = Arc<Mutex<Vec<Reg>>>;

/// What a C module's systems share: its registrations and whether one of its systems failed.
#[derive(Clone, Default)]
struct Shared {
    regs: Regs,
    faulted: Arc<AtomicBool>,
}

/// C-side bookkeeping per App: from its first use until `luna_app_destroy`.
#[derive(Default)]
struct CState {
    modules: HashMap<String, Shared>,
    current: Option<String>,
    next_system: u64,
    /// Components `luna_component_register` created; C may write them even when they are outputs.
    created: Vec<ComponentId>,
}

pub(crate) fn created_by_c(registry: &Registry, id: ComponentId) -> bool {
    state_of(registry).created.contains(&id)
}

pub(crate) fn note_created(app: &mut App, id: ComponentId) {
    state(app).created.push(id);
}

/// Runs `f` inside the open C module when there is one, so what it registers belongs to that
/// module's contract; otherwise on the bare App.
pub(crate) fn in_open_module<R>(app: &mut App, f: impl FnOnce(&mut Registry) -> R) -> R {
    let open = state(app).current.clone();
    match open.filter(|name| app.module_state(name) == Some(ModuleState::Enabled)) {
        Some(name) => (app.with_module(&name, |ctx| f(ctx.registry())))
            .expect("an enabled module takes registrations"),
        None => f(&mut app.registry),
    }
}

/// Every App's `CState`, by Registry id. Held only for one statement or a short block.
static STATES: Mutex<Vec<(u64, CState)>> = Mutex::new(Vec::new());

struct StateGuard(std::sync::MutexGuard<'static, Vec<(u64, CState)>>, usize);

impl std::ops::Deref for StateGuard {
    type Target = CState;
    fn deref(&self) -> &CState {
        &self.0[self.1].1
    }
}

impl std::ops::DerefMut for StateGuard {
    fn deref_mut(&mut self) -> &mut CState {
        &mut self.0[self.1].1
    }
}

fn state_of(registry: &Registry) -> StateGuard {
    let mut all = STATES.lock().unwrap_or_else(|e| e.into_inner());
    let i = match all.iter().position(|(id, _)| *id == registry.id()) {
        Some(i) => i,
        None => {
            all.push((registry.id(), CState::default()));
            all.len() - 1
        }
    };
    StateGuard(all, i)
}

fn state(app: &App) -> StateGuard {
    state_of(&app.registry)
}

/// Forgets `app`'s C-side bookkeeping; `luna_app_destroy` calls it.
pub(crate) fn drop_state(app: &App) {
    let mut all = STATES.lock().unwrap_or_else(|e| e.into_inner());
    all.retain(|(id, _)| *id != app.registry.id());
}

/// A module whose systems and capabilities come from C; `load` registers them again.
struct CModule {
    manifest: ModuleManifest,
    shared: Shared,
}

impl Module for CModule {
    fn manifest(&self) -> ModuleManifest {
        self.manifest.clone()
    }

    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        self.shared.faulted.store(false, Ordering::Release);
        for reg in self.shared.regs.lock().unwrap().iter_mut() {
            register(ctx, reg, &self.shared.faulted)?;
        }
        Ok(())
    }

    fn faulted(&self) -> bool {
        self.shared.faulted.load(Ordering::Acquire)
    }
}

fn register(
    ctx: &mut ModuleContext,
    reg: &mut Reg,
    faulted: &Arc<AtomicBool>,
) -> Result<(), ModuleError> {
    match reg {
        Reg::System(s) => {
            let (cb, user, faulted) = (s.cb, s.user, faulted.clone());
            let parallel = s.desc.parallel;
            // An exclusive system may write what C may write; a declared one what it declares.
            let declared = (!s.desc.exclusive).then(|| s.desc.clone());
            s.live = Some(ctx.system(s.desc.clone(), move |w, q: &mut QueryState| {
                // A failed system's module is unloaded after the frame; its systems stop now.
                if faulted.load(Ordering::Acquire) {
                    return;
                }
                // Below the row threshold of `for_each_auto` the pool costs more than it saves.
                let parallel = parallel && q.wants_threads(w);
                if run_chunks(w, q, cb, user, parallel, declared.as_ref()) != LUNA_OK {
                    faulted.store(true, Ordering::Release);
                }
            })?);
            Ok(())
        }
        Reg::Capability { desc, cb, user } => {
            let (cb, user) = (*cb, *user);
            ctx.capability(desc.clone(), move |app, args| {
                call_capability(cb, user, app, args)
            })
        }
    }
}

fn call_capability(
    cb: CapFn,
    user: UserData,
    app: &mut App,
    args: Value,
) -> Result<Value, CapError> {
    let mut args = args.to_string();
    let len = args.len();
    args.push('\0');
    let mut result = LunaResult { json: None };
    let app = app as *mut App as *mut LunaApp;
    // SAFETY: the callback gets valid pointers that outlive the call.
    let status = unsafe { cb(user.0, app, args.as_ptr().cast(), len, &mut result) };
    match (status, result.json) {
        (LUNA_OK, None) => Ok(Value::Null),
        (LUNA_OK, Some(j)) => serde_json::from_str(&j)
            .map_err(|e| CapError::Failed(format!("capability result is not JSON: {e}"))),
        (s, msg) => Err(CapError::from_status(
            s,
            msg.unwrap_or_else(|| format!("capability callback returned status {s}")),
        )),
    }
}

/// Records a registration under the current C module and registers it now if the module is
/// enabled.
pub(crate) fn add_registration(app: &mut App, mut reg: Reg) -> Res {
    let (current, shared) = {
        let st = state(app);
        let shared = st.current.as_ref().map(|name| st.modules[name].clone());
        (st.current.clone(), shared)
    };
    let (Some(name), Some(shared)) = (current, shared) else {
        return err(
            LUNA_ERR_FAILED,
            "no module is open; call luna_module_begin first",
        );
    };
    // A disabled module registers it when it is enabled again.
    if app.module_state(&name) == Some(ModuleState::Enabled) {
        app.with_module(&name, |ctx| register(ctx, &mut reg, &shared.faulted))??;
    }
    shared.regs.lock().unwrap().push(reg);
    Ok(())
}

pub(crate) fn next_system_id(app: &mut App) -> u64 {
    let mut st = state(app);
    st.next_system += 1;
    st.next_system
}

pub(crate) fn remove_system(app: &mut App, id: u64) -> Res {
    let regs: Vec<Regs> = state(app)
        .modules
        .values()
        .map(|m| m.regs.clone())
        .collect();
    for regs in regs {
        let mut regs = regs.lock().unwrap();
        if let Some(i) = regs
            .iter()
            .position(|r| matches!(r, Reg::System(s) if s.id == id))
        {
            if let Reg::System(SystemReg {
                live: Some(sid), ..
            }) = regs.remove(i)
            {
                app.remove_system(sid);
            }
            return Ok(());
        }
    }
    err(LUNA_ERR_NOT_FOUND, format!("no C system with id {id}"))
}

/// Writes `{"modules": [...]}` with every module's name, version, plugin, state and what it owns.
///
/// # Safety
/// `app` must be a live App and `out` a valid pointer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_module_list(app: *mut LunaApp, out: *mut LunaBuf) -> LunaStatus {
    guard(|| {
        let list = self::app(app)?.invoke("module.list", json!({}))?;
        put_json(out, &list)
    })
}

/// Enables a disabled module (runs its `load`).
///
/// # Safety
/// `app` must be a live App; `name` must point to `name_len` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_module_enable(
    app: *mut LunaApp,
    name: *const c_char,
    name_len: usize,
) -> LunaStatus {
    guard(|| Ok(self::app(app)?.enable_module(text(name, name_len, "name")?)?))
}

/// Disables a module: removes its systems and capabilities, keeps Registry data.
///
/// # Safety
/// `app` must be a live App; `name` must point to `name_len` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_module_disable(
    app: *mut LunaApp,
    name: *const c_char,
    name_len: usize,
) -> LunaStatus {
    guard(|| Ok(self::app(app)?.disable_module(text(name, name_len, "name")?)?))
}

/// Loads a hot module from a native shared library, enables it and writes its name
/// to `out_name`. Registry data registered by an earlier load of the same module is reused.
///
/// # Safety
/// `app` must be a live App; `path` must point to `path_len` bytes; `out_name` must be valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_module_load_hot(
    app: *mut LunaApp,
    path: *const c_char,
    path_len: usize,
    out_name: *mut LunaBuf,
) -> LunaStatus {
    guard(|| {
        let path = text(path, path_len, "path")?;
        let name = self::app(app)?
            .load_hot_module(path)
            .or_else(|e| err(LUNA_ERR_FAILED, format!("loading `{path}` failed: {e}")))?;
        put_buf(out_name, name)
    })
}

/// Unloads a module: its systems and capabilities go away (and a hot module's code), Registry
/// data stays.
///
/// # Safety
/// `app` must be a live App; `name` must point to `name_len` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_module_unload(
    app: *mut LunaApp,
    name: *const c_char,
    name_len: usize,
) -> LunaStatus {
    guard(|| Ok(self::app(app)?.unload_module(text(name, name_len, "name")?)?))
}

/// Unloads and loads a module again; a hot module picks up the current code from its file.
///
/// # Safety
/// `app` must be a live App; `name` must point to `name_len` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_module_reload(
    app: *mut LunaApp,
    name: *const c_char,
    name_len: usize,
) -> LunaStatus {
    guard(|| Ok(self::app(app)?.reload_module(text(name, name_len, "name")?)?))
}

/// Opens the C module `name`, creating and enabling it if it does not exist. Systems and
/// capabilities added until `luna_module_end` belong to it and are removed when it is disabled.
/// Fails if a module is already open or `name` belongs to a module not created here.
///
/// # Safety
/// `app` must be a live App; `name` must point to `name_len` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_module_begin(
    app: *mut LunaApp,
    name: *const c_char,
    name_len: usize,
) -> LunaStatus {
    guard(|| {
        let name = text(name, name_len, "name")?;
        begin(self::app(app)?, ModuleManifest::new(name, "0.0.0"))
    })
}

/// Opens the C module the manifest JSON describes, creating and enabling it if it does not
/// exist: the manifest is a hot module's `luna.module` in its JSON form, `{"module": {"name",
/// "version", "provides": {"apis": {<table>: <minor>}}, "uses", "grants", ...}, "requires":
/// {<module>: <version range>}}` (unknown keys are invalid), and is resolved like any other
/// module's, so a missing required module fails. A module created earlier is reopened and keeps
/// its first manifest. Otherwise as `luna_module_begin`.
///
/// # Safety
/// `app` must be a live App; `manifest` must point to `manifest_len` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_module_begin_manifest(
    app: *mut LunaApp,
    manifest: *const c_char,
    manifest_len: usize,
) -> LunaStatus {
    guard(|| {
        let json = json_arg(manifest, manifest_len, "manifest")?;
        let tags = self::app(app)?.tags();
        let file = luna_data::json::from_value(&json).map_err(|e| e[0].to_string());
        let manifest = file
            .and_then(|f| ModuleManifest::from_item(&f, &tags))
            .or_else(|e| {
                err(
                    LUNA_ERR_INVALID,
                    format!("`manifest` is not a manifest: {e}"),
                )
            })?;
        begin(self::app(app)?, manifest)
    })
}

fn begin(app: &mut App, manifest: ModuleManifest) -> Res {
    let name = manifest.name.clone();
    if let Some(open) = state(app).current.clone() {
        return err(
            LUNA_ERR_FAILED,
            format!("module `{open}` is still open; call luna_module_end first"),
        );
    }
    if !state(app).modules.contains_key(&name) {
        if app.module(&name).is_some() {
            return err(
                LUNA_ERR_FAILED,
                format!("module `{name}` was not created through the C API"),
            );
        }
        let shared = Shared::default();
        app.add_module(CModule {
            manifest,
            shared: shared.clone(),
        })?;
        state(app).modules.insert(name.clone(), shared);
    }
    state(app).current = Some(name);
    Ok(())
}

/// Closes the module opened by `luna_module_begin`.
///
/// # Safety
/// `app` must be a live App.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_module_end(app: *mut LunaApp) -> LunaStatus {
    guard(|| match state(self::app(app)?).current.take() {
        Some(_) => Ok(()),
        None => err(LUNA_ERR_FAILED, "no module is open"),
    })
}

/// Runs a capability with JSON arguments (empty means `{}`) and writes its JSON result to `out`.
///
/// # Safety
/// `app` must be a live App; `id` and `args` must point to their lengths in bytes; `out` valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_capability_invoke(
    app: *mut LunaApp,
    id: *const c_char,
    id_len: usize,
    args: *const c_char,
    args_len: usize,
    out: *mut LunaBuf,
) -> LunaStatus {
    guard(|| {
        let app = self::app(app)?;
        let id = text(id, id_len, "id")?;
        let result = app.invoke(id, json_arg(args, args_len, "args")?)?;
        put_json(out, &result)
    })
}

/// Writes the capability catalog `{version, capabilities: [descriptor]}` to `out`.
///
/// # Safety
/// `app` must be a live App and `out` a valid pointer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_capability_catalog(
    app: *mut LunaApp,
    out: *mut LunaBuf,
) -> LunaStatus {
    guard(|| put_json(out, &self::app(app)?.catalog_json()))
}

/// Writes the doc entry `id` of a loaded module to `out` as JSON, as the `docs.get` capability
/// returns it: `{entry, module, capability?, refs?}`. `LUNA_ERR_NOT_FOUND` for an id no loaded
/// module documents.
///
/// # Safety
/// `app` must be a live App; `id` must point to `id_len` bytes; `out` valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_docs_get(
    app: *mut LunaApp,
    id: *const c_char,
    id_len: usize,
    out: *mut LunaBuf,
) -> LunaStatus {
    guard(|| {
        let app = self::app(app)?;
        let id = text(id, id_len, "id")?;
        put_json(
            out,
            &app.invoke("docs.get", serde_json::json!({ "id": id }))?,
        )
    })
}

/// Registers a capability served by `callback` under the open C module. `desc` is the descriptor
/// JSON: `id` and `effects` (`read_only`, `mutating`, `destructive`) are required; `title`,
/// `summary`, `description`, `keywords`, `input_schema`, `output_schema`, `idempotent`,
/// `examples` (`[{args, note}]`) and `docs` are optional.
///
/// # Safety
/// `app` must be a live App; `desc` must point to `desc_len` bytes; `callback` must stay callable
/// with `user_data` from any thread while the capability is registered.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_capability_register(
    app: *mut LunaApp,
    desc: *const c_char,
    desc_len: usize,
    callback: LunaCapabilityFn,
    user_data: *mut c_void,
) -> LunaStatus {
    guard(|| {
        let app = self::app(app)?;
        let desc = CapabilityDesc::from_json(&json_arg(desc, desc_len, "desc")?)
            .or_else(|e| err(LUNA_ERR_INVALID, e))?;
        let Some(cb) = callback else {
            return err(LUNA_ERR_INVALID, "`callback` is null");
        };
        add_registration(
            app,
            Reg::Capability {
                desc,
                cb,
                user: UserData(user_data),
            },
        )
    })
}

/// Sets the JSON result (or, on failure, the error message) of a capability callback.
///
/// # Safety
/// `result` must be the pointer passed to the running callback; `json` must point to `len` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_result_set(
    result: *mut LunaResult,
    json: *const c_char,
    len: usize,
) -> LunaStatus {
    guard(|| {
        let s = text(json, len, "json")?.to_string();
        non_null(result, "result")?.json = Some(s);
        Ok(())
    })
}
