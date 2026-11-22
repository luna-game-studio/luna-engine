use std::any::TypeId;
use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};
use std::sync::{Arc, Mutex};

use crate::entity::{Allocator, Entities, Location};
use crate::event::Channel;
use crate::hierarchy::{DISABLED, Disabled, HIERARCHY, Hierarchy, PREFAB, Prefab};
use crate::schedule::{Guard, Need};
use crate::symbol::Symbols;
use crate::table::Table;
use crate::{
    ChannelDesc, ChannelId, Commands, Component, ComponentDesc, ComponentFlags, ComponentId,
    EcsError, Entity, Event, EventCursor, Missed,
};

/// The keys entity files give meaning to besides components: no blob's name may end in one.
pub const STRUCTURAL_KEYS: [&str; 10] = [
    "id", "name", "parent", "from", "use", "without", "removed", "when", "importer", "preset",
];

static NEXT_REGISTRY_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

pub struct Registry {
    pub(crate) entities: Entities,
    pub(crate) components: Vec<ComponentDesc>,
    pub(crate) layout_revision: u64,
    pub(crate) restore_revision: u64,
    by_name: HashMap<String, ComponentId>,
    by_type: HashMap<TypeId, ComponentId, BuildHasherDefault<TypeIdHasher>>,
    pub(crate) tables: Vec<Table>,
    table_by_ids: HashMap<Box<[ComponentId]>, u32>,
    /// Unique among the Registries of the process.
    id: u64,
    /// Ticks taken since the Registry was made; rows store the low 32 bits.
    ticks: u64,
    /// Inside a run every write takes the run's tick; outside, each write takes its own.
    in_run: bool,
    /// Per component id: the log of entities that changed it, while someone tracks it.
    change_logs: Vec<Option<ChangeLog>>,
    pub(crate) blob_names: Vec<String>,
    blob_by_name: HashMap<String, BlobId>,
    /// The blobs each entity holds; entities without blobs have no entry.
    pub(crate) blobs: crate::EntityMap<Vec<HeldBlob>>,
    /// Per blob id: the log of entities that changed it, while someone tracks it.
    blob_logs: Vec<Option<ChangeLog>>,
    pub(crate) channels: Vec<Channel>,
    pub(crate) event_tails_at_restore: Vec<u64>,
    pub(crate) symbols: Symbols,
    channel_by_name: HashMap<String, ChannelId>,
    /// Reused by `insert` and table lookups; empty between calls.
    scratch: InsertBuf,
    /// Fixed step and `resimulating` flag stamped on events sent now.
    event_header: (u64, bool),
    blocked_event_channel: Option<ChannelId>,
    /// The running system's declared access, in debug builds.
    pub(crate) guard: Option<Box<Guard>>,
    /// An applied command buffer kept for its capacity, handed out by `commands` again.
    spare_commands: Mutex<Option<Commands>>,
}

/// Buffers `insert` reuses for a bundle's ids and value pointers.
#[derive(Default)]
struct InsertBuf {
    ids: Vec<ComponentId>,
    ptrs: Vec<*const u8>,
    set: Vec<ComponentId>,
}

// SAFETY: the pointers are only held during one `insert` call, which borrows the Registry mutably.
unsafe impl Send for InsertBuf {}
unsafe impl Sync for InsertBuf {}

/// Hashes a `TypeId` by keeping its bits: they are a hash already, and SipHash would double the
/// cost of every typed insert, remove and get.
#[derive(Default)]
struct TypeIdHasher(u64);

impl Hasher for TypeIdHasher {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = (self.0.rotate_left(5) ^ b as u64).wrapping_mul(0x517c_c1b7_2722_0a95);
        }
    }
    fn write_u64(&mut self, n: u64) {
        self.0 ^= n;
    }
}

type HeldBlob = (BlobId, Box<[u8]>);

/// Index of a registered blob name in one Registry.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct BlobId(pub u32);

/// What happened to a component or blob of an entity, as recorded in its change log.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChangeKind {
    /// Added to the entity (spawn or insert of a component it did not have, first blob set).
    Inserted,
    /// Overwritten or written in place.
    Written,
    /// Removed from a live entity.
    Removed,
    /// Its entity was despawned.
    Despawned,
}

/// Row ticks older than this many ticks are clamped to it, so comparisons stay right.
pub(crate) const MAX_TICK_AGE: u32 = 1 << 30;
/// How often old row ticks are clamped.
const CLAMP_EVERY: u64 = 1 << 20;

/// Entities whose component was inserted, written or removed, oldest first.
struct ChangeLog {
    /// Position of `entities[0]` in the whole log since tracking started.
    start: u64,
    entities: Vec<Entity>,
    /// The kind of each entry of `entities`.
    kinds: Vec<ChangeKind>,
    /// Length at which the oldest entries are dropped.
    limit: usize,
}

/// Smallest log length that triggers a trim.
const MIN_LOG_LIMIT: usize = 4096;

/// Where a reader stopped in one component's or blob's change log; see
/// [`Registry::track_changes`] and [`Registry::track_blob_changes`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChangeCursor {
    log: LogKey,
    next: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LogKey {
    Component(ComponentId),
    Blob(BlobId),
}

