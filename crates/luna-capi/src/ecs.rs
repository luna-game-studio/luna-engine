//! Components, entities, queries, deferred commands and C systems.

use std::ffi::{c_char, c_void};
use std::sync::atomic::{AtomicI32, Ordering};

use luna_app::reflect;
use luna_ecs::{
    Access, Commands, ComponentDesc, ComponentFlags, ComponentId, Entity, QueryDesc, QueryState,
    RawChunk, Registry, Stage, SystemDesc,
};

use crate::module::{
    Reg, SystemReg, UserData, add_registration, created_by_c, in_open_module, next_system_id,
    note_created, remove_system,
};
use crate::*;

pub const LUNA_ACCESS_ENTITY: u32 = 0;
pub const LUNA_ACCESS_READ: u32 = 1;
pub const LUNA_ACCESS_WRITE: u32 = 2;

pub const LUNA_STAGE_STARTUP: u32 = 0;
pub const LUNA_STAGE_FIRST: u32 = 1;
pub const LUNA_STAGE_PRE_UPDATE: u32 = 2;
pub const LUNA_STAGE_UPDATE: u32 = 3;
pub const LUNA_STAGE_POST_UPDATE: u32 = 4;
pub const LUNA_STAGE_RENDER: u32 = 5;
pub const LUNA_STAGE_LAST: u32 = 6;
/// One run per fixed step, between `LUNA_STAGE_PRE_UPDATE` and `LUNA_STAGE_UPDATE`.
pub const LUNA_STAGE_FIXED: u32 = 7;

/// One query term: `access` is a `LUNA_ACCESS_*` constant; `component` is ignored for entities.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct LunaTerm {
    pub access: u32,
    pub component: u32,
}

/// What a query matches. Each chunk column `i` belongs to `terms[i]`. Rows must have every
/// `with` component, none of the `without` ones, and every `changed` component changed since the
/// query's last run. Arrays may be null when their count is 0.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct LunaQueryDesc {
    pub terms: *const LunaTerm,
    pub term_count: usize,
    pub with: *const u32,
    pub with_count: usize,
    pub without: *const u32,
    pub without_count: usize,
    pub changed: *const u32,
    pub changed_count: usize,
}

/// Consecutive rows of one table. `entities` has `len` ids; `columns[i]` points at the first row
/// of term `i` (packed component values, or entity ids for `LUNA_ACCESS_ENTITY`). Valid only
/// during the callback.
#[repr(C)]
#[derive(Debug)]
pub struct LunaChunk {
    pub len: usize,
    pub entities: *const u64,
    pub columns: *const *mut u8,
    pub column_count: usize,
}

/// Deferred structural changes, applied after the query or system finishes.
pub struct LunaCommands<'a> {
    cmds: &'a mut Commands,
    sizes: &'a [u32],
    /// Per component id: whether these commands may insert or remove it.
    writable: &'a [bool],
    /// What a declared system may read and send beyond its rows; `None` elsewhere.
    reach: Option<&'a Reach>,
}

/// What the chunk callbacks of a declared system may read and send beyond their rows.
pub(crate) struct Reach {
    /// Only read while the query runs: no structural change happens then, and `readable` never
    /// holds a component the query writes, whose other rows may be written meanwhile.
    registry: *const Registry,
    /// By component id: declared read (query read terms, `reads`, `writes`), not written by the
    /// query.
    readable: Vec<bool>,
    /// By channel id: declared in `reads_events`, and in `sends`.
    reads_events: Vec<bool>,
    sends: Vec<bool>,
}

// SAFETY: `registry` is only read, while the system's query runs and nothing writes what it reads.
unsafe impl Send for Reach {}
unsafe impl Sync for Reach {}

impl Reach {
    fn new(registry: &Registry, desc: &SystemDesc) -> Reach {
        let written = declared_writes(desc);
        let query_reads = desc.query.terms.iter().filter_map(|t| match *t {
            Access::Read(id) => Some(id),
            _ => None,
        });
        let declared: Vec<ComponentId> = query_reads.chain(desc.reads.iter().copied()).collect();
        let readable = registry
            .components()
            .map(|(id, _)| {
                let query_writes =
                    desc.query.terms.iter().any(
                        |t| matches!(*t, Access::Write(w) | Access::WriteMarked(w) if w == id),
                    );
                (declared.contains(&id) || written.contains(&id)) && !query_writes
            })
            .collect();
        let channels = |ids: &[luna_ecs::ChannelId]| {
            (0..)
                .map_while(|i| registry.channel_desc(luna_ecs::ChannelId(i)).map(|_| i))
                .map(|i| ids.contains(&luna_ecs::ChannelId(i)))
                .collect()
        };
        Reach {
            registry,
            readable,
            reads_events: channels(&desc.reads_events),
            sends: channels(&desc.sends),
        }
    }

