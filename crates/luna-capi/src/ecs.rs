//! Components, entities, queries, deferred commands and C systems.

use std::ffi::{c_char, c_void};
use std::sync::atomic::{AtomicI32, Ordering};

use luna_app::reflect;
use luna_ecs::{
    Access, Commands, ComponentDesc, ComponentId, Entity, FieldDesc, QueryDesc, QueryState,
    RawChunk, ScalarKind, Stage, World,
};
use serde_json::Value;

use crate::module::{Reg, SystemReg, UserData, add_registration, next_system_id, remove_system};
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
}

/// A query created by `luna_query_create`; it remembers its last run for `changed` filters.
pub struct LunaQuery {
    state: QueryState,
    app: *const LunaApp,
}

/// Processes one chunk. A non-zero status stops further serial callbacks and is returned by the
/// query call (system statuses are dropped). Parallel callbacks run on worker threads.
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
        return err(LUNA_ERR_NULL, format!("`{what}` is null"));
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

fn live(world: &World, bits: u64) -> Res<Entity> {
    let e = entity(bits)?;
    if !world.contains(e) {
        return err(LUNA_ERR_NOT_FOUND, format!("entity {bits} does not exist"));
    }
    Ok(e)
}

fn desc(world: &World, id: u32) -> Res<&ComponentDesc> {
    world.component_desc(ComponentId(id)).map_or_else(
        || {
            err(
                LUNA_ERR_NOT_FOUND,
                format!("component id {id} is not registered"),
            )
        },
        Ok,
    )
}

fn sizes(world: &World) -> Vec<u32> {
    world.components().map(|(_, d)| d.size).collect()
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

fn component_desc_from_json(v: &Value) -> Res<ComponentDesc> {
    fn bad<T>(m: String) -> Res<T> {
        err(LUNA_ERR_INVALID, format!("component descriptor: {m}"))
    }
    let u32_of = |v: &Value, k: &str| {
        v.get(k)
            .and_then(Value::as_u64)
            .and_then(|n| u32::try_from(n).ok())
    };
    let Some(name) = v.get("name").and_then(Value::as_str) else {
        return bad("`name` must be a string".into());
    };
    let (Some(size), Some(align)) = (u32_of(v, "size"), u32_of(v, "align")) else {
        return bad("`size` and `align` must be integers".into());
    };
    let mut fields = Vec::new();
    for f in v
        .get("fields")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let fname = f.get("name").and_then(Value::as_str).unwrap_or_default();
        let kind = f.get("kind").and_then(Value::as_str).unwrap_or_default();
        let Some(kind) = KINDS
            .iter()
            .copied()
            .find(|k| reflect::kind_name(*k) == kind)
        else {
            return bad(format!("field `{fname}` has unknown kind `{kind}`"));
        };
        let Some(offset) = u32_of(f, "offset") else {
            return bad(format!("field `{fname}` needs an integer `offset`"));
        };
        fields.push(FieldDesc {
            name: fname.to_string(),
            offset,
            kind,
            count: if f.get("count").is_some() {
                u32_of(f, "count")
                    .map_or_else(|| bad(format!("field `{fname}` has a bad `count`")), Ok)?
            } else {
                1
            },
        });
    }
    Ok(ComponentDesc {
        name: name.to_string(),
        size,
        align,
        fields,
    })
}

const KINDS: [ScalarKind; 12] = {
    use ScalarKind::*;
    [U8, U16, U32, U64, I8, I16, I32, I64, F32, F64, Bool, Entity]
};

/// Runs `cb` over every chunk the query matches, then applies the commands it recorded.
pub(crate) fn run_chunks(
    world: &mut World,
    q: &mut QueryState,
    cb: ChunkFn,
    user: UserData,
    parallel: bool,
) -> LunaStatus {
    let sizes = sizes(world);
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
        };
        // SAFETY: chunk and commands outlive the call; the query validated the column access.
        let s = unsafe { cb(user.ptr(), &chunk, &mut lc) };
        if s != LUNA_OK {
            let _ = status.compare_exchange(LUNA_OK, s, Ordering::Relaxed, Ordering::Relaxed);
        }
    };
    if parallel {
        q.par_for_each_chunk_with_commands(world, call);
    } else {
        let mut cmds = world.commands();
        q.for_each_chunk_raw(world, |c| call(&mut cmds, c));
        cmds.apply(world);
    }
    status.into_inner()
}

pub(crate) fn system_fn(
    mut q: QueryState,
    cb: ChunkFn,
    user: UserData,
    parallel: bool,
) -> impl FnMut(&mut World) + Send + 'static {
    move |world| {
        run_chunks(world, &mut q, cb, user, parallel);
    }
}