impl ChangeLog {
    fn new() -> Self {
        ChangeLog {
            start: 0,
            entities: Vec::new(),
            kinds: Vec::new(),
            limit: MIN_LOG_LIMIT,
        }
    }

    fn end(&self) -> u64 {
        self.start + self.entities.len() as u64
    }

    /// Appends `e`, dropping the older half of the log once it outgrows its limit.
    fn push(&mut self, e: Entity, kind: ChangeKind, entity_count: impl FnOnce() -> usize) {
        self.entities.push(e);
        self.kinds.push(kind);
        if self.entities.len() <= self.limit {
            return;
        }
        self.limit = MIN_LOG_LIMIT.max(4 * entity_count());
        if self.entities.len() > self.limit {
            let dropped = self.entities.len() - self.limit / 2;
            self.entities.drain(..dropped);
            self.kinds.drain(..dropped);
            self.start += dropped as u64;
        }
    }
}

/// Tracks `i` in `logs` (keeping an existing log) and returns the log's end.
fn track(logs: &mut Vec<Option<ChangeLog>>, i: usize) -> u64 {
    if logs.len() <= i {
        logs.resize_with(i + 1, || None);
    }
    logs[i].get_or_insert_with(ChangeLog::new).end()
}

impl Default for Registry {
    fn default() -> Self {
        Self::new()
    }
}

/// A set of components inserted together, implemented for tuples of [`Component`]s.
pub trait Bundle: Send + 'static {
    fn component_ids(registry: &mut Registry, out: &mut Vec<ComponentId>);
    /// Pointers to each component's value, in `component_ids` order.
    fn ptrs(&self, out: &mut Vec<*const u8>);
}

macro_rules! impl_bundle {
    ($($t:ident $i:tt),*) => {
        impl<$($t: Component),*> Bundle for ($($t,)*) {
            fn component_ids(registry: &mut Registry, out: &mut Vec<ComponentId>) {
                $(out.push(registry.register::<$t>());)*
            }
            fn ptrs(&self, out: &mut Vec<*const u8>) {
                $(out.push(&self.$i as *const $t as *const u8);)*
            }
        }
    };
}
impl_bundle!(A 0);
impl_bundle!(A 0, B 1);
impl_bundle!(A 0, B 1, C 2);
impl_bundle!(A 0, B 1, C 2, D 3);
impl_bundle!(A 0, B 1, C 2, D 3, E 4);
impl_bundle!(A 0, B 1, C 2, D 3, E 4, F 5);
impl_bundle!(A 0, B 1, C 2, D 3, E 4, F 5, G 6);
impl_bundle!(A 0, B 1, C 2, D 3, E 4, F 5, G 6, H 7);

impl Registry {
    pub fn new() -> Self {
        let mut w = Registry {
            entities: Entities::default(),
            components: Vec::new(),
            layout_revision: 0,
            restore_revision: 0,
            by_name: HashMap::new(),
            by_type: HashMap::default(),
            tables: Vec::new(),
            table_by_ids: HashMap::new(),
            id: NEXT_REGISTRY_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            ticks: 0,
            in_run: false,
            change_logs: Vec::new(),
            blob_names: Vec::new(),
            blob_by_name: HashMap::new(),
            blobs: Default::default(),
            blob_logs: Vec::new(),
            channels: Vec::new(),
            event_tails_at_restore: Vec::new(),
            symbols: Symbols::default(),
            channel_by_name: HashMap::new(),
            scratch: InsertBuf::default(),
            event_header: (0, false),
            blocked_event_channel: None,
            guard: None,
            spare_commands: Mutex::new(None),
        };
        w.table_for(&[]); // table 0 holds entities without components
        let ids = [
            w.register::<Hierarchy>(),
            w.register::<Prefab>(),
            w.register::<Disabled>(),
        ];
        debug_assert_eq!(ids, [HIERARCHY, PREFAB, DISABLED]);
        // Symbol 0 names nothing, as entity 0 does: a zeroed symbol field reads as no name.
        w.intern("");
        w
    }

    // ---- ticks ----

    pub fn change_tick(&self) -> u32 {
        self.ticks as u32
    }

    /// Ticks taken since the Registry was made; never wraps.
    pub(crate) fn ticks(&self) -> u64 {
        self.ticks
    }

    /// Advances and returns the registry change tick.
    pub fn next_tick(&mut self) -> u32 {
        self.ticks += 1;
        if self.ticks.is_multiple_of(CLAMP_EVERY) {
            self.clamp_ticks();
        }
        self.ticks as u32
    }

    /// Advances the change tick by `n`, as `n` calls of [`Registry::next_tick`] would.
    pub fn advance_ticks(&mut self, mut n: u64) {
        while n > 0 {
            let step = n.min(CLAMP_EVERY - self.ticks % CLAMP_EVERY);
            self.ticks += step;
            n -= step;
            if self.ticks.is_multiple_of(CLAMP_EVERY) {
                self.clamp_ticks();
            }
        }
    }

    /// Starts a run (a system, a capability invocation, a batch of host calls): advances the
    /// tick once, and every write until [`Registry::end_run`] takes that tick.
    pub fn begin_run(&mut self) -> u32 {
        self.in_run = true;
        self.next_tick()
    }

