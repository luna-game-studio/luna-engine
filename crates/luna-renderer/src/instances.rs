//! The CPU side of the persistent GPU instance buffer: one slot per `MeshInstance` entity,
//! rewritten only when the entity changes.

use std::collections::HashMap;
use std::ops::Range;

use bytemuck::{Pod, Zeroable};
use luna_ecs::{Entity, QueryState, World};

use crate::{MeshInstance, Transform};

/// `mesh` of a free slot: no mesh, so the GPU instance cull skips it.
pub(crate) const NO_MESH: u32 = u32::MAX;

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Pod, Zeroable)]
pub(crate) struct InstanceGpu {
    pub world_from_local: [f32; 16],
    pub normal_from_local: [f32; 16],
    /// Where the instance was in the previous frame, which the HZB at the frame start shows.
    pub prev_world_from_local: [f32; 16],
    pub material: u32,
    pub max_scale: f32,
    pub mesh: u32,
    pub pad: u32,
}

type Changed = QueryState<(Entity, &'static Transform, &'static MeshInstance)>;

/// Instance slots and what changed since the last `sync`.
#[derive(Default)]
pub(crate) struct Instances {
    slots: HashMap<Entity, u32>,
    entities: Vec<Option<Entity>>,
    free: Vec<u32>,
    /// What the GPU buffer holds, slot by slot.
    shadow: Vec<InstanceGpu>,
    /// Slots whose previous transform differs from the current one: rewritten next frame.
    moved: Vec<u32>,
    /// Live instances per mesh index.
    per_mesh: Vec<u32>,
    /// Change queries over `Transform` and `MeshInstance`; `None` sees every instance as changed.
    queries: Option<(Changed, Changed)>,
}

impl Instances {
    /// Slots in use or freed; the GPU instance cull covers all of them.
    pub fn slot_count(&self) -> u32 {
        self.shadow.len() as u32
    }

    pub fn len(&self) -> u32 {
        self.slots.len() as u32
    }

    pub fn per_mesh(&self) -> &[u32] {
        &self.per_mesh
    }

    pub fn bytes(&self, slots: Range<u32>) -> &[u8] {
        bytemuck::cast_slice(&self.shadow[slots.start as usize..slots.end as usize])
    }

    /// Treats every instance as changed at the next `sync`, e.g. after the materials changed.
    pub fn invalidate(&mut self) {
        self.queries = None;
    }

    /// Updates the slots from the World; returns the slot ranges to upload.
    pub fn sync(&mut self, world: &mut World, material_count: u32) -> Vec<Range<u32>> {
        let mut dirty = vec![];
        // ECS has no removal events: look each slot's entity up.
        let (transform, mesh) = (
            world.register::<Transform>(),
            world.register::<MeshInstance>(),
        );
        for slot in 0..self.entities.len() as u32 {
            if let Some(e) = self.entities[slot as usize]
                && !(world.has(e, transform) && world.has(e, mesh))
            {
                self.release(e, slot);
                dirty.push(slot);
            }
        }
        // Instances that moved last frame: their previous transform catches up, unless they move
        // again below.
        for slot in std::mem::take(&mut self.moved) {
            let s = &mut self.shadow[slot as usize];
            if s.prev_world_from_local != s.world_from_local {
                s.prev_world_from_local = s.world_from_local;
                dirty.push(slot);
            }
        }
        let (mut by_transform, mut by_mesh) = self.queries.take().unwrap_or_else(|| {
            (
                world.query().changed::<Transform>(),
                world.query().changed::<MeshInstance>(),
            )
        });
        let mut changed = vec![];
        by_transform.for_each(world, |(e, t, m)| changed.push((e, *t, *m)));
        by_mesh.for_each(world, |(e, t, m)| changed.push((e, *t, *m)));
        self.queries = Some((by_transform, by_mesh));
        for (e, t, m) in changed {
            let world_from_local = t.world_from_local();
            let slot = match self.slots.get(&e) {
                Some(&slot) => {
                    self.count(self.shadow[slot as usize].mesh, false);
                    slot
                }
                None => self.allocate(e),
            };
            let old = &self.shadow[slot as usize];
            let prev = if old.mesh == NO_MESH {
                world_from_local.to_cols_array()
            } else {
                old.world_from_local
            };
            let instance = InstanceGpu {
                world_from_local: world_from_local.to_cols_array(),
                normal_from_local: world_from_local.inverse().transpose().to_cols_array(),
                prev_world_from_local: prev,
                material: if m.material < material_count {
                    m.material
                } else {
                    0
                },
                max_scale: t.max_scale(),
                mesh: m.mesh,
                pad: 0,
            };
            self.count(m.mesh, true);
            self.shadow[slot as usize] = instance;
            if instance.prev_world_from_local != instance.world_from_local {
                self.moved.push(slot);
            }
            dirty.push(slot);
        }
        ranges(dirty)
    }

    fn allocate(&mut self, e: Entity) -> u32 {
        let slot = self.free.pop().unwrap_or_else(|| {
            self.shadow.push(free_slot());
            self.entities.push(None);
            self.shadow.len() as u32 - 1
        });
        self.slots.insert(e, slot);
        self.entities[slot as usize] = Some(e);
        slot
    }

    fn release(&mut self, e: Entity, slot: u32) {
        self.slots.remove(&e);
        self.entities[slot as usize] = None;
        self.count(self.shadow[slot as usize].mesh, false);
        self.shadow[slot as usize] = free_slot();
        self.free.push(slot);
    }

    fn count(&mut self, mesh: u32, add: bool) {
        if mesh == NO_MESH {
            return;
        }
        if self.per_mesh.len() <= mesh as usize {
            self.per_mesh.resize(mesh as usize + 1, 0);
        }
        let n = &mut self.per_mesh[mesh as usize];
        *n = if add { *n + 1 } else { *n - 1 };
    }
}

fn free_slot() -> InstanceGpu {
    InstanceGpu {
        mesh: NO_MESH,
        ..InstanceGpu::zeroed()
    }
}

/// Sorted, merged runs of the given slots.
fn ranges(mut slots: Vec<u32>) -> Vec<Range<u32>> {
    slots.sort_unstable();
    slots.dedup();
    let mut out: Vec<Range<u32>> = vec![];
    for s in slots {
        match out.last_mut() {
            Some(r) if r.end == s => r.end += 1,
            _ => out.push(s..s + 1),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dirty_slots_merge_into_sorted_runs() {
        assert_eq!(ranges(vec![5, 1, 2, 2, 9, 3]), vec![1..4, 5..6, 9..10]);
        assert!(ranges(vec![]).is_empty());
    }
}
