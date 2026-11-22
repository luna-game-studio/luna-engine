//! The CPU side of the persistent GPU instance buffer: one slot per `MeshInstance` entity,
//! rewritten only when the entity changes.

use std::collections::{HashMap, HashSet};
use std::ops::Range;

use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec4};
use luna_ecs::{ChangeFeed, ChangeLogKey, Disabled, Entity, Poll, Prefab, Registry};

use luna_scene::{GlobalTransform, InheritedVisibility, RenderTransform, render_pose};

use crate::{Highlight, MeshInstance, NoDecals};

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
    /// [`TAKES_NO_DECAL`] when the entity has `NoDecals`.
    pub flags: u32,
    pub highlight: [f32; 4],
}

/// `flags` of an instance no decal paints.
pub(crate) const TAKES_NO_DECAL: u32 = 1;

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
    /// Live instances per mesh slot.
    per_mesh: Vec<u32>,
    /// Live instances per material index: the index an instance names, the first of its slots.
    per_material: Vec<u32>,
    highlights: u32,
    /// Where the last sync stopped reading the change logs of `GlobalTransform`,
    /// `RenderTransform`, `InheritedVisibility`, `MeshInstance`, `NoDecals`, `Prefab` and
    /// `Disabled`; `None`
    /// makes the next sync look at every instance.
    feed: ChangeFeed,
    /// Entities the last sync looked at.
    pub scanned: u32,
}

impl Instances {
    pub(crate) fn highlighted(&self) -> bool {
        self.highlights != 0
    }

    pub(crate) fn entity(&self, slot: u32) -> Option<Entity> {
        self.entities.get(slot as usize).copied().flatten()
    }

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

    /// Whether a live instance names the material at `index`.
    pub fn uses_material(&self, index: u32) -> bool {
        self.per_material
            .get(index as usize)
            .is_some_and(|&n| n > 0)
    }

    /// Clears `wanted`, by material index, for each material an instance inside one of
    /// `views` (the planes of `frustum_planes`) names: the GPU instance cull's sphere test
    /// against the frustum. `bounds` is a mesh slot's mesh-space sphere.
    // shortcut: while a wanted material has no instance in view, every instance slot is read
    // every frame (0.1 to 0.4 ms for 100,000 slots, 2 to 3 ms for a million); the cull on the
    // GPU already knows what is drawn, hidden things left out, so once it reports that to the
    // CPU this goes.
    pub fn find_drawn(
        &self,
        bounds: impl Fn(u32) -> [f32; 4],
        views: &[[Vec4; 5]],
        wanted: &mut [bool],
    ) {
        let mut left = wanted.iter().filter(|w| **w).count();
        for i in &self.shadow {
            if left == 0 {
                return;
            }
            if i.mesh == NO_MESH || wanted.get(i.material as usize) != Some(&true) {
                continue;
            }
            let sphere = Vec4::from_array(bounds(i.mesh));
            let center =
                Mat4::from_cols_array(&i.world_from_local).transform_point3(sphere.truncate());
            let radius = sphere.w * i.max_scale;
            let inside = |planes: &[Vec4; 5]| {
                (planes.iter()).all(|p| p.truncate().dot(center) + p.w >= -radius)
            };
            if views.iter().any(inside) {
                wanted[i.material as usize] = false;
                left -= 1;
            }
        }
    }

    pub fn bytes(&self, slots: Range<u32>) -> &[u8] {
        bytemuck::cast_slice(&self.shadow[slots.start as usize..slots.end as usize])
    }

    /// Treats every instance as changed at the next `sync`, e.g. after meshes or material
    /// indices changed.
    pub fn invalidate(&mut self) {
        self.feed = ChangeFeed::default();
    }