    /// Ends the run; each write after it takes a tick of its own.
    pub fn end_run(&mut self) {
        self.in_run = false;
    }

    pub fn in_run(&self) -> bool {
        self.in_run
    }

    /// The tick a write takes now: the run's, or a fresh one outside a run.
    pub(crate) fn write_tick(&mut self) -> u32 {
        if self.in_run {
            self.ticks as u32
        } else {
            self.next_tick()
        }
    }

    /// Runs `f` as one run unless a run is going on already, so all its writes share a tick.
    pub(crate) fn one_tick<R>(&mut self, f: impl FnOnce(&mut Registry) -> R) -> R {
        if self.in_run {
            return f(self);
        }
        self.begin_run();
        let r = f(self);
        self.end_run();
        r
    }

    /// Records an access the running system did not declare (debug builds only).
    #[inline]
    pub(crate) fn check(&self, need: Need) {
        if cfg!(debug_assertions)
            && let Some(g) = &self.guard
        {
            g.check(self, need);
        }
    }

    /// Sets the fixed step and `resimulating` flag that events sent from now on carry.
    pub(crate) fn set_event_header(&mut self, step: u64, resimulating: bool) {
        self.event_header = (step, resimulating);
    }

    /// Moves row ticks older than `MAX_TICK_AGE` up to that age, so they never look newer
    /// than a reader's last run after the 32-bit tick wraps.
    fn clamp_ticks(&mut self) {
        let now = self.ticks as u32;
        for table in &mut self.tables {
            for col in &mut table.columns {
                for t in &mut col.ticks {
                    if now.wrapping_sub(*t) > MAX_TICK_AGE {
                        *t = now.wrapping_sub(MAX_TICK_AGE);
                    }
                }
            }
        }
    }

    // ---- components ----

    /// Changes when a component or channel layout is registered or migrated.
    pub fn layout_revision(&self) -> u64 {
        self.layout_revision
    }

    /// Counts successful exact snapshot restores in this Registry.
    pub fn restore_revision(&self) -> u64 {
        self.restore_revision
    }

    /// Registers a component by descriptor. Same name + same layout returns the existing id.
    pub fn register_dynamic(&mut self, desc: ComponentDesc) -> Result<ComponentId, EcsError> {
        if let Some(&id) = self.by_name.get(&desc.name) {
            return if self.components[id.0 as usize].same_layout(&desc) {
                Ok(id)
            } else {
                Err(EcsError::LayoutMismatch(desc.name))
            };
        }
        validate(&desc)?;
        let id = ComponentId(self.components.len() as u32);
        self.by_name.insert(desc.name.clone(), id);
        self.components.push(desc);
        self.layout_revision = self.layout_revision.wrapping_add(1);
        Ok(id)
    }

    /// Registers a Rust component type. Panics if its name is taken by a different layout.
    pub fn register<T: Component>(&mut self) -> ComponentId {
        if let Some(&id) = self.by_type.get(&TypeId::of::<T>()) {
            return id;
        }
        let id = self
            .register_dynamic(T::descriptor())
            .unwrap_or_else(|e| panic!("cannot register {}: {e}", T::NAME));
        self.by_type.insert(TypeId::of::<T>(), id);
        id
    }

    pub fn component_id<T: Component>(&self) -> Option<ComponentId> {
        self.by_type
            .get(&TypeId::of::<T>())
            .copied()
            .or_else(|| self.by_name.get(T::NAME).copied())
    }

    /// Whether a Rust type was registered as component `id`.
    pub(crate) fn is_typed(&self, id: ComponentId) -> bool {
        self.by_type.values().any(|&t| t == id)
    }

    pub fn component_id_by_name(&self, name: &str) -> Option<ComponentId> {
        self.by_name.get(name).copied()
    }

    pub fn component_desc(&self, id: ComponentId) -> Option<&ComponentDesc> {
        self.components.get(id.0 as usize)
    }

    pub fn components(&self) -> impl Iterator<Item = (ComponentId, &ComponentDesc)> {
        self.components
            .iter()
            .enumerate()
            .map(|(i, d)| (ComponentId(i as u32), d))
    }

    // ---- tables ----

    pub(crate) fn table_for(&mut self, sorted_ids: &[ComponentId]) -> u32 {
        if let Some(&t) = self.table_by_ids.get(sorted_ids) {
            return t;
        }
        let sizes: Vec<usize> = sorted_ids
            .iter()
            .map(|id| self.components[id.0 as usize].size as usize)
            .collect();
        let t = self.tables.len() as u32;
        self.tables
            .push(Table::new(sorted_ids.into(), sizes.into_iter()));
        self.table_by_ids.insert(sorted_ids.into(), t);
        t
    }

    /// The table whose set is table `t`'s with `id` added (if `t` lacks it) or removed.
    fn toggled_table(&mut self, t: u32, id: ComponentId) -> u32 {
        let edges = &self.tables[t as usize].edges;
        let at = match edges.binary_search_by_key(&id, |e| e.0) {
            Ok(i) => return edges[i].1,
            Err(at) => at,
        };
        let mut set = std::mem::take(&mut self.scratch.set);
        set.clear();
        set.extend_from_slice(&self.tables[t as usize].ids);
        match set.binary_search(&id) {
            Ok(i) => drop(set.remove(i)),
            Err(i) => set.insert(i, id),
        }
        let target = self.table_for(&set);
        self.scratch.set = set;
        self.tables[t as usize].edges.insert(at, (id, target));
        target
    }

