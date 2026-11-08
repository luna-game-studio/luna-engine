use std::sync::Arc;

use crate::entity::Allocator;
use crate::{BlobId, Bundle, ChannelId, Component, EcsError, Entity, World};

type Op = Box<dyn FnOnce(&mut World) + Send>;

/// Deferred structural changes, applied to the World in push order. Created by
/// [`World::commands`].
pub struct Commands {
    ops: Vec<Op>,
    alloc: Arc<Allocator>,
}

impl Commands {
    pub(crate) fn new(alloc: Arc<Allocator>) -> Self {
        Commands {
            ops: Vec::new(),
            alloc,
        }
    }

    pub fn push(&mut self, op: impl FnOnce(&mut World) + Send + 'static) {
        self.ops.push(Box::new(op));
    }

    /// Reserves an entity now (the id is valid for other commands right away) and gives it
    /// the bundle when the buffer is applied. Ids reserved from parallel tasks depend on
    /// thread timing; the order in which commands are applied does not.
    pub fn spawn<B: Bundle>(&mut self, bundle: B) -> Entity {
        let e = self.alloc.reserve();
        self.insert(e, bundle);
        e
    }

    /// Reserves an entity that becomes live, without components, when the buffer is applied.
    pub fn spawn_empty(&mut self) -> Entity {
        self.alloc.reserve()
    }

    pub fn despawn(&mut self, e: Entity) {
        self.push(move |w| {
            w.despawn(e);
        });
    }

    pub fn insert<B: Bundle>(&mut self, e: Entity, bundle: B) {
        self.push(move |w| {
            w.insert(e, bundle);
        });
    }

    pub fn remove<T: Component>(&mut self, e: Entity) {
        self.push(move |w| {
            w.remove::<T>(e);
        });
    }

    pub fn set_blob(&mut self, e: Entity, id: BlobId, bytes: impl Into<Box<[u8]>>) {
        let bytes = bytes.into();
        self.push(move |w| {
            w.set_blob(e, id, bytes);
        });
    }

    /// [`World::attach`] when applied. An entity despawned by then is skipped; applying panics
    /// if the edit would break the tree.
    pub fn attach(&mut self, child: Entity, parent: Entity, before: Option<Entity>) {
        self.push(move |w| match w.attach(child, parent, before) {
            Ok(()) | Err(EcsError::DeadEntity(_)) => {}
            Err(e) => panic!("cannot apply a queued attach: {e}"),
        });
    }

    /// [`World::detach`] when applied; a dead entity is skipped.
    pub fn detach(&mut self, e: Entity) {
        self.push(move |w| {
            let _ = w.detach(e);
        });
    }

    /// Sends an event when applied; buffers applied in row order keep events in row order.
    /// Applying panics if the channel rejects the event (unknown channel, wrong record size,
    /// payload beyond the channel's bound).
    pub fn send_event(&mut self, id: ChannelId, record: &[u8], payload: &[u8]) {
        let split = record.len();
        let bytes: Box<[u8]> = [record, payload].concat().into();
        self.push(move |w| {
            let (record, payload) = bytes.split_at(split);
            if let Err(e) = w.send_event(id, record, payload) {
                panic!("cannot send a queued event: {e}");
            }
        });
    }

    pub(crate) fn allocator(&self) -> Arc<Allocator> {
        self.alloc.clone()
    }

    pub fn len(&self) -> usize {
        self.ops.len()
    }

    pub fn is_empty(&self) -> bool {
        self.ops.is_empty()
    }

    /// Applies the buffer; all its writes take one tick.
    pub fn apply(self, world: &mut World) {
        world.one_tick(|world| {
            world.flush_reserved();
            for op in self.ops {
                op(world);
            }
        });
    }
}
