use std::mem::MaybeUninit;
use std::sync::Arc;

use crate::entity::Allocator;
use crate::{
    BlobId, Bundle, ChannelId, Component, ComponentId, EcsError, Entity, FieldDesc, Registry,
    ScalarKind,
};

/// Reads a bundle from its recorded bytes, remaps its entity fields and inserts it.
type InsertFn = unsafe fn(&mut Registry, Entity, *const MaybeUninit<u8>, &[Entity]);

/// One recorded command. Byte ranges (`at`, `len`) point into the buffer's `bytes`.
enum Op {
    Insert {
        e: Entity,
        at: u32,
        run: InsertFn,
    },
    /// Components `parts[first..first + count]`, their bytes back to back from `at`.
    InsertRaw {
        e: Entity,
        first: u32,
        count: u32,
        at: u32,
    },
    Remove {
        e: Entity,
        id: fn(&Registry) -> Option<ComponentId>,
    },
    RemoveRaw {
        e: Entity,
        id: ComponentId,
    },
    Despawn(Entity),
    SetBlob {
        e: Entity,
        id: BlobId,
        at: u32,
        len: u32,
    },
    /// The `before` of the `Attach` that follows; kept apart so an op fits in 24 bytes.
    Before(Entity),
    Attach {
        child: Entity,
        parent: Entity,
    },
    Detach(Entity),
    /// The record's `record` bytes, then the payload, from `at`.
    Event {
        id: ChannelId,
        at: u32,
        record: u32,
        len: u32,
    },
}

const _: () = assert!(size_of::<Op>() <= 24);

/// Deferred structural changes, recorded as data and applied to the Registry in push order.
/// Created by [`Registry::commands`] (spawns get real ids at once) or by the parallel query runs
/// (spawns get provisional ids, replaced by real ones in chunk order when applied).
pub struct Commands {
    ops: Vec<Op>,
    bytes: Vec<MaybeUninit<u8>>,
    parts: Vec<(ComponentId, u32)>,
    /// `None` in a parallel buffer, which hands out provisional ids instead.
    alloc: Option<Arc<Allocator>>,
    provisional: u32,
}

impl Commands {
    pub(crate) fn new(alloc: Option<Arc<Allocator>>) -> Self {
        Commands {
            ops: Vec::new(),
            bytes: Vec::new(),
            parts: Vec::new(),
            alloc,
            provisional: 0,
        }
    }

    /// Appends `len` bytes from `src` and returns where they start.
    ///
    /// # Safety
    /// `src` must be readable for `len` bytes.
    #[inline]
    unsafe fn put(&mut self, src: *const u8, len: usize) -> u32 {
        let at = self.bytes.len();
        // SAFETY: the caller's contract; `MaybeUninit` bytes accept padding.
        let src = unsafe { std::slice::from_raw_parts(src as *const MaybeUninit<u8>, len) };
        self.bytes.extend_from_slice(src);
        at as u32
    }

    /// Spawns an entity with the bundle when the buffer is applied. The id is usable by other
    /// commands and in component fields and event records of this buffer right away.
    pub fn spawn<B: Bundle>(&mut self, bundle: B) -> Entity {
        let e = self.spawn_empty();
        self.insert(e, bundle);
        e
    }

    /// An entity that becomes live, without components, when the buffer is applied. From
    /// [`Registry::commands`] the id is real; in a parallel buffer it is provisional and only
    /// means that entity inside this buffer.
    pub fn spawn_empty(&mut self) -> Entity {
        match &self.alloc {
            Some(alloc) => alloc.reserve(),
            None => {
                self.provisional += 1;
                Entity::provisional(self.provisional - 1)
            }
        }
    }

    pub fn despawn(&mut self, e: Entity) {
        self.ops.push(Op::Despawn(e));
    }

    pub fn insert<B: Bundle>(&mut self, e: Entity, bundle: B) {
        let bundle = std::mem::ManuallyDrop::new(bundle);
        let at = match size_of::<B>() {
            0 => 0,
            // SAFETY: reads the bundle's own bytes; ownership moves into the buffer.
            size => unsafe { self.put(&*bundle as *const B as *const u8, size) },
        };
        self.ops.push(Op::Insert {
            e,
            at,
            run: insert_bundle::<B>,
        });
    }