    // ---- entities ----

    pub fn contains(&self, e: Entity) -> bool {
        self.entities.location(e).is_some()
    }

    /// Number of live entities.
    pub fn entity_count(&self) -> usize {
        self.tables.iter().map(Table::len).sum()
    }

    pub fn spawn_empty(&mut self) -> Entity {
        let e = self.entities.alloc();
        self.place_empty(e);
        e
    }

    pub(crate) fn place_empty(&mut self, e: Entity) {
        let tick = self.write_tick();
        let row = self.tables[0].push(e, tick) as u32;
        self.entities.set(e, Location { table: 0, row });
    }

    /// A command buffer that can reserve entity ids, including from worker threads.
    pub fn commands(&self) -> Commands {
        let spare = self.spare_commands.lock().unwrap().take();
        spare.unwrap_or_else(|| Commands::new(Some(self.entities.alloc.clone())))
    }

    pub(crate) fn owns_allocator(&self, alloc: &Arc<Allocator>) -> bool {
        Arc::ptr_eq(alloc, &self.entities.alloc)
    }

    /// Keeps an applied, empty buffer of this Registry for the next `commands` call.
    pub(crate) fn keep_spare_commands(&mut self, cmds: Commands) {
        *self.spare_commands.get_mut().unwrap() = Some(cmds);
    }

    /// Turns ids reserved by command buffers into live, empty entities.
    pub fn flush_reserved(&mut self) {
        for e in self.entities.flush() {
            self.place_empty(e);
        }
    }

    pub fn spawn<B: Bundle>(&mut self, bundle: B) -> Entity {
        self.one_tick(|w| {
            let e = w.spawn_empty();
            w.insert(e, bundle);
            e
        })
    }

    /// Spawns an entity from raw component bytes; each slice must be exactly the component's size.
    /// Managed components are refused.
    pub fn spawn_raw(&mut self, parts: &[(ComponentId, &[u8])]) -> Result<Entity, EcsError> {
        self.check_raw(parts)?;
        self.refuse_managed(parts)?;
        let ids: Vec<_> = parts.iter().map(|p| p.0).collect();
        let ptrs: Vec<_> = parts.iter().map(|p| p.1.as_ptr()).collect();
        Ok(self.one_tick(|w| {
            let e = w.spawn_empty();
            // SAFETY: sizes checked above.
            unsafe { w.insert_ptrs(e, &ids, &ptrs) };
            e
        }))
    }

    /// Despawns `e` and, if it has children, its whole subtree in pre-order, with their blobs.
    /// Detach the children first to keep them. Returns false if `e` is dead.
    pub fn despawn(&mut self, e: Entity) -> bool {
        let Some(loc) = self.entities.location(e) else {
            return false;
        };
        if self.tables[loc.table as usize].ids.first() == Some(&HIERARCHY) {
            self.despawn_tree(e);
        } else {
            self.despawn_at(e, loc);
        }
        true
    }

    /// Despawns `e` alone; its links are not touched.
    pub(crate) fn despawn_one(&mut self, e: Entity) {
        if let Some(loc) = self.entities.location(e) {
            self.despawn_at(e, loc);
        }
    }

    fn despawn_at(&mut self, e: Entity, loc: Location) {
        if !self.change_logs.is_empty() {
            for id in self.tables[loc.table as usize].ids.clone() {
                self.log_change(id, e, ChangeKind::Despawned);
            }
        }
        if let Some(blobs) = self.blobs.remove(&e) {
            for (id, _) in blobs {
                self.log_blob_change(id, e, ChangeKind::Despawned);
            }
        }
        self.remove_row(loc);
        self.entities.free(e);
    }

    fn remove_row(&mut self, loc: Location) {
        if let Some(moved) = self.tables[loc.table as usize].swap_remove(loc.row as usize) {
            self.entities.set_row(moved.index(), loc.row);
        }
    }

    // ---- insert / remove ----

    /// Inserts or overwrites components. Returns false if the entity is dead.
    pub fn insert<B: Bundle>(&mut self, e: Entity, bundle: B) -> bool {
        let mut ids = std::mem::take(&mut self.scratch.ids);
        let mut ptrs = std::mem::take(&mut self.scratch.ptrs);
        B::component_ids(self, &mut ids);
        bundle.ptrs(&mut ptrs);
        // SAFETY: pointers come from typed values matching the registered descriptors.
        let done = unsafe { self.insert_ptrs(e, &ids, &ptrs) };
        ids.clear();
        ptrs.clear();
        (self.scratch.ids, self.scratch.ptrs) = (ids, ptrs);
        done
    }

    /// Inserts or overwrites components from raw bytes. Managed components are refused: only the
    /// Registry's own edits (attach, detach, despawn) change them.
    pub fn insert_raw(
        &mut self,
        e: Entity,
        parts: &[(ComponentId, &[u8])],
    ) -> Result<bool, EcsError> {
        self.refuse_managed(parts)?;
        self.write_raw(e, parts)
    }