    /// The Registry, if `allowed` says the declaration covers the access.
    fn registry(&self, allowed: &[bool], id: u32, what: &str) -> Res<&Registry> {
        match allowed.get(id as usize) {
            // SAFETY: see `Reach::registry`.
            Some(true) => Ok(unsafe { &*self.registry }),
            Some(false) => err(
                LUNA_ERR_DENIED,
                format!("{what} {id} is not declared by the system, or its query writes it"),
            ),
            None => err(LUNA_ERR_NOT_FOUND, format!("{what} {id} is not registered")),
        }
    }
}

impl LunaCommands<'_> {
    fn check(&self, ids: &[u32]) -> Res {
        for &id in ids {
            match self.writable.get(id as usize) {
                Some(true) => {}
                Some(false) => {
                    return err(
                        LUNA_ERR_DENIED,
                        format!(
                            "component {id} is not writable here: the system does not declare it, \
                             or it is an output or managed component"
                        ),
                    );
                }
                None => {
                    return err(
                        LUNA_ERR_NOT_FOUND,
                        format!("component id {id} is not registered"),
                    );
                }
            }
        }
        Ok(())
    }

    fn reach(&self) -> Res<&Reach> {
        self.reach.map_or_else(
            || {
                err(
                    LUNA_ERR_DENIED,
                    "only systems registered with `luna_system_register` read and send beyond \
                     their rows",
                )
            },
            Ok,
        )
    }
}

/// A query created by `luna_query_create`; it remembers its last run for `changed` filters.
pub struct LunaQuery {
    state: QueryState,
    app: *const LunaApp,
}

/// Processes one chunk. A non-zero status stops further serial callbacks and is returned by the
/// query call; a system's faults its module. Parallel callbacks run on worker threads.
pub type LunaChunkFn = Option<
    unsafe extern "C" fn(
        user_data: *mut c_void,
        chunk: *const LunaChunk,
        commands: *mut LunaCommands,
    ) -> LunaStatus,
>;

pub(crate) type ChunkFn =
    unsafe extern "C" fn(*mut c_void, *const LunaChunk, *mut LunaCommands) -> LunaStatus;

fn slice<'a, T>(p: *const T, n: usize, what: &str) -> Res<&'a [T]> {
    if n == 0 {
        return Ok(&[]);
    }
    if p.is_null() {
        return err(LUNA_ERR_INVALID, format!("`{what}` is null"));
    }
    // SAFETY: the caller guarantees `n` readable values at `p`.
    Ok(unsafe { std::slice::from_raw_parts(p, n) })
}

fn ids(p: *const u32, n: usize, what: &str) -> Res<Vec<ComponentId>> {
    Ok(slice(p, n, what)?.iter().map(|&i| ComponentId(i)).collect())
}

fn query_desc(d: *const LunaQueryDesc) -> Res<QueryDesc> {
    let d = *non_null(d as *mut LunaQueryDesc, "desc")?;
    let terms = slice(d.terms, d.term_count, "terms")?
        .iter()
        .map(|t| match t.access {
            LUNA_ACCESS_ENTITY => Ok(Access::Entity),
            LUNA_ACCESS_READ => Ok(Access::Read(ComponentId(t.component))),
            LUNA_ACCESS_WRITE => Ok(Access::Write(ComponentId(t.component))),
            a => err(LUNA_ERR_INVALID, format!("unknown access {a}")),
        })
        .collect::<Res<_>>()?;
    Ok(QueryDesc {
        terms,
        with: ids(d.with, d.with_count, "with")?,
        without: ids(d.without, d.without_count, "without")?,
        changed: ids(d.changed, d.changed_count, "changed")?,
    })
}

fn entity(bits: u64) -> Res<Entity> {
    Entity::from_bits(bits).map_or_else(
        || err(LUNA_ERR_INVALID, format!("{bits} is not an entity id")),
        Ok,
    )
}

