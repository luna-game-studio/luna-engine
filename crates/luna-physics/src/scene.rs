//! A physics scene: the creation settings of bodies, soft bodies and the constraints between
//! them, which can be saved, restored and created in a world.

use std::collections::HashMap;

use crate::body::{Activation, BodyCreationSettings, BodyId};
use crate::constraints::AnyConstraintSettings;
use crate::math::Vec3A;
use crate::serialize::{
    GroupFilterToIdMap, IdToGroupFilterMap, IdToMaterialMap, MaterialToIdMap, RestoreError,
};
use crate::shape::{IdToShapeMap, ShapeToIdMap, scale_shape};
use crate::soft_body::{IdToSharedSettingsMap, SharedSettingsToIdMap, SoftBodyCreationSettings};
use crate::stream::{StreamIn, StreamOut};
use crate::world::PhysicsWorld;

/// Body index of a constraint attached to the world.
pub const FIXED_TO_WORLD: u32 = u32::MAX;

/// A constraint between two bodies of a scene, by index: rigid bodies first, then soft bodies
/// (the order [`PhysicsScene::create_bodies`] creates them in), or [`FIXED_TO_WORLD`].
#[derive(Clone, Debug)]
pub struct ConnectedConstraint {
    pub settings: AnyConstraintSettings,
    pub body1: u32,
    pub body2: u32,
}

#[derive(Clone, Debug, Default)]
pub struct PhysicsScene {
    pub bodies: Vec<BodyCreationSettings>,
    pub soft_bodies: Vec<SoftBodyCreationSettings>,
    pub constraints: Vec<ConnectedConstraint>,
}

impl PhysicsScene {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add_body(&mut self, body: BodyCreationSettings) {
        self.bodies.push(body);
    }

    pub fn add_soft_body(&mut self, soft_body: SoftBodyCreationSettings) {
        self.soft_bodies.push(soft_body);
    }

    pub fn add_constraint(
        &mut self,
        settings: impl Into<AnyConstraintSettings>,
        body1: u32,
        body2: u32,
    ) {
        self.constraints.push(ConnectedConstraint {
            settings: settings.into(),
            body1,
            body2,
        });
    }

    /// The scene of everything in `world`: every body as it is now (in slot order) and every
    /// constraint that can give its settings back (path constraints cannot).
    pub fn from_physics_world(world: &PhysicsWorld) -> Self {
        let mut scene = Self::new();
        let mut index = HashMap::from([(BodyId::INVALID, FIXED_TO_WORLD)]);
        for body in world.bodies().iter() {
            match body.soft_body_creation_settings() {
                Some(s) => scene.add_soft_body(s),
                None => {
                    index.insert(body.id(), scene.bodies.len() as u32);
                    scene.add_body(body.body_creation_settings());
                }
            }
        }
        for (_, c) in world.constraints().iter() {
            let (Some(&b1), Some(&b2)) = (index.get(&c.body1()), index.get(&c.body2())) else {
                continue;
            };
            if let Some(settings) = AnyConstraintSettings::from_constraint(c) {
                scene.add_constraint(settings, b1, b2);
            }
        }
        scene
    }

    /// Rebuilds the shape of every body whose shape hierarchy holds a scale a child cannot take
    /// (see [`scale_shape`]). Returns false when a shape could not be rebuilt.
    pub fn fix_invalid_scales(&mut self) -> bool {
        let mut success = true;
        for b in &mut self.bodies {
            if !b.shape.is_valid_scale(Vec3A::ONE) {
                match scale_shape(&b.shape, Vec3A::ONE) {
                    Ok(shape) => {
                        b.shape = shape;
                        b.shape_settings = None;
                    }
                    Err(_) => success = false,
                }
            }
        }
        success
    }

    /// Creates and adds every body (activated) and constraint. Returns false when not all
    /// bodies could be created, in which case no constraints are created.
    pub fn create_bodies(&self, world: &mut PhysicsWorld) -> bool {
        let mut ids = Vec::with_capacity(self.bodies.len() + self.soft_bodies.len());
        for b in &self.bodies {
            match world.create_body(b) {
                Some(id) => ids.push(id),
                None => break,
            }
        }
        if ids.len() == self.bodies.len() {
            for b in &self.soft_bodies {
                match world.create_soft_body(b) {
                    Some(id) => ids.push(id),
                    None => break,
                }
            }
        }
        let state = world.add_bodies_prepare(&ids);
        world.add_bodies_finalize(state, Activation::Activate);
        if ids.len() != self.bodies.len() + self.soft_bodies.len() {
            return false;
        }
        let id = |i: u32| {
            if i == FIXED_TO_WORLD {
                Some(BodyId::INVALID)
            } else {
                ids.get(i as usize).copied()
            }
        };
        for c in &self.constraints {
            if let (Some(b1), Some(b2)) = (id(c.body1), id(c.body2)) {
                world.create_constraint(&c.settings, b1, b2);
            }
        }
        true
    }

    /// Writes the scene; shapes, materials, group filters and shared soft body settings used
    /// by several bodies are written once.
    pub fn save_binary_state(&self, out: &mut dyn StreamOut) {
        let mut shapes = ShapeToIdMap::new();
        let mut materials = MaterialToIdMap::new();
        let mut group_filters = GroupFilterToIdMap::new();
        let mut shared = SharedSettingsToIdMap::new();
        out.write(&(self.bodies.len() as u32));
        for b in &self.bodies {
            b.save_with_children(out, &mut shapes, &mut materials, &mut group_filters);
        }
        out.write(&(self.constraints.len() as u32));
        for c in &self.constraints {
            c.settings.save_binary_state(out);
            out.write(&c.body1);
            out.write(&c.body2);
        }
        out.write(&(self.soft_bodies.len() as u32));
        for b in &self.soft_bodies {
            b.save_with_children(out, &mut shared, &mut materials, &mut group_filters);
        }
    }

    /// Reads a scene written by [`save_binary_state`](Self::save_binary_state).
    pub fn restore_from_binary_state(inp: &mut dyn StreamIn) -> Result<Self, RestoreError> {
        let mut shapes = IdToShapeMap::new();
        let mut materials = IdToMaterialMap::new();
        let mut group_filters = IdToGroupFilterMap::new();
        let mut shared = IdToSharedSettingsMap::new();
        let mut scene = Self::new();
        // Lengths only bound loops, never allocations: a corrupt one fails on the first
        // missing element.
        let len: u32 = inp.read_value();
        for _ in 0..len {
            scene
                .bodies
                .push(BodyCreationSettings::restore_with_children(
                    inp,
                    &mut shapes,
                    &mut materials,
                    &mut group_filters,
                )?);
        }
        let len: u32 = inp.read_value();
        for _ in 0..len {
            let settings = AnyConstraintSettings::restore_binary_state(inp)?;
            let body1 = inp.read_value();
            let body2 = inp.read_value();
            scene.add_constraint(settings, body1, body2);
        }
        let len: u32 = inp.read_value();
        for _ in 0..len {
            scene
                .soft_bodies
                .push(SoftBodyCreationSettings::restore_with_children(
                    inp,
                    &mut shared,
                    &mut materials,
                    &mut group_filters,
                )?);
        }
        if inp.is_failed() {
            return Err(RestoreError::new("Failed to read scene"));
        }
        Ok(scene)
    }
}

#[cfg(test)]
pub(crate) mod tests;
