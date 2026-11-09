use std::num::NonZeroU64;
use std::sync::{Arc, Mutex};

/// The last generation a slot reaches; the slot is retired after it, so `to_bits` stays below
/// 2^53 and JSON numbers hold every id exactly.
pub(crate) const MAX_GENERATION: u32 = (1 << 21) - 1;

/// High bits of an id handed out by a parallel command buffer: bit 63 plus a buffer-local index
/// in the low 32 bits. Never a live entity; replaced by a real id when the buffer is applied.
const PROVISIONAL: u32 = 1 << 31;

/// A 64-bit entity id: low 32 bits index, bits 32..53 generation (never 0).
#[repr(transparent)]
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Entity(NonZeroU64);

impl Entity {
    pub(crate) fn new(index: u32, generation: u32) -> Self {
        debug_assert!(generation != 0 && generation <= MAX_GENERATION);
        Entity(NonZeroU64::new(((generation as u64) << 32) | index as u64).unwrap())
    }
    pub fn index(self) -> u32 {
        self.0.get() as u32
    }
    pub fn generation(self) -> u32 {
        (self.0.get() >> 32) as u32
    }
    pub fn to_bits(self) -> u64 {
        self.0.get()
    }
    /// Returns `None` for bit patterns that can never be an entity (generation 0 or past the
    /// cap). A provisional id from a parallel command buffer is accepted.
    pub fn from_bits(bits: u64) -> Option<Self> {
        let generation = (bits >> 32) as u32;
        let valid = (1..=MAX_GENERATION).contains(&generation) || generation == PROVISIONAL;
        valid.then(|| Entity(NonZeroU64::new(bits).unwrap()))
    }

    pub(crate) fn provisional(local: u32) -> Self {
        Entity(NonZeroU64::new(((PROVISIONAL as u64) << 32) | local as u64).unwrap())
    }

    /// The buffer-local index of a provisional id.
    pub(crate) fn provisional_index(self) -> Option<usize> {
        (self.generation() == PROVISIONAL).then_some(self.index() as usize)
    }
}

/// Hashes entity ids for maps keyed by them: a multiply per word instead of the default
/// hasher's rounds. Not for keys someone else picks.
#[derive(Clone, Copy, Default)]
pub struct EntityHasher(u64);

impl std::hash::Hasher for EntityHasher {
    fn finish(&self) -> u64 {
        self.0 ^ (self.0 >> 29)
    }
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.write_u64(u64::from(b));
        }
    }
    fn write_u64(&mut self, n: u64) {
        self.0 = (self.0.rotate_left(5) ^ n).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    }
}

/// Builds [`EntityHasher`]s.
pub type EntityState = std::hash::BuildHasherDefault<EntityHasher>;
/// A map keyed by entity, hashed with [`EntityHasher`].
pub type EntityMap<V> = std::collections::HashMap<Entity, V, EntityState>;
/// A set of entities, hashed with [`EntityHasher`].
pub type EntitySet = std::collections::HashSet<Entity, EntityState>;

impl std::fmt::Debug for Entity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.provisional_index() {
            Some(i) => write!(f, "{i}p"),
            None => write!(f, "{}v{}", self.index(), self.generation()),
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Location {
    pub table: u32,
    pub row: u32,
}

const DEAD: u32 = u32::MAX;

struct Slot {
    generation: u32,
    loc: Location,
}

#[derive(Default)]
struct AllocState {
    /// Freed indices, already carrying their next generation.
    free: Vec<Entity>,
    fresh: u32,
    /// Reserved from other threads, not yet given a row.
    pending: Vec<Entity>,
}

/// Hands out entity ids; shared with command buffers so worker threads can reserve ids.
#[derive(Default)]
pub(crate) struct Allocator(Mutex<AllocState>);

impl Allocator {
    fn take(state: &mut AllocState) -> Entity {
        state.free.pop().unwrap_or_else(|| {
            state.fresh += 1;
            Entity::new(state.fresh - 1, 1)
        })
    }

    /// Reserves an id that becomes a live, empty entity at the next `Entities::flush`.
    pub fn reserve(&self) -> Entity {
        let mut s = self.0.lock().unwrap();
        let e = Self::take(&mut s);
        s.pending.push(e);
        e
    }
}

#[derive(Default)]
pub(crate) struct Entities {
    slots: Vec<Slot>,
    pub alloc: Arc<Allocator>,
}

impl Entities {
    fn slot_mut(&mut self, e: Entity) -> &mut Slot {
        let i = e.index() as usize;
        if i >= self.slots.len() {
            self.slots.resize_with(i + 1, || Slot {
                generation: 1,
                loc: Location {
                    table: DEAD,
                    row: 0,
                },
            });
        }
        let slot = &mut self.slots[i];
        slot.generation = e.generation();
        slot
    }

    pub fn alloc(&mut self) -> Entity {
        let e = Allocator::take(&mut self.alloc.0.lock().unwrap());
        self.slot_mut(e);
        e
    }

    /// Takes the reserved ids; the caller must give each one a location.
    pub fn flush(&mut self) -> Vec<Entity> {
        let pending = std::mem::take(&mut self.alloc.0.lock().unwrap().pending);
        for &e in &pending {
            self.slot_mut(e);
        }
        pending
    }

    #[inline]
    pub fn location(&self, e: Entity) -> Option<Location> {
        let slot = self.slots.get(e.index() as usize)?;
        (slot.generation == e.generation() && slot.loc.table != DEAD).then_some(slot.loc)
    }

    /// Sets the location of a live (or just allocated) entity.
    #[inline]
    pub fn set(&mut self, e: Entity, loc: Location) {
        self.slots[e.index() as usize].loc = loc;
    }

    #[inline]
    pub fn set_row(&mut self, index: u32, row: u32) {
        self.slots[index as usize].loc.row = row;
    }

    /// Every slot's generation, the free list, the reserved ids and the next fresh index.
    pub fn state(&self) -> (Vec<u32>, Vec<Entity>, Vec<Entity>, u32) {
        let a = self.alloc.0.lock().unwrap();
        let gens = self.slots.iter().map(|s| s.generation).collect();
        (gens, a.free.clone(), a.pending.clone(), a.fresh)
    }

    /// Replaces the slots (all dead) and the allocator with a saved [`Entities::state`].
    pub fn restore(&mut self, gens: &[u32], free: Vec<Entity>, pending: Vec<Entity>, fresh: u32) {
        let dead = Location {
            table: DEAD,
            row: 0,
        };
        self.slots = gens
            .iter()
            .map(|&generation| Slot {
                generation,
                loc: dead,
            })
            .collect();
        *self.alloc.0.lock().unwrap() = AllocState {
            free,
            fresh,
            pending,
        };
    }

    /// Frees `e`'s slot for reuse with the next generation, or retires it after the last one.
    pub fn free(&mut self, e: Entity) {
        let slot = &mut self.slots[e.index() as usize];
        slot.loc.table = DEAD;
        if slot.generation == MAX_GENERATION {
            return;
        }
        slot.generation += 1;
        let next = Entity::new(e.index(), slot.generation);
        self.alloc.0.lock().unwrap().free.push(next);
    }
}