fn live(registry: &Registry, bits: u64) -> Res<Entity> {
    let e = entity(bits)?;
    if !registry.contains(e) {
        return err(LUNA_ERR_NOT_FOUND, format!("entity {bits} does not exist"));
    }
    Ok(e)
}

fn desc(registry: &Registry, id: u32) -> Res<&ComponentDesc> {
    registry.component_desc(ComponentId(id)).map_or_else(
        || {
            err(
                LUNA_ERR_NOT_FOUND,
                format!("component id {id} is not registered"),
            )
        },
        Ok,
    )
}

/// Why C may not write component `id`: managed components change only through the Registry's own
/// edits, outputs only through their owner (C owns the ones `luna_component_register` created).
pub(crate) fn write_denied(registry: &Registry, id: ComponentId) -> Option<String> {
    let d = registry.component_desc(id)?;
    let output = d.flags.contains(ComponentFlags::OUTPUT) && !created_by_c(registry, id);
    (output || d.flags.contains(ComponentFlags::MANAGED)).then(|| {
        format!(
            "`{}`, which is written by its owner only (an output or managed component)",
            d.name
        )
    })
}

fn check_write(registry: &Registry, id: ComponentId) -> Res {
    match write_denied(registry, id) {
        Some(why) => err(LUNA_ERR_DENIED, format!("C may not write {why}")),
        None => Ok(()),
    }
}

/// Per component id: whether chunk commands may write it, which for a declared system is what
/// it declares.
fn writable(registry: &Registry, declared: Option<&[ComponentId]>) -> Vec<bool> {
    registry
        .components()
        .map(|(id, _)| match declared {
            Some(d) => d.contains(&id),
            None => write_denied(registry, id).is_none(),
        })
        .collect()
}

fn sizes(registry: &Registry) -> Vec<u32> {
    registry.components().map(|(_, d)| d.size).collect()
}

/// Splits packed component bytes (back to back in `ids` order) into one slice per component.
fn split<'a>(sizes: &[u32], ids: &[u32], mut data: &'a [u8]) -> Res<Vec<(ComponentId, &'a [u8])>> {
    let mut parts = Vec::with_capacity(ids.len());
    for &id in ids {
        let Some(&size) = sizes.get(id as usize) else {
            return err(
                LUNA_ERR_NOT_FOUND,
                format!("component id {id} is not registered"),
            );
        };
        if data.len() < size as usize {
            return err(
                LUNA_ERR_INVALID,
                "`data` is shorter than the components' sizes",
            );
        }
        let (head, rest) = data.split_at(size as usize);
        parts.push((ComponentId(id), head));
        data = rest;
    }
    if !data.is_empty() {
        return err(
            LUNA_ERR_INVALID,
            "`data` is longer than the components' sizes",
        );
    }
    Ok(parts)
}

/// The components a declared system may write: its query's write terms and `writes`.
pub(crate) fn declared_writes(desc: &SystemDesc) -> Vec<ComponentId> {
    let terms = desc.query.terms.iter().filter_map(|t| match *t {
        Access::Write(id) | Access::WriteMarked(id) => Some(id),
        _ => None,
    });
    terms.chain(desc.writes.iter().copied()).collect()
}

/// Runs `cb` over every chunk the query matches, then applies the commands it recorded.
pub(crate) fn run_chunks(
    registry: &mut Registry,
    q: &mut QueryState,
    cb: ChunkFn,
    user: UserData,
    parallel: bool,
    declared: Option<&SystemDesc>,
) -> LunaStatus {
    let sizes = sizes(registry);
    let writable = writable(registry, declared.map(declared_writes).as_deref());
    let reach = declared.map(|d| Reach::new(registry, d));
    let status = AtomicI32::new(LUNA_OK);
    let call = |cmds: &mut Commands, c: RawChunk<'_>| {
        if status.load(Ordering::Relaxed) != LUNA_OK {
            return;
        }
        let chunk = LunaChunk {
            len: c.len,
            entities: c.entities.as_ptr() as *const u64,
            columns: c.columns.as_ptr(),
            column_count: c.columns.len(),
        };
        let mut lc = LunaCommands {
            cmds,
            sizes: &sizes,
            writable: &writable,
            reach: reach.as_ref(),
        };
        // SAFETY: chunk and commands outlive the call; the query validated the column access.
        let s = unsafe { cb(user.ptr(), &chunk, &mut lc) };
        if s != LUNA_OK {
            let _ = status.compare_exchange(LUNA_OK, s, Ordering::Relaxed, Ordering::Relaxed);
        }
    };
    if parallel {
        q.par_for_each_chunk_with_commands(registry, call);
    } else {
        let mut cmds = registry.commands();
        q.for_each_chunk_raw(registry, |c| call(&mut cmds, c));
        cmds.apply(registry);
    }
    status.into_inner()
}