/// Registers a component from a JSON descriptor `{name, size, align, fields: [{name, offset,
/// kind, count}]}` (`kind`: u8, u16, u32, u64, i8, i16, i32, i64, f32, f64, bool, entity; `count`
/// defaults to 1). Registering the same name and layout again returns the existing id.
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
        let desc = component_desc_from_json(&json_arg(json, len, "json")?)?;
        let id = app.world.register_dynamic(desc)?;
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
        match app.world.component_id_by_name(name) {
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
    guard(|| put_json(out, &reflect::describe(desc(&self::app(app)?.world, id)?)))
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
        let world = &mut self::app(app)?.world;
        let ids = slice(ids, count, "ids")?;
        let sizes = sizes(world);
        let parts = split(&sizes, ids, bytes(data, data_len, "data")?)?;
        let out = non_null(out_entity, "out_entity")?;
        *out = world.spawn_raw(&parts)?.to_bits();
        Ok(())
    })
}

/// Despawns an entity and all its components.
///
/// # Safety
/// `app` must be a live App.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn luna_entity_despawn(app: *mut LunaApp, entity: u64) -> LunaStatus {
    guard(|| {
        let world = &mut self::app(app)?.world;
        world.despawn(live(world, entity)?);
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
        let world = &mut self::app(app)?.world;
        let e = live(world, entity)?;
        desc(world, component)?;
        world.insert_raw(e, &[(ComponentId(component), bytes(data, len, "data")?)])?;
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
        let world = &mut self::app(app)?.world;
        let e = live(world, entity)?;
        if !world.remove_raw(e, ComponentId(component)) {
            return err(
                LUNA_ERR_NOT_FOUND,
                format!("entity {entity} has no component {component}"),
            );
        }
        Ok(())
    })
}

fn get_bytes(world: &World, entity: u64, component: u32) -> Res<&[u8]> {
    let e = live(world, entity)?;
    let size = desc(world, component)?.size as usize;
    match world.get_raw(e, ComponentId(component)) {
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
        let b = get_bytes(&self::app(app)?.world, entity, component)?;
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
        let world = &self::app(app)?.world;
        let b = get_bytes(world, entity, component)?;
        let v = reflect::read(desc(world, component)?, b).or_else(|e| err(LUNA_ERR_FAILED, e.0))?;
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
        let world = &mut self::app(app)?.world;
        let value = json_arg(json, len, "json")?;
        let e = live(world, entity)?;
        let d = desc(world, component)?;
        let mut b = match get_bytes(world, entity, component) {
            Ok(b) => b.to_vec(),
            Err(_) => vec![0; d.size as usize],
        };
        reflect::write(d, &value, &mut b).or_else(|e| err(LUNA_ERR_INVALID, e.0))?;
        world.insert_raw(e, &[(ComponentId(component), &b)])?;
        Ok(())
    })
}

/// Creates a query over the App's World.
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
        let state = a.world.query_dynamic(query_desc(desc)?)?;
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
        return err(LUNA_ERR_NULL, "`callback` is null");
    };
    match run_chunks(&mut a.world, &mut q.state, cb, UserData(user), parallel) {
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

/// Adds a system to the open C module: each update it runs `callback` over the chunks `desc`
/// matches (on worker threads if `parallel`), then applies the recorded commands. `stage` is a
/// `LUNA_STAGE_*` constant. Writes an id for `luna_system_remove` to `out_id`.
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
            s => return err(LUNA_ERR_INVALID, format!("unknown stage {s}")),
        };
        let desc = query_desc(desc)?;
        app.world.query_dynamic(desc.clone())?;
        let Some(cb) = callback else {
            return err(LUNA_ERR_NULL, "`callback` is null");
        };
        let out = non_null(out_id, "out_id")?;
        let id = next_system_id(app);
        add_registration(
            app,
            Reg::System(SystemReg {
                id,
                name: text(name, name_len, "name")?.to_string(),
                stage,
                desc,
                cb,
                user: UserData(user_data),
                parallel,
                live: None,
            }),
        )?;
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
        let parts = owned(split(
            c.sizes,
            slice(ids, count, "ids")?,
            bytes(data, data_len, "data")?,
        )?);
        let e = c.cmds.spawn_empty();
        c.cmds.push(move |w| insert_owned(w, e, &parts));
        if let Some(out) = unsafe { out_entity.as_mut() } {
            *out = e.to_bits();
        }
        Ok(())
    })
}

fn owned(parts: Vec<(ComponentId, &[u8])>) -> Vec<(ComponentId, Vec<u8>)> {
    parts.into_iter().map(|(id, b)| (id, b.to_vec())).collect()
}

fn insert_owned(w: &mut World, e: Entity, parts: &[(ComponentId, Vec<u8>)]) {
    let parts: Vec<(ComponentId, &[u8])> = parts.iter().map(|(id, b)| (*id, &b[..])).collect();
    // Sizes were checked when the command was recorded; a dead entity is skipped.
    let _ = w.insert_raw(e, &parts);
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
        let parts = owned(split(c.sizes, &[component], bytes(data, len, "data")?)?);
        c.cmds.push(move |w| insert_owned(w, e, &parts));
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
        non_null(commands, "commands")?.cmds.push(move |w| {
            w.remove_raw(e, ComponentId(component));
        });
        Ok(())
    })
}