    /// Inserts components from raw bytes when applied; applying panics if a slice is not its
    /// component's size or the id is not registered.
    pub fn insert_raw(&mut self, e: Entity, parts: &[(ComponentId, &[u8])]) {
        let first = self.parts.len() as u32;
        let at = self.bytes.len() as u32;
        for &(id, bytes) in parts {
            // SAFETY: a slice is readable for its length.
            unsafe { self.put(bytes.as_ptr(), bytes.len()) };
            self.parts.push((id, bytes.len() as u32));
        }
        self.ops.push(Op::InsertRaw {
            e,
            first,
            count: parts.len() as u32,
            at,
        });
    }

    pub fn remove<T: Component>(&mut self, e: Entity) {
        self.ops.push(Op::Remove {
            e,
            id: Registry::component_id::<T>,
        });
    }

    pub fn remove_raw(&mut self, e: Entity, id: ComponentId) {
        self.ops.push(Op::RemoveRaw { e, id });
    }

    pub fn set_blob(&mut self, e: Entity, id: BlobId, bytes: impl AsRef<[u8]>) {
        let bytes = bytes.as_ref();
        // SAFETY: a slice is readable for its length.
        let at = unsafe { self.put(bytes.as_ptr(), bytes.len()) };
        self.ops.push(Op::SetBlob {
            e,
            id,
            at,
            len: bytes.len() as u32,
        });
    }

    /// [`Registry::attach`] when applied. An entity despawned by then is skipped; applying panics
    /// if the edit would break the tree.
    pub fn attach(&mut self, child: Entity, parent: Entity, before: Option<Entity>) {
        if let Some(before) = before {
            self.ops.push(Op::Before(before));
        }
        self.ops.push(Op::Attach { child, parent });
    }

    /// [`Registry::detach`] when applied; a dead entity is skipped.
    pub fn detach(&mut self, e: Entity) {
        self.ops.push(Op::Detach(e));
    }

    /// Sends an event when applied; buffers applied in row order keep events in row order.
    /// Applying skips sends to a temporarily blocked channel. It panics for an unknown
    /// channel, a wrong record size or a payload beyond the channel's bound.
    pub fn send_event(&mut self, id: ChannelId, record: &[u8], payload: &[u8]) {
        // SAFETY: a slice is readable for its length.
        let at = unsafe { self.put(record.as_ptr(), record.len()) };
        unsafe { self.put(payload.as_ptr(), payload.len()) };
        self.ops.push(Op::Event {
            id,
            at,
            record: record.len() as u32,
            len: (record.len() + payload.len()) as u32,
        });
    }

    /// Recorded ops; an attach with a `before` records two.
    pub fn len(&self) -> usize {
        self.ops.len()
    }

    pub fn is_empty(&self) -> bool {
        self.ops.is_empty()
    }

    /// Applies the buffer; all its writes take one tick.
    pub fn apply(mut self, registry: &mut Registry) {
        registry.one_tick(|registry| {
            registry.flush_reserved();
            let ids = self.resolve(registry);
            self.run(registry, &ids);
        });
        self.bytes.clear();
        self.parts.clear();
        if self
            .alloc
            .as_ref()
            .is_some_and(|a| registry.owns_allocator(a))
        {
            registry.keep_spare_commands(self);
        }
    }

    /// Applies buffers in order as one tick. Provisional ids of every buffer get real ids
    /// first, in buffer order, so how the work was cut into buffers does not change them.
    pub fn apply_all(buffers: Vec<Commands>, registry: &mut Registry) {
        registry.one_tick(|registry| {
            registry.flush_reserved();
            let ids: Vec<Vec<Entity>> = buffers.iter().map(|c| c.resolve(registry)).collect();
            for (mut c, ids) in buffers.into_iter().zip(&ids) {
                c.run(registry, ids);
            }
        });
    }

    /// Spawns the entity behind each provisional id, in the order they were handed out.
    fn resolve(&self, registry: &mut Registry) -> Vec<Entity> {
        (0..self.provisional)
            .map(|_| registry.spawn_empty())
            .collect()
    }