/// Registers a component from a JSON descriptor `{name, size, align, fields: [{name, offset,
/// kind, count, hint}]}` (`kind`: u8, u16, u32, u64, i8, i16, i32, i64, f32, f64, bool, entity;
/// `count` defaults to 1; the optional `hint` is `{unit}`, `{values}`, `{flags}`, `{color}` or
/// `{symbol: true}`, `INVALID` when it does not fit the field). Registering the same name and
/// layout (hints included) again returns the existing id.
///
/// # Safety
/// `app` must be a live App; `json` must point to `len` bytes; `out_id` must be valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_component_register(
    app: *mut LunaApp,
    json: *const c_char,
    len: usize,
    out_id: *mut u32,
) -> LunaStatus {
    guard(|| {
        let app = self::app(app)?;
        let desc = reflect::parse_descriptor(&json_arg(json, len, "json")?)
            .or_else(|e| err(LUNA_ERR_INVALID, e.0))?;
        let new = app.registry.component_id_by_name(&desc.name).is_none();
        let id = in_open_module(app, |w| w.register_dynamic(desc))?;
        if new {
            note_created(app, id);
        }
        put(out_id, id.0, "out_id")
    })
}

/// Looks a component id up by name.
///
/// # Safety
/// `app` must be a live App; `name` must point to `len` bytes; `out_id` must be valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_component_id(
    app: *mut LunaApp,
    name: *const c_char,
    len: usize,
    out_id: *mut u32,
) -> LunaStatus {
    guard(|| {
        let app = self::app(app)?;
        let name = text(name, len, "name")?;
        match app.registry.component_id_by_name(name) {
            Some(id) => put(out_id, id.0, "out_id"),
            None => err(LUNA_ERR_NOT_FOUND, format!("no component named `{name}`")),
        }
    })
}

/// Writes a component's JSON descriptor to `out`.
///
/// # Safety
/// `app` must be a live App and `out` a valid pointer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_component_describe(
    app: *mut LunaApp,
    id: u32,
    out: *mut LunaBuf,
) -> LunaStatus {
    guard(|| {
        put_json(
            out,
            &reflect::describe(desc(&self::app(app)?.registry, id)?),
        )
    })
}

/// Spawns an entity with `count` components; `data` holds their bytes back to back in `ids`
/// order, each exactly the component's size.
///
/// # Safety
/// `app` must be a live App; `ids` must hold `count` ids and `data` `data_len` bytes;
/// `out_entity` must be valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_entity_spawn(
    app: *mut LunaApp,
    ids: *const u32,
    count: usize,
    data: *const u8,
    data_len: usize,
    out_entity: *mut u64,
) -> LunaStatus {
    guard(|| {
        let registry = &mut self::app(app)?.registry;
        let ids = slice(ids, count, "ids")?;
        let sizes = sizes(registry);
        let parts = split(&sizes, ids, bytes(data, data_len, "data")?)?;
        for (id, _) in &parts {
            check_write(registry, *id)?;
        }
        let out = non_null(out_entity, "out_entity")?;
        *out = registry.spawn_raw(&parts)?.to_bits();
        Ok(())
    })
}

/// Despawns an entity and all its components, with its children and their subtrees.
///
/// # Safety
/// `app` must be a live App.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_entity_despawn(app: *mut LunaApp, entity: u64) -> LunaStatus {
    guard(|| {
        let registry = &mut self::app(app)?.registry;
        registry.despawn(live(registry, entity)?);
        Ok(())
    })
}

/// Makes `child` (with its subtree) a child of `parent`, in front of `before` (another child of
/// `parent`), or last when `before` is 0. `LUNA_ERR_INVALID` if `parent` is `child` or below
/// it, or `before` is not a child of `parent`.
///
/// # Safety
/// `app` must be a live App.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_entity_attach(
    app: *mut LunaApp,
    child: u64,
    parent: u64,
    before: u64,
) -> LunaStatus {
    guard(|| {
        let registry = &mut self::app(app)?.registry;
        let before = match before {
            0 => None,
            b => Some(entity(b)?),
        };
        registry.attach(entity(child)?, entity(parent)?, before)?;
        Ok(())
    })
}