    /// `insert_raw` that also writes managed components, for restoring snapshots.
    pub(crate) fn write_raw(
        &mut self,
        e: Entity,
        parts: &[(ComponentId, &[u8])],
    ) -> Result<bool, EcsError> {
        self.check_raw(parts)?;
        let ids: Vec<_> = parts.iter().map(|p| p.0).collect();
        let ptrs: Vec<_> = parts.iter().map(|p| p.1.as_ptr()).collect();
        // SAFETY: sizes checked above.
        Ok(unsafe { self.insert_ptrs(e, &ids, &ptrs) })
    }

    pub(crate) fn refuse_managed(&self, parts: &[(ComponentId, &[u8])]) -> Result<(), EcsError> {
        for (id, _) in parts {
            if let Some(d) = self.components.get(id.0 as usize)
                && d.flags.contains(ComponentFlags::MANAGED)
            {
                return Err(EcsError::ManagedWrite(d.name.clone()));
            }
        }
        Ok(())
    }

    pub(crate) fn check_raw(&self, parts: &[(ComponentId, &[u8])]) -> Result<(), EcsError> {
        for (id, bytes) in parts {
            let desc = self
                .components
                .get(id.0 as usize)
                .ok_or(EcsError::UnknownComponent(*id))?;
            if bytes.len() != desc.size as usize {
                return Err(EcsError::SizeMismatch {
                    name: desc.name.clone(),
                    expected: desc.size,
                    got: bytes.len() as u32,
                });
            }
        }
        Ok(())
    }

    /// Writes `ptrs[i]` as component `ids[i]`, moving the entity to the table that has them all.
    ///
    /// # Safety
    /// Each pointer must point to `size` readable bytes of a valid value of that component.
    pub(crate) unsafe fn insert_ptrs(
        &mut self,
        e: Entity,
        ids: &[ComponentId],
        ptrs: &[*const u8],
    ) -> bool {
        let Some(mut loc) = self.entities.location(e) else {
            return false;
        };
        for &id in ids {
            self.check(Need::WriteComponent(id));
        }
        let before = loc.table as usize;
        let current = &self.tables[before].ids;
        let mut missing = ids.iter().filter(|id| current.binary_search(id).is_err());
        if let Some(&first) = missing.next() {
            let target = if missing.next().is_none() {
                self.toggled_table(loc.table, first)
            } else {
                let mut set = std::mem::take(&mut self.scratch.set);
                set.clear();
                set.extend(self.tables[before].ids.iter().chain(ids));
                set.sort_unstable();
                set.dedup();
                let t = self.table_for(&set);
                self.scratch.set = set;
                t
            };
            loc = self.move_entity(e, loc, target);
        }
        let tick = self.write_tick();
        let table = &mut self.tables[loc.table as usize];
        for (&id, &src) in ids.iter().zip(ptrs) {
            let c = table.column_index(id).unwrap();
            let col = &mut table.columns[c];
            let size = col.size();
            // SAFETY: row in bounds, size matches descriptor, caller guarantees src.
            unsafe { std::ptr::copy_nonoverlapping(src, col.row_ptr_mut(loc.row as usize), size) };
            col.ticks[loc.row as usize] = tick;
        }
        if !self.change_logs.is_empty() {
            for &id in ids {
                let kind = if self.tables[before].column_index(id).is_none() {
                    ChangeKind::Inserted
                } else {
                    ChangeKind::Written
                };
                self.log_change(id, e, kind);
            }
        }
        true
    }

    /// Moves an entity's row to `target`, copying shared columns. New columns are zeroed.
    fn move_entity(&mut self, e: Entity, loc: Location, target: u32) -> Location {
        let tick = self.ticks as u32;
        let (src, dst) = two_mut(&mut self.tables, loc.table as usize, target as usize);
        let (row, moved) = src.move_row(loc.row as usize, dst, tick);
        if let Some(moved) = moved {
            self.entities.set_row(moved.index(), loc.row);
        }
        let new = Location {
            table: target,
            row: row as u32,
        };
        self.entities.set(e, new);
        new
    }

    pub fn remove<T: Component>(&mut self, e: Entity) -> bool {
        match self.component_id::<T>() {
            Some(id) => self.remove_raw(e, id),
            None => false,
        }
    }

    /// Removes one component. Returns false if the entity is dead or lacks it, or the component
    /// is managed (only the Registry's own edits remove it).
    pub fn remove_raw(&mut self, e: Entity, id: ComponentId) -> bool {
        self.check(Need::WriteComponent(id));
        let managed = self.components.get(id.0 as usize);
        if managed.is_some_and(|d| d.flags.contains(ComponentFlags::MANAGED)) {
            return false;
        }
        let Some(loc) = self.entities.location(e) else {
            return false;
        };
        if self.tables[loc.table as usize].column_index(id).is_none() {
            return false;
        }
        let target = self.toggled_table(loc.table, id);
        self.move_entity(e, loc, target);
        self.log_change(id, e, ChangeKind::Removed);
        true
    }

    // ---- access ----

    /// The components `e` has, in ascending id order; none for a dead entity.
    pub fn component_ids(&self, e: Entity) -> &[ComponentId] {
        self.entities
            .location(e)
            .map_or(&[], |l| &self.tables[l.table as usize].ids)
    }