    /// Entities whose pose, visibility, tags, `MeshInstance` or `NoDecals` changed, was removed or despawned since
    /// the last sync, each once; every instance and every slot's entity when the change logs
    /// cannot tell.
    fn changed(&mut self, registry: &mut Registry) -> Vec<Entity> {
        match self.feed.poll(registry, |w| {
            [
                w.register::<GlobalTransform>(),
                w.register::<RenderTransform>(),
                w.register::<InheritedVisibility>(),
                w.register::<MeshInstance>(),
                w.register::<NoDecals>(),
                w.register::<Highlight>(),
                w.register::<Prefab>(),
                w.register::<Disabled>(),
            ]
            .map(ChangeLogKey::Component)
            .to_vec()
        }) {
            Poll::Changed(changed) => changed,
            Poll::Nothing => Vec::new(),
            Poll::Missed => {
                let mut all: Vec<Entity> = self.entities.iter().flatten().copied().collect();
                registry
                    .query::<(Entity, &GlobalTransform, &MeshInstance)>()
                    .for_each(registry, |(e, _, _)| all.push(e));
                // An instance that has a slot is in both lists.
                let mut seen = HashSet::with_capacity(all.len());
                all.retain(|e| seen.insert(*e));
                all
            }
        }
    }

    /// Updates the slots from the Registry; returns the slot ranges to upload. `resolve` gives an
    /// instance's mesh slot and material index; one without a mesh slot is not drawn.
    pub fn sync(
        &mut self,
        registry: &mut Registry,
        resolve: impl Fn(&MeshInstance) -> Option<(u32, u32)>,
    ) -> Vec<Range<u32>> {
        let mut dirty = vec![];
        // Instances that moved last frame: their previous transform catches up, unless they move
        // again below.
        for slot in std::mem::take(&mut self.moved) {
            let s = &mut self.shadow[slot as usize];
            if s.prev_world_from_local != s.world_from_local {
                s.prev_world_from_local = s.world_from_local;
                dirty.push(slot);
            }
        }
        let changed = self.changed(registry);
        self.scanned = changed.len() as u32;
        for e in changed {
            // Prefabs and disabled entities are data, not part of the scene.
            let visible = registry
                .get::<InheritedVisibility>(e)
                .is_none_or(|v| v.visible)
                && registry.get::<Prefab>(e).is_none()
                && registry.get::<Disabled>(e).is_none();
            let resolved = registry.get::<MeshInstance>(e).and_then(&resolve);
            let (Some(t), Some((mesh, material)), true) =
                (render_pose(registry, e), resolved, visible)
            else {
                if let Some(&slot) = self.slots.get(&e) {
                    self.release(e, slot);
                    dirty.push(slot);
                }
                continue;
            };
            let world_from_local = t.world_from_local();
            let slot = match self.slots.get(&e) {
                Some(&slot) => {
                    self.count(slot, false);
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
                material,
                max_scale: t.max_scale(),
                mesh,
                flags: match registry.get::<NoDecals>(e) {
                    Some(_) => TAKES_NO_DECAL,
                    None => 0,
                },
                highlight: registry.get::<Highlight>(e).map_or([0.0; 4], |h| h.color),
            };
            self.shadow[slot as usize] = instance;
            self.count(slot, true);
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
        self.count(slot, false);
        self.shadow[slot as usize] = free_slot();
        self.free.push(slot);
    }

    /// Counts the instance in `slot` in or out of its mesh's and its material's instances.
    fn count(&mut self, slot: u32, add: bool) {
        let InstanceGpu {
            mesh,
            material,
            highlight,
            ..
        } = self.shadow[slot as usize];
        if mesh == NO_MESH {
            return;
        }
        if highlight[3] > 0.0 {
            self.highlights = if add {
                self.highlights + 1
            } else {
                self.highlights - 1
            };
        }
        for (counts, index) in [
            (&mut self.per_mesh, mesh),
            (&mut self.per_material, material),
        ] {
            if counts.len() <= index as usize {
                counts.resize(index as usize + 1, 0);
            }
            let n = &mut counts[index as usize];
            *n = if add { *n + 1 } else { *n - 1 };
        }
    }
}

fn free_slot() -> InstanceGpu {
    InstanceGpu {
        mesh: NO_MESH,
        ..InstanceGpu::zeroed()
    }
}

/// Sorted, merged runs of the given slots.
pub(crate) fn ranges(mut slots: Vec<u32>) -> Vec<Range<u32>> {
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