/// Takes `entity`, with its subtree, out of its parent. Does nothing to a root.
///
/// # Safety
/// `app` must be a live App.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_entity_detach(app: *mut LunaApp, entity: u64) -> LunaStatus {
    guard(|| {
        let registry = &mut self::app(app)?.registry;
        registry.detach(self::entity(entity)?)?;
        Ok(())
    })
}

/// Inserts or overwrites one component from `len` bytes (exactly its size).
///
/// # Safety
/// `app` must be a live App; `data` must point to `len` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_entity_insert(
    app: *mut LunaApp,
    entity: u64,
    component: u32,
    data: *const u8,
    len: usize,
) -> LunaStatus {
    guard(|| {
        let registry = &mut self::app(app)?.registry;
        let e = live(registry, entity)?;
        desc(registry, component)?;
        check_write(registry, ComponentId(component))?;
        registry.insert_raw(e, &[(ComponentId(component), bytes(data, len, "data")?)])?;
        Ok(())
    })
}

/// Removes one component. Fails with `LUNA_ERR_NOT_FOUND` if the entity does not have it.
///
/// # Safety
/// `app` must be a live App.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_entity_remove(
    app: *mut LunaApp,
    entity: u64,
    component: u32,
) -> LunaStatus {
    guard(|| {
        let registry = &mut self::app(app)?.registry;
        let e = live(registry, entity)?;
        desc(registry, component)?;
        check_write(registry, ComponentId(component))?;
        if !registry.remove_raw(e, ComponentId(component)) {
            return err(
                LUNA_ERR_NOT_FOUND,
                format!("entity {entity} has no component {component}"),
            );
        }
        Ok(())
    })
}

fn get_bytes(registry: &Registry, entity: u64, component: u32) -> Res<&[u8]> {
    let e = live(registry, entity)?;
    let size = desc(registry, component)?.size as usize;
    match registry.get_raw(e, ComponentId(component)) {
        // SAFETY: the column holds `size` bytes for this row.
        Some(p) => Ok(unsafe { std::slice::from_raw_parts(p, size) }),
        None => err(
            LUNA_ERR_NOT_FOUND,
            format!("entity {entity} has no component {component}"),
        ),
    }
}

/// Points `out_ptr` at the component's bytes (`out_len` is its size). The pointer stays valid
/// until the next structural change (spawn, despawn, insert, remove, update).
///
/// # Safety
/// `app` must be a live App; `out_ptr` and `out_len` must be valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_entity_get(
    app: *mut LunaApp,
    entity: u64,
    component: u32,
    out_ptr: *mut *const u8,
    out_len: *mut usize,
) -> LunaStatus {
    guard(|| {
        let b = get_bytes(&self::app(app)?.registry, entity, component)?;
        put(out_ptr, b.as_ptr(), "out_ptr")?;
        put(out_len, b.len(), "out_len")
    })
}

/// Writes a component as a JSON object of its fields to `out`.
///
/// # Safety
/// `app` must be a live App and `out` a valid pointer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_entity_get_json(
    app: *mut LunaApp,
    entity: u64,
    component: u32,
    out: *mut LunaBuf,
) -> LunaStatus {
    guard(|| {
        let registry = &self::app(app)?.registry;
        let b = get_bytes(registry, entity, component)?;
        let v = reflect::read(registry, desc(registry, component)?, b)
            .or_else(|e| err(LUNA_ERR_FAILED, e.0))?;
        put_json(out, &v)
    })
}

/// Sets the fields given in a JSON object; other fields keep their value. Inserts the component
/// (other fields zero) if the entity does not have it.
///
/// # Safety
/// `app` must be a live App; `json` must point to `len` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_entity_set_json(
    app: *mut LunaApp,
    entity: u64,
    component: u32,
    json: *const c_char,
    len: usize,
) -> LunaStatus {
    guard(|| {
        let registry = &mut self::app(app)?.registry;
        let value = json_arg(json, len, "json")?;
        let e = live(registry, entity)?;
        let d = desc(registry, component)?.clone();
        check_write(registry, ComponentId(component))?;
        let mut b = match get_bytes(registry, entity, component) {
            Ok(b) => b.to_vec(),
            Err(_) => vec![0; d.size as usize],
        };
        reflect::write(registry, &d, &value, &mut b).or_else(|e| err(LUNA_ERR_INVALID, e.0))?;
        registry.insert_raw(e, &[(ComponentId(component), &b)])?;
        Ok(())
    })
}