    pub fn has(&self, e: Entity, id: ComponentId) -> bool {
        self.entities
            .location(e)
            .is_some_and(|l| self.tables[l.table as usize].column_index(id).is_some())
    }

    /// Pointer to a component's bytes, valid until the next structural change.
    pub fn get_raw(&self, e: Entity, id: ComponentId) -> Option<*const u8> {
        self.check(Need::ReadComponent(id));
        let loc = self.entities.location(e)?;
        let col = self.tables[loc.table as usize].column(id)?;
        Some(col.row_ptr(loc.row as usize))
    }

    /// Mutable pointer to a component's bytes; marks the component changed.
    pub fn get_raw_mut(&mut self, e: Entity, id: ComponentId) -> Option<*mut u8> {
        self.check(Need::WriteComponent(id));
        let loc = self.entities.location(e)?;
        let c = self.tables[loc.table as usize].column_index(id)?;
        let tick = self.write_tick();
        let col = &mut self.tables[loc.table as usize].columns[c];
        let row = loc.row as usize;
        // A row already stamped with this tick is in the log already.
        let fresh = col.ticks[row] != tick;
        col.ticks[row] = tick;
        let ptr = col.row_ptr_mut(row);
        if fresh {
            self.log_change(id, e, ChangeKind::Written);
        }
        Some(ptr)
    }

    /// Change tick of one component of an entity.
    pub fn changed_tick(&self, e: Entity, id: ComponentId) -> Option<u32> {
        let loc = self.entities.location(e)?;
        Some(self.tables[loc.table as usize].column(id)?.ticks[loc.row as usize])
    }

    pub fn get<T: Component>(&self, e: Entity) -> Option<&T> {
        let p = self.get_raw(e, self.component_id::<T>()?)?;
        // SAFETY: column holds values of T (registered from T's descriptor), aligned.
        Some(unsafe { &*(p as *const T) })
    }

    pub fn get_mut<T: Component>(&mut self, e: Entity) -> Option<&mut T> {
        let id = self.component_id::<T>()?;
        let p = self.get_raw_mut(e, id)?;
        // SAFETY: as in `get`, and `&mut self` guarantees exclusivity.
        Some(unsafe { &mut *(p as *mut T) })
    }

    // ---- change logs ----

    /// Starts logging the entities whose `id` component is inserted, written (also through a
    /// query with write access) or removed, including by despawning; tracking a component again
    /// keeps its log. Returns a cursor at the log's end for [`Registry::read_changes`].
    pub fn track_changes(&mut self, id: ComponentId) -> ChangeCursor {
        ChangeCursor {
            log: LogKey::Component(id),
            next: track(&mut self.change_logs, id.0 as usize),
        }
    }

    /// Like [`Registry::track_changes`] for the entities whose `id` blob is set or that are
    /// despawned while holding it.
    pub fn track_blob_changes(&mut self, id: BlobId) -> ChangeCursor {
        ChangeCursor {
            log: LogKey::Blob(id),
            next: track(&mut self.blob_logs, id.0 as usize),
        }
    }

    /// The entities logged for the cursor's component or blob since the cursor, oldest first (an
    /// entity may repeat; look each one up to see what it holds now), and moves the cursor to the
    /// end. `None` when the log dropped entries the cursor had not read: the reader missed changes
    /// and must look at every entity again. A log keeps at least four entries per live entity.
    pub fn read_changes(&self, cursor: &mut ChangeCursor) -> Option<&[Entity]> {
        let (log, from) = self.read_log(cursor)?;
        Some(&log.entities[from..])
    }