    /// Applies and drains the ops.
    fn run(&mut self, registry: &mut Registry, ids: &[Entity]) {
        let real = |e: Entity| real_id(e, ids);
        let base = self.bytes.as_mut_ptr();
        // SAFETY (for every byte range below): ranges were written by the recording calls and
        // lie inside `bytes`, which is not resized while the ops run.
        let bytes = |at: u32, len: u32| unsafe {
            std::slice::from_raw_parts(base.add(at as usize) as *const u8, len as usize)
        };
        let mut before = None;
        for op in self.ops.drain(..) {
            match op {
                Op::Insert { e, at, run } => unsafe {
                    run(registry, real(e), base.add(at as usize), ids)
                },
                Op::InsertRaw {
                    e,
                    first,
                    count,
                    at,
                } => {
                    let mut parts = Vec::with_capacity(count as usize);
                    let mut at = at;
                    for &(id, len) in &self.parts[first as usize..(first + count) as usize] {
                        if !ids.is_empty()
                            && let Some(desc) = registry.component_desc(id)
                        {
                            unsafe { remap(&desc.fields, base.add(at as usize).cast(), ids) };
                        }
                        parts.push((id, bytes(at, len)));
                        at += len;
                    }
                    if let Err(err) = registry.insert_raw(real(e), &parts) {
                        panic!("cannot apply a queued insert: {err}");
                    }
                }
                Op::Remove { e, id } => {
                    if let Some(id) = id(registry) {
                        registry.remove_raw(real(e), id);
                    }
                }
                Op::RemoveRaw { e, id } => {
                    registry.remove_raw(real(e), id);
                }
                Op::Despawn(e) => {
                    registry.despawn(real(e));
                }
                Op::SetBlob { e, id, at, len } => {
                    registry.set_blob(real(e), id, bytes(at, len));
                }
                Op::Before(e) => before = Some(real(e)),
                Op::Attach { child, parent } => {
                    match registry.attach(real(child), real(parent), before.take()) {
                        Ok(()) | Err(EcsError::DeadEntity(_)) => {}
                        Err(e) => panic!("cannot apply a queued attach: {e}"),
                    }
                }
                Op::Detach(e) => {
                    let _ = registry.detach(real(e));
                }
                Op::Event {
                    id,
                    at,
                    record,
                    len,
                } => {
                    if !ids.is_empty()
                        && let Some(desc) = registry.channel_desc(id)
                    {
                        unsafe { remap(&desc.record.fields, base.add(at as usize).cast(), ids) };
                    }
                    let all = bytes(at, len);
                    let (record, payload) = all.split_at(record as usize);
                    match registry.send_event(id, record, payload) {
                        Ok(_) | Err(EcsError::ChannelSendDenied(_)) => {}
                        Err(e) => panic!("cannot send a queued event: {e}"),
                    }
                }
            }
        }
    }
}

/// The real id behind `e`: itself, or the entity its buffer spawned for a provisional id.
fn real_id(e: Entity, ids: &[Entity]) -> Entity {
    match e.provisional_index() {
        None => e,
        Some(i) => *ids
            .get(i)
            .expect("a provisional entity id was used outside the command buffer that made it"),
    }
}

/// Replaces provisional ids in the entity fields of a value at `base` laid out by `fields`.
///
/// # Safety
/// `base` must be writable for the extent of every field.
unsafe fn remap(fields: &[FieldDesc], base: *mut u8, ids: &[Entity]) {
    for f in fields.iter().filter(|f| f.kind == ScalarKind::Entity) {
        for k in 0..f.count as usize {
            // SAFETY: the field lies inside the value (descriptors are validated).
            unsafe {
                let p = base.add(f.offset as usize + 8 * k) as *mut u64;
                if let Some(e) = Entity::from_bits(p.read_unaligned()) {
                    p.write_unaligned(real_id(e, ids).to_bits());
                }
            }
        }
    }
}

/// # Safety
/// `src` must hold the bytes of a `B` recorded by [`Commands::insert`], read once.
unsafe fn insert_bundle<B: Bundle>(
    registry: &mut Registry,
    e: Entity,
    src: *const MaybeUninit<u8>,
    ids: &[Entity],
) {
    // SAFETY: the caller's contract.
    let mut bundle = unsafe { (src as *const B).read_unaligned() };
    if !ids.is_empty() {
        let (mut cids, mut ptrs) = (Vec::new(), Vec::new());
        B::component_ids(registry, &mut cids);
        bundle.ptrs(&mut ptrs);
        let start = &bundle as *const B as usize;
        let base = &mut bundle as *mut B as *mut u8;
        for (id, p) in cids.into_iter().zip(ptrs) {
            let fields = &registry.component_desc(id).unwrap().fields;
            // SAFETY: each component lies inside the bundle.
            unsafe { remap(fields, base.add(p as usize - start), ids) };
        }
    }
    registry.insert(e, bundle);
}