/// Creates a query over the App's Registry.
///
/// # Safety
/// `app` must be a live App; `desc` must be valid with arrays of the given counts; `out` valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_query_create(
    app: *mut LunaApp,
    desc: *const LunaQueryDesc,
    out: *mut *mut LunaQuery,
) -> LunaStatus {
    guard(|| {
        let a = self::app(app)?;
        let state = a.registry.query_dynamic(query_desc(desc)?)?;
        let out = non_null(out, "out")?;
        *out = Box::into_raw(Box::new(LunaQuery { state, app }));
        Ok(())
    })
}

/// Destroys a query. Null is ignored.
///
/// # Safety
/// `query` must be null or come from `luna_query_create` and not be destroyed yet.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_query_destroy(query: *mut LunaQuery) -> LunaStatus {
    guard(|| {
        if !query.is_null() {
            // SAFETY: created by `luna_query_create`.
            drop(unsafe { Box::from_raw(query) });
        }
        Ok(())
    })
}

fn for_each(
    app: *mut LunaApp,
    query: *mut LunaQuery,
    cb: LunaChunkFn,
    user: *mut c_void,
    parallel: bool,
) -> Res {
    let a = self::app(app)?;
    let q = non_null(query, "query")?;
    if !std::ptr::eq(q.app, app) {
        return err(LUNA_ERR_INVALID, "the query belongs to another App");
    }
    let Some(cb) = cb else {
        return err(LUNA_ERR_INVALID, "`callback` is null");
    };
    match run_chunks(
        &mut a.registry,
        &mut q.state,
        cb,
        UserData(user),
        parallel,
        None,
    ) {
        LUNA_OK => Ok(()),
        s => err(s, format!("chunk callback returned status {s}")),
    }
}

/// Calls `callback` for each matching chunk on this thread, then applies the recorded commands.
///
/// # Safety
/// `app` must be the live App the query was created from; `callback` must be callable with
/// `user_data`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_query_for_each_chunk(
    app: *mut LunaApp,
    query: *mut LunaQuery,
    callback: LunaChunkFn,
    user_data: *mut c_void,
) -> LunaStatus {
    guard(|| for_each(app, query, callback, user_data, false))
}

/// Calls `callback` for disjoint chunks concurrently on worker threads, then applies each
/// chunk's commands in row order.
///
/// # Safety
/// As for `luna_query_for_each_chunk`; `callback` must also be safe to call concurrently.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_query_par_for_each_chunk(
    app: *mut LunaApp,
    query: *mut LunaQuery,
    callback: LunaChunkFn,
    user_data: *mut c_void,
) -> LunaStatus {
    guard(|| for_each(app, query, callback, user_data, true))
}

/// Deprecated: use `luna_system_register`, which declares what the system touches.
///
/// Adds an exclusive system to the open C module: each update it runs `callback` over the
/// chunks `desc` matches (on worker threads if `parallel` and there are enough rows), then
/// applies the recorded commands. `stage` is a `LUNA_STAGE_*` constant. A non-zero callback
/// status faults the module. Writes an id for `luna_system_remove` to `out_id`.
///
/// # Safety
/// `app` must be a live App; `name` must point to `name_len` bytes; `desc` must be valid;
/// `callback` must stay callable with `user_data` while the system exists; `out_id` valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_system_add(
    app: *mut LunaApp,
    name: *const c_char,
    name_len: usize,
    stage: u32,
    desc: *const LunaQueryDesc,
    callback: LunaChunkFn,
    user_data: *mut c_void,
    parallel: bool,
    out_id: *mut u64,
) -> LunaStatus {
    guard(|| {
        let app = self::app(app)?;
        let stage = match stage {
            LUNA_STAGE_STARTUP => Stage::Startup,
            LUNA_STAGE_FIRST => Stage::First,
            LUNA_STAGE_PRE_UPDATE => Stage::PreUpdate,
            LUNA_STAGE_UPDATE => Stage::Update,
            LUNA_STAGE_POST_UPDATE => Stage::PostUpdate,
            LUNA_STAGE_RENDER => Stage::Render,
            LUNA_STAGE_LAST => Stage::Last,
            LUNA_STAGE_FIXED => Stage::Fixed,
            s => return err(LUNA_ERR_INVALID, format!("unknown stage {s}")),
        };
        let desc = query_desc(desc)?;
        app.registry.query_dynamic(desc.clone())?;
        let Some(cb) = callback else {
            return err(LUNA_ERR_INVALID, "`callback` is null");
        };
        let out = non_null(out_id, "out_id")?;
        let id = next_system_id(app);
        let desc = SystemDesc {
            query: desc,
            parallel,
            exclusive: true,
            ..SystemDesc::new(text(name, name_len, "name")?, stage)
        };
        add_registration(
            app,
            Reg::System(SystemReg {
                id,
                desc,
                cb,
                user: UserData(user_data),
                live: None,
            }),
        )?;
        *out = id;
        Ok(())
    })
}

