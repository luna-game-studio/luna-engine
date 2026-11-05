use std::any::{Any, TypeId};
use std::collections::HashMap;

use crate::entity::{Entities, Location};
use crate::table::Table;
use crate::{Commands, Component, ComponentDesc, ComponentId, EcsError, Entity};

pub struct World {
    entities: Entities,
    components: Vec<ComponentDesc>,
    by_name: HashMap<String, ComponentId>,
    by_type: HashMap<TypeId, ComponentId>,
    pub(crate) tables: Vec<Table>,
    table_by_ids: HashMap<Box<[ComponentId]>, u32>,
    resources: HashMap<TypeId, Box<dyn Any + Send + Sync>>,
    change_tick: u32,
}

impl Default for World {
    fn default() -> Self {
        Self::new()
    }
}

/// A set of components inserted together, implemented for tuples of [`Component`]s.
pub trait Bundle: Send + 'static {
    fn component_ids(world: &mut World, out: &mut Vec<ComponentId>);
    /// Pointers to each component's value, in `component_ids` order.
    fn ptrs(&self, out: &mut Vec<*const u8>);
}

macro_rules! impl_bundle {
    ($($t:ident $i:tt),*) => {
        impl<$($t: Component),*> Bundle for ($($t,)*) {
            fn component_ids(world: &mut World, out: &mut Vec<ComponentId>) {
                $(out.push(world.register::<$t>());)*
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

impl World {
    pub fn new() -> Self {
        let mut w = World {
            entities: Entities::default(),
            components: Vec::new(),
            by_name: HashMap::new(),
            by_type: HashMap::new(),
            tables: Vec::new(),
            table_by_ids: HashMap::new(),
            resources: HashMap::new(),
            change_tick: 0,
        };
        w.table_for(&[]); // table 0 holds entities without components
        w
    }

    // ---- ticks ----

    pub fn change_tick(&self) -> u32 {
        self.change_tick
    }

    /// Advances and returns the world change tick.
    pub fn next_tick(&mut self) -> u32 {
        self.change_tick = self.change_tick.wrapping_add(1);
        self.change_tick
    }

    // ---- components ----

    /// Registers a component by descriptor. Same name + same layout returns the existing id.
    pub fn register_dynamic(&mut self, desc: ComponentDesc) -> Result<ComponentId, EcsError> {
        if let Some(&id) = self.by_name.get(&desc.name) {
            return if self.components[id.0 as usize] == desc {
                Ok(id)
            } else {
                Err(EcsError::LayoutMismatch(desc.name))
            };
        }
        if desc.name.is_empty()
            || !desc.align.is_power_of_two()
            || desc.align > 16
            || !desc.size.is_multiple_of(desc.align)
        {
            return Err(EcsError::InvalidDescriptor(desc.name));
        }
        if desc
            .fields
            .iter()
            .any(|f| f.offset + f.kind.size() * f.count > desc.size)
        {
            return Err(EcsError::InvalidDescriptor(desc.name));
        }
        let id = ComponentId(self.components.len() as u32);
        self.by_name.insert(desc.name.clone(), id);
        self.components.push(desc);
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

    fn place_empty(&mut self, e: Entity) {
        let tick = self.next_tick();
        let row = self.tables[0].push(e, tick) as u32;
        self.entities.set(e, Location { table: 0, row });
    }

    /// A command buffer that can reserve entity ids, including from worker threads.
    pub fn commands(&self) -> Commands {
        Commands::new(self.entities.alloc.clone())
    }

    /// Turns ids reserved by command buffers into live, empty entities.
    pub fn flush_reserved(&mut self) {
        for e in self.entities.flush() {
            self.place_empty(e);
        }
    }

    pub fn spawn<B: Bundle>(&mut self, bundle: B) -> Entity {
        let e = self.spawn_empty();
        self.insert(e, bundle);
        e
    }

    /// Spawns an entity from raw component bytes; each slice must be exactly the component's size.
    pub fn spawn_raw(&mut self, parts: &[(ComponentId, &[u8])]) -> Result<Entity, EcsError> {
        self.check_raw(parts)?;
        let e = self.spawn_empty();
        let ptrs: Vec<_> = parts.iter().map(|(id, b)| (*id, b.as_ptr())).collect();
        // SAFETY: sizes checked above.
        unsafe { self.insert_ptrs(e, &ptrs) };
        Ok(e)
    }

    pub fn despawn(&mut self, e: Entity) -> bool {
        let Some(loc) = self.entities.location(e) else {
            return false;
        };
        self.remove_row(loc);
        self.entities.free(e);
        true
    }

    fn remove_row(&mut self, loc: Location) {
        if let Some(moved) = self.tables[loc.table as usize].swap_remove(loc.row as usize) {
            self.entities.set_row(moved.index(), loc.row);
        }
    }

    // ---- insert / remove ----

    /// Inserts or overwrites components. Returns false if the entity is dead.
    pub fn insert<B: Bundle>(&mut self, e: Entity, bundle: B) -> bool {
        let mut ids = Vec::new();
        B::component_ids(self, &mut ids);
        let mut ptrs = Vec::new();
        bundle.ptrs(&mut ptrs);
        let parts: Vec<_> = ids.into_iter().zip(ptrs).collect();
        // SAFETY: pointers come from typed values matching the registered descriptors.
        unsafe { self.insert_ptrs(e, &parts) }
    }

    /// Inserts or overwrites components from raw bytes.
    pub fn insert_raw(
        &mut self,
        e: Entity,
        parts: &[(ComponentId, &[u8])],
    ) -> Result<bool, EcsError> {
        self.check_raw(parts)?;
        let ptrs: Vec<_> = parts.iter().map(|(id, b)| (*id, b.as_ptr())).collect();
        // SAFETY: sizes checked above.
        Ok(unsafe { self.insert_ptrs(e, &ptrs) })
    }

    fn check_raw(&self, parts: &[(ComponentId, &[u8])]) -> Result<(), EcsError> {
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

    /// # Safety
    /// Each pointer must point to `size` readable bytes of a valid value of that component.
    pub(crate) unsafe fn insert_ptrs(
        &mut self,
        e: Entity,
        parts: &[(ComponentId, *const u8)],
    ) -> bool {
        let Some(mut loc) = self.entities.location(e) else {
            return false;
        };
        let current = &self.tables[loc.table as usize].ids;
        if parts
            .iter()
            .any(|(id, _)| current.binary_search(id).is_err())
        {
            let mut ids: Vec<_> = current
                .iter()
                .copied()
                .chain(parts.iter().map(|p| p.0))
                .collect();
            ids.sort_unstable();
            ids.dedup();
            let target = self.table_for(&ids);
            loc = self.move_entity(e, loc, target);
        }
        let tick = self.next_tick();
        let table = &mut self.tables[loc.table as usize];
        for &(id, src) in parts {
            let c = table.column_index(id).unwrap();
            let col = &mut table.columns[c];
            let size = self.components[id.0 as usize].size as usize;
            // SAFETY: row in bounds, size matches descriptor, caller guarantees src.
            unsafe { std::ptr::copy_nonoverlapping(src, col.row_ptr_mut(loc.row as usize), size) };
            col.ticks[loc.row as usize] = tick;
        }
        true
    }

    /// Moves an entity's row to `target`, copying shared columns. New columns are zeroed.
    fn move_entity(&mut self, e: Entity, loc: Location, target: u32) -> Location {
        let tick = self.change_tick;
        let (src, dst) = two_mut(&mut self.tables, loc.table as usize, target as usize);
        let row = dst.push(e, tick);
        for (i, id) in dst.ids.iter().enumerate() {
            if let Some(si) = src.column_index(*id) {
                let size = self.components[id.0 as usize].size as usize;
                let s = &src.columns[si];
                // SAFETY: both rows are in bounds of their columns, columns have the same size.
                unsafe {
                    std::ptr::copy_nonoverlapping(
                        s.row_ptr(loc.row as usize),
                        dst.columns[i].row_ptr_mut(row),
                        size,
                    )
                };
                dst.columns[i].ticks[row] = s.ticks[loc.row as usize];
            }
        }
        self.remove_row(loc);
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

    /// Removes one component. Returns false if the entity is dead or lacks it.
    pub fn remove_raw(&mut self, e: Entity, id: ComponentId) -> bool {
        let Some(loc) = self.entities.location(e) else {
            return false;
        };
        let ids = &self.tables[loc.table as usize].ids;
        if ids.binary_search(&id).is_err() {
            return false;
        }
        let ids: Vec<_> = ids.iter().copied().filter(|&c| c != id).collect();
        let target = self.table_for(&ids);
        self.move_entity(e, loc, target);
        true
    }

    // ---- access ----

    pub fn has(&self, e: Entity, id: ComponentId) -> bool {
        self.entities
            .location(e)
            .is_some_and(|l| self.tables[l.table as usize].column_index(id).is_some())
    }

    /// Pointer to a component's bytes, valid until the next structural change.
    pub fn get_raw(&self, e: Entity, id: ComponentId) -> Option<*const u8> {
        let loc = self.entities.location(e)?;
        let col = self.tables[loc.table as usize].column(id)?;
        Some(col.row_ptr(loc.row as usize))
    }

    /// Mutable pointer to a component's bytes; marks the component changed.
    pub fn get_raw_mut(&mut self, e: Entity, id: ComponentId) -> Option<*mut u8> {
        let loc = self.entities.location(e)?;
        let tick = self.next_tick();
        let table = &mut self.tables[loc.table as usize];
        let c = table.column_index(id)?;
        let col = &mut table.columns[c];
        col.ticks[loc.row as usize] = tick;
        Some(col.row_ptr_mut(loc.row as usize))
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

    // ---- resources ----

    pub fn insert_resource<R: Send + Sync + 'static>(&mut self, r: R) {
        self.resources.insert(TypeId::of::<R>(), Box::new(r));
    }

    pub fn resource<R: Send + Sync + 'static>(&self) -> Option<&R> {
        self.resources.get(&TypeId::of::<R>())?.downcast_ref()
    }

    pub fn resource_mut<R: Send + Sync + 'static>(&mut self) -> Option<&mut R> {
        self.resources.get_mut(&TypeId::of::<R>())?.downcast_mut()
    }

    pub fn remove_resource<R: Send + Sync + 'static>(&mut self) -> Option<R> {
        self.resources
            .remove(&TypeId::of::<R>())
            .and_then(|b| b.downcast().ok())
            .map(|b| *b)
    }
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
