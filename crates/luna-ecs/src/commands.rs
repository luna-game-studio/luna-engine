use crate::{Bundle, Component, Entity, World};

type Op = Box<dyn FnOnce(&mut World) + Send>;

/// Deferred structural changes, applied to the World in push order.
#[derive(Default)]
pub struct Commands {
    ops: Vec<Op>,
}

impl Commands {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&mut self, op: impl FnOnce(&mut World) + Send + 'static) {
        self.ops.push(Box::new(op));
    }

    pub fn spawn<B: Bundle>(&mut self, bundle: B) {
        self.push(move |w| {
            w.spawn(bundle);
        });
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

    pub fn len(&self) -> usize {
        self.ops.len()
    }

    pub fn is_empty(&self) -> bool {
        self.ops.is_empty()
    }

    pub fn apply(self, world: &mut World) {
        for op in self.ops {
            op(world);
        }
    }
}