/// Adds a declared system to the open C module. `desc` is the declaration as JSON, the same as
/// hot modules register: `{name, stage, labels, before, after, terms: [{access: "entity" |
/// "read" | "write" | "write_marked", component}], with, without, changed, reads, writes,
/// blob_reads, blob_writes, sends, reads_events, parallel}`, every key but `name` optional
/// (`stage` is a stage name such as `update` or `fixed`, by default `update`); components,
/// blobs and channels (by record name) are named. Each update it runs `callback` over the chunks
/// the query matches; their commands may write only the declared components. A non-zero
/// callback status faults the module. Writes an id for `luna_system_remove` to `out_id`.
///
/// # Safety
/// `app` must be a live App; `desc` must point to `desc_len` bytes; `callback` must stay
/// callable with `user_data` while the system exists (from worker threads if `parallel`);
/// `out_id` valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_system_register(
    app: *mut LunaApp,
    desc: *const c_char,
    desc_len: usize,
    callback: LunaChunkFn,
    user_data: *mut c_void,
    out_id: *mut u64,
) -> LunaStatus {
    guard(|| {
        let app = self::app(app)?;
        let json = json_arg(desc, desc_len, "desc")?;
        let desc = luna_app::parse_system(&mut app.registry, &json)
            .or_else(|e| err(LUNA_ERR_INVALID, e))?;
        for id in declared_writes(&desc) {
            if let Some(why) = write_denied(&app.registry, id) {
                return err(
                    LUNA_ERR_DENIED,
                    format!("system `{}` writes {why}", desc.name),
                );
            }
        }
        let Some(cb) = callback else {
            return err(LUNA_ERR_INVALID, "`callback` is null");
        };
        let out = non_null(out_id, "out_id")?;
        let id = next_system_id(app);
        let reg = SystemReg {
            id,
            desc,
            cb,
            user: UserData(user_data),
            live: None,
        };
        add_registration(app, Reg::System(reg))?;
        *out = id;
        Ok(())
    })
}

/// Removes a system added with `luna_system_add`.
///
/// # Safety
/// `app` must be a live App.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_system_remove(app: *mut LunaApp, id: u64) -> LunaStatus {
    guard(|| remove_system(self::app(app)?, id))
}

/// Records spawning an entity with `count` components (bytes back to back in `ids` order, as in
/// `luna_entity_spawn`). The id written to `out_entity` can be used by other commands right away.
/// In a parallel system it is provisional: valid in this chunk's commands, including entity
/// fields of the components they insert, and replaced by the real id when they are applied.
///
/// # Safety
/// `commands` must be the pointer passed to the running chunk callback; `ids` must hold `count`
/// ids and `data` `data_len` bytes; `out_entity` may be null.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_commands_spawn(
    commands: *mut LunaCommands,
    ids: *const u32,
    count: usize,
    data: *const u8,
    data_len: usize,
    out_entity: *mut u64,
) -> LunaStatus {
    guard(|| {
        let c = non_null(commands, "commands")?;
        let ids = slice(ids, count, "ids")?;
        let parts = split(c.sizes, ids, bytes(data, data_len, "data")?)?;
        c.check(ids)?;
        let e = c.cmds.spawn_empty();
        c.cmds.insert_raw(e, &parts);
        if let Some(out) = unsafe { out_entity.as_mut() } {
            *out = e.to_bits();
        }
        Ok(())
    })
}

/// Records despawning an entity. Entities that are gone when commands apply are skipped.
///
/// # Safety
/// `commands` must be the pointer passed to the running chunk callback.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_commands_despawn(
    commands: *mut LunaCommands,
    entity: u64,
) -> LunaStatus {
    guard(|| {
        let e = self::entity(entity)?;
        non_null(commands, "commands")?.cmds.despawn(e);
        Ok(())
    })
}

