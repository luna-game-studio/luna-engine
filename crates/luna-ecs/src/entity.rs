use std::num::NonZeroU64;

/// A 64-bit entity id: low 32 bits index, high 32 bits generation (never 0).
#[repr(transparent)]
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Entity(NonZeroU64);

impl Entity {
    pub(crate) fn new(index: u32, generation: u32) -> Self {
        debug_assert!(generation != 0);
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
    /// Returns `None` for bit patterns that can never be an entity (generation 0).
    pub fn from_bits(bits: u64) -> Option<Self> {
        if bits >> 32 == 0 { None } else { NonZeroU64::new(bits).map(Entity) }
    }
}

impl std::fmt::Debug for Entity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}v{}", self.index(), self.generation())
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
pub(crate) struct Entities {
    slots: Vec<Slot>,
    free: Vec<u32>,
}

impl Entities {
    pub fn alloc(&mut self) -> Entity {
        if let Some(index) = self.free.pop() {
            return Entity::new(index, self.slots[index as usize].generation);
        }
        let index = self.slots.len() as u32;
        self.slots.push(Slot { generation: 1, loc: Location { table: DEAD, row: 0 } });
        Entity::new(index, 1)
    }

    pub fn location(&self, e: Entity) -> Option<Location> {
        let slot = self.slots.get(e.index() as usize)?;
        (slot.generation == e.generation() && slot.loc.table != DEAD).then_some(slot.loc)
    }

    /// Sets the location of a live (or just allocated) entity.
    pub fn set(&mut self, e: Entity, loc: Location) {
        self.slots[e.index() as usize].loc = loc;
    }

    pub fn set_row(&mut self, index: u32, row: u32) {
        self.slots[index as usize].loc.row = row;
    }

    pub fn free(&mut self, e: Entity) {
        let slot = &mut self.slots[e.index() as usize];
        slot.loc.table = DEAD;
        slot.generation = slot.generation.checked_add(1).unwrap_or(1);
        self.free.push(e.index());
    }
}