    /// Like [`Registry::read_changes`], with the kind of each change.
    pub fn read_change_kinds(
        &self,
        cursor: &mut ChangeCursor,
    ) -> Option<impl ExactSizeIterator<Item = (Entity, ChangeKind)> + '_> {
        let (log, from) = self.read_log(cursor)?;
        Some(
            log.entities[from..]
                .iter()
                .copied()
                .zip(log.kinds[from..].iter().copied()),
        )
    }

    /// The cursor's log and the index of its first unread entry; moves the cursor to the end.
    fn read_log(&self, cursor: &mut ChangeCursor) -> Option<(&ChangeLog, usize)> {
        let log = match cursor.log {
            LogKey::Component(id) => self.change_logs.get(id.0 as usize),
            LogKey::Blob(id) => self.blob_logs.get(id.0 as usize),
        }?
        .as_ref()?;
        let end = log.end();
        let skipped = cursor.next < log.start;
        let from = (cursor.next.max(log.start) - log.start) as usize;
        cursor.next = end;
        (!skipped).then_some((log, from.min(log.entities.len())))
    }

    pub(crate) fn is_tracked(&self, id: ComponentId) -> bool {
        matches!(self.change_logs.get(id.0 as usize), Some(Some(_)))
    }

    /// Makes every reader of every change log get `None` on its next read, as if the logs
    /// dropped entries it had not read.
    pub(crate) fn drop_change_logs(&mut self) {
        for log in self
            .change_logs
            .iter_mut()
            .chain(&mut self.blob_logs)
            .flatten()
        {
            log.start = log.end() + 1;
            log.entities.clear();
            log.kinds.clear();
        }
    }

    /// Appends `e` to the change log of `id` if it is tracked.
    pub(crate) fn log_change(&mut self, id: ComponentId, e: Entity, kind: ChangeKind) {
        if let Some(Some(log)) = self.change_logs.get_mut(id.0 as usize) {
            let tables = &self.tables;
            log.push(e, kind, || tables.iter().map(Table::len).sum());
        }
    }

    fn log_blob_change(&mut self, id: BlobId, e: Entity, kind: ChangeKind) {
        if let Some(Some(log)) = self.blob_logs.get_mut(id.0 as usize) {
            let tables = &self.tables;
            log.push(e, kind, || tables.iter().map(Table::len).sum());
        }
    }

    /// Logs the rows of table `t` that a query run marked as written in column `id`.
    pub(crate) fn log_marked(&mut self, t: u32, id: ComponentId, rows: &[u32]) {
        if let Some(Some(log)) = self.change_logs.get_mut(id.0 as usize) {
            let tables = &self.tables;
            let entities = &tables[t as usize].entities;
            for &row in rows {
                log.push(entities[row as usize], ChangeKind::Written, || {
                    tables.iter().map(Table::len).sum()
                });
            }
        }
    }

    // ---- blobs ----

    /// Registers a blob name; the same name returns the existing id.
    ///
    /// # Panics
    /// When the part of `name` after its last `::` is one of [`STRUCTURAL_KEYS`]: entity files
    /// write a blob under that part, where the key means something else.
    pub fn register_blob(&mut self, name: &str) -> BlobId {
        if let Some(&id) = self.blob_by_name.get(name) {
            return id;
        }
        let short = name.rsplit("::").next().unwrap_or(name);
        assert!(
            !STRUCTURAL_KEYS.contains(&short),
            "a blob may not be named `{name}`: `{short}` is a key of entity files ({})",
            STRUCTURAL_KEYS.join(", ")
        );
        let id = BlobId(self.blob_names.len() as u32);
        self.blob_names.push(name.to_string());
        self.blob_by_name.insert(name.to_string(), id);
        id
    }

    pub fn blob_id(&self, name: &str) -> Option<BlobId> {
        self.blob_by_name.get(name).copied()
    }

    pub fn blob_name(&self, id: BlobId) -> Option<&str> {
        self.blob_names.get(id.0 as usize).map(String::as_str)
    }

    /// Registered blob names by id.
    pub fn blob_names(&self) -> impl Iterator<Item = (BlobId, &str)> {
        self.blob_names
            .iter()
            .enumerate()
            .map(|(i, n)| (BlobId(i as u32), n.as_str()))
    }

    pub fn blob(&self, e: Entity, id: BlobId) -> Option<&[u8]> {
        self.check(Need::ReadBlob(id));
        let (_, bytes) = self.blobs.get(&e)?.iter().find(|(b, _)| *b == id)?;
        Some(bytes)
    }

    /// Every blob `e` holds, in no particular order.
    pub fn blobs_of(&self, e: Entity) -> impl Iterator<Item = (BlobId, &[u8])> {
        self.blobs
            .get(&e)
            .into_iter()
            .flatten()
            .map(|(id, b)| (*id, &b[..]))
    }

    /// Gives `e` the bytes of blob `id`, replacing what it held, and logs the change. Returns
    /// false if the entity is dead or the id is not registered. Never moves the entity.
    pub fn set_blob(&mut self, e: Entity, id: BlobId, bytes: impl Into<Box<[u8]>>) -> bool {
        self.check(Need::WriteBlob(id));
        if !self.contains(e) || id.0 as usize >= self.blob_names.len() {
            return false;
        }
        let held = self.blobs.entry(e).or_default();
        let bytes = bytes.into();
        let kind = match held.iter_mut().find(|(b, _)| *b == id) {
            Some(slot) => {
                slot.1 = bytes;
                ChangeKind::Written
            }
            None => {
                held.push((id, bytes));
                ChangeKind::Inserted
            }
        };
        self.log_blob_change(id, e, kind);
        true
    }

    /// Overwrites the bytes of `e`'s blob `id` from offset `at` with `bytes`, in place, and logs
    /// the change. Returns false (writing nothing) if `e` holds no such blob or it is shorter than
    /// `at + bytes.len()`.
    pub fn write_blob_at(&mut self, e: Entity, id: BlobId, at: usize, bytes: &[u8]) -> bool {
        self.check(Need::WriteBlob(id));
        let held = self.blobs.get_mut(&e);
        let Some((_, blob)) = held.and_then(|h| h.iter_mut().find(|(b, _)| *b == id)) else {
            return false;
        };
        let Some(range) = blob.get_mut(at..at + bytes.len()) else {
            return false;
        };
        range.copy_from_slice(bytes);
        self.log_blob_change(id, e, ChangeKind::Written);
        true
    }

    /// Drops blob `id` of `e` and logs the removal. Returns false if `e` held no such blob.
    pub fn remove_blob(&mut self, e: Entity, id: BlobId) -> bool {
        self.take_blob(e, id).is_some()
    }

    /// Removes blob `id` of `e` as [`Registry::remove_blob`] does and hands back its bytes, the
    /// same allocation, so they can move to another entity without a copy.
    pub fn take_blob(&mut self, e: Entity, id: BlobId) -> Option<Box<[u8]>> {
        self.check(Need::WriteBlob(id));
        let held = self.blobs.get_mut(&e)?;
        let i = held.iter().position(|(b, _)| *b == id)?;
        let (_, bytes) = held.swap_remove(i);
        if held.is_empty() {
            self.blobs.remove(&e);
        }
        self.log_blob_change(id, e, ChangeKind::Removed);
        Some(bytes)
    }

    /// Total bytes held in blobs.
    pub fn blob_bytes(&self) -> usize {
        self.blobs.values().flatten().map(|(_, b)| b.len()).sum()
    }

    // ---- event channels ----

    /// Registers an event channel named by its record's descriptor. The same descriptor returns
    /// the existing id (keeping the first registration's bounds).
    pub fn register_channel(&mut self, desc: ChannelDesc) -> Result<ChannelId, EcsError> {
        if let Some(id) = self.channel_id(&desc.record.name) {
            return if self.channels[id.0 as usize]
                .desc
                .record
                .same_layout(&desc.record)
            {
                Ok(id)
            } else {
                Err(EcsError::LayoutMismatch(desc.record.name))
            };
        }
        validate(&desc.record)?;
        if desc.capacity == 0 {
            return Err(EcsError::InvalidDescriptor(desc.record.name));
        }
        let id = ChannelId(self.channels.len() as u32);
        self.channel_by_name.insert(desc.record.name.clone(), id);
        self.channels.push(Channel::new(desc));
        self.layout_revision = self.layout_revision.wrapping_add(1);
        Ok(id)
    }

    pub fn channel_id(&self, name: &str) -> Option<ChannelId> {
        self.channel_by_name.get(name).copied()
    }

    pub fn channel_desc(&self, id: ChannelId) -> Option<&ChannelDesc> {
        self.channels.get(id.0 as usize).map(|c| &c.desc)
    }

    /// The channel whose sends are blocked for the host's current call.
    #[doc(hidden)]
    pub fn blocked_event_channel(&self) -> Option<ChannelId> {
        self.blocked_event_channel
    }

    /// Changes the host's temporary send restriction and returns its previous value.
    #[doc(hidden)]
    pub fn replace_blocked_event_channel(
        &mut self,
        channel: Option<ChannelId>,
    ) -> Option<ChannelId> {
        std::mem::replace(&mut self.blocked_event_channel, channel)
    }

    /// Appends an event and returns its sequence number, dropping the oldest events beyond the
    /// channel's bounds. `record` must be exactly the record's size.
    pub fn send_event(
        &mut self,
        id: ChannelId,
        record: &[u8],
        payload: &[u8],
    ) -> Result<u64, EcsError> {
        self.check(Need::Send(id));
        let header = self.event_header;
        let channel = self
            .channels
            .get_mut(id.0 as usize)
            .ok_or(EcsError::UnknownChannel(id))?;
        if self.blocked_event_channel == Some(id) {
            return Err(EcsError::ChannelSendDenied(
                channel.desc.record.name.clone(),
            ));
        }
        channel.send(record, payload, header)
    }

    /// A cursor after the newest event of the channel. Panics if the channel is not registered.
    pub fn channel_cursor(&self, id: ChannelId) -> EventCursor {
        EventCursor {
            channel: id,
            next: self.channels[id.0 as usize].end(),
        }
    }

    /// A cursor after the channel's newest event when the last exact restore finished.
    pub fn restored_channel_cursor(&self, id: ChannelId) -> EventCursor {
        EventCursor {
            channel: id,
            next: self
                .event_tails_at_restore
                .get(id.0 as usize)
                .copied()
                .unwrap_or(0),
        }
    }

    /// The events after the cursor, oldest first, and moves the cursor past them. Panics if the
    /// cursor's channel is not registered.
    pub fn read_events<'a>(
        &'a self,
        cursor: &mut EventCursor,
    ) -> Result<impl ExactSizeIterator<Item = Event<'a>> + use<'a>, Missed> {
        self.check(Need::ReadEvents(cursor.channel));
        self.channels[cursor.channel.0 as usize].read(cursor)
    }

    /// A number no other Registry of this process has had, kept by [`Registry::restore`]. Module
    /// caches are found by it (`luna_app::ModuleCache`).
    pub fn id(&self) -> u64 {
        self.id
    }
}

pub(crate) fn validate(desc: &ComponentDesc) -> Result<(), EcsError> {
    let bad = desc.name.is_empty()
        || !desc.align.is_power_of_two()
        || desc.align > 16
        || !desc.size.is_multiple_of(desc.align)
        || !(desc.default.is_empty() || desc.default.len() == desc.size as usize)
        || desc.fields.iter().any(|f| {
            f.offset as u64 + f.kind.size() as u64 * f.count as u64 > desc.size as u64
                || !f.hint_fits()
        });
    if bad {
        return Err(EcsError::InvalidDescriptor(desc.name.clone()));
    }
    Ok(())
}

fn two_mut<T>(v: &mut [T], a: usize, b: usize) -> (&mut T, &mut T) {
    assert_ne!(a, b);
    if a < b {
        let (l, r) = v.split_at_mut(b);
        (&mut l[a], &mut r[0])
    } else {
        let (l, r) = v.split_at_mut(a);
        (&mut r[0], &mut l[b])
    }
}