/// Records inserting or overwriting one component from `len` bytes (exactly its size).
///
/// # Safety
/// `commands` must be the pointer passed to the running chunk callback; `data` must point to
/// `len` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_commands_insert(
    commands: *mut LunaCommands,
    entity: u64,
    component: u32,
    data: *const u8,
    len: usize,
) -> LunaStatus {
    guard(|| {
        let e = self::entity(entity)?;
        let c = non_null(commands, "commands")?;
        let parts = split(c.sizes, &[component], bytes(data, len, "data")?)?;
        c.check(&[component])?;
        c.cmds.insert_raw(e, &parts);
        Ok(())
    })
}

/// Records removing one component.
///
/// # Safety
/// `commands` must be the pointer passed to the running chunk callback.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_commands_remove(
    commands: *mut LunaCommands,
    entity: u64,
    component: u32,
) -> LunaStatus {
    guard(|| {
        let e = self::entity(entity)?;
        let c = non_null(commands, "commands")?;
        c.check(&[component])?;
        c.cmds.remove_raw(e, ComponentId(component));
        Ok(())
    })
}

/// Points `out_ptr` at a component of any entity (`out_len` is its size), from the chunk callback
/// of a system registered with `luna_system_register` that declares reading it (a read term,
/// `reads` or `writes`) and whose query does not write it. The pointer stays valid during the
/// callback. `LUNA_ERR_DENIED` for other components, `LUNA_ERR_NOT_FOUND` if the entity lacks it.
///
/// # Safety
/// `commands` must be the pointer passed to the running chunk callback; `out_ptr` and `out_len`
/// must be valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_commands_get(
    commands: *mut LunaCommands,
    entity: u64,
    component: u32,
    out_ptr: *mut *const u8,
    out_len: *mut usize,
) -> LunaStatus {
    guard(|| {
        let reach = non_null(commands, "commands")?.reach()?;
        let registry = reach.registry(&reach.readable, component, "component")?;
        let b = get_bytes(registry, entity, component)?;
        put(out_len, b.len(), "out_len")?;
        put(out_ptr, b.as_ptr(), "out_ptr")
    })
}

/// As `luna_events_read2`, from the chunk callback of a system registered with
/// `luna_system_register` that declares the channel in `reads_events`; `LUNA_ERR_DENIED` for
/// other channels.
///
/// # Safety
/// `commands` must be the pointer passed to the running chunk callback; `cursor`, `out` and
/// `out_count` must be valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_commands_read_events(
    commands: *mut LunaCommands,
    channel: u32,
    cursor: *mut u64,
    out: *mut LunaBuf,
    out_count: *mut usize,
) -> LunaStatus {
    guard(|| {
        let reach = non_null(commands, "commands")?.reach()?;
        let registry = reach.registry(&reach.reads_events, channel, "event channel")?;
        crate::events::read2(registry, channel, cursor, out, out_count)
    })
}

/// Records sending an event (as `luna_events_send`), from the chunk callback of a system
/// registered with `luna_system_register` that declares the channel in `sends`; events sent
/// by a chunk land in row order when the commands apply. `LUNA_ERR_DENIED` for other channels.
///
/// # Safety
/// `commands` must be the pointer passed to the running chunk callback; `record` and `payload`
/// must point to their lengths in bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_commands_send_event(
    commands: *mut LunaCommands,
    channel: u32,
    record: *const u8,
    record_len: usize,
    payload: *const u8,
    payload_len: usize,
) -> LunaStatus {
    guard(|| {
        let c = non_null(commands, "commands")?;
        let reach = c.reach()?;
        let desc = crate::events::channel(
            reach.registry(&reach.sends, channel, "event channel")?,
            channel,
        )?;
        let record = bytes(record, record_len, "record")?;
        let payload = bytes(payload, payload_len, "payload")?;
        if record.len() != desc.record.size as usize || payload.len() > desc.payload_bytes as usize
        {
            return err(
                LUNA_ERR_INVALID,
                format!(
                    "channel {channel} takes {}-byte records and payloads up to {} bytes",
                    desc.record.size, desc.payload_bytes
                ),
            );
        }
        c.cmds
            .send_event(luna_ecs::ChannelId(channel), record, payload);
        Ok(())
    })
}
