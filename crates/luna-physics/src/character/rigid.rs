//! [`Character`]: a character simulated as a dynamic body that does not rotate. Cheap; meant for
//! simple AI. Call `post_simulation` after every world update to find the ground.

use std::ops::{Deref, DerefMut};

use crate::body::{
    Activation, AllowedDofs, Body, BodyCreationSettings, BodyFilter, BodyId, MotionType,
    OverrideMassProperties,
};
use crate::collision::{
    ActiveEdgeMode, BackFaceMode, CollideShapeCollector, CollideShapeResult, CollideShapeSettings,
    CollisionCollector, CollisionResult, DefaultShapeFilter,
};
use crate::layers::{DefaultBroadPhaseLayerFilter, DefaultObjectLayerFilter, ObjectLayer};
use crate::material::default_material;
use crate::math::{Affine3A, Quat, RVec3, Vec3A, to_rvec3, to_vec3a};
use crate::query::TransformedShape;
use crate::shape::{Shape, ShapeRef, SubShapeId};
use crate::world::PhysicsWorld;

use super::base::{CharacterBase, CharacterBaseSettings, GroundState};

/// Configuration of a [`Character`].
#[derive(Clone, Debug)]
pub struct CharacterSettings {
    pub base: CharacterBaseSettings,
    pub layer: ObjectLayer,
    pub mass: f32,
    pub friction: f32,
    pub gravity_factor: f32,
    /// Translation only by default: the character does not tip over.
    pub allowed_dofs: AllowedDofs,
}

impl CharacterSettings {
    pub fn new(shape: ShapeRef) -> Self {
        Self {
            base: CharacterBaseSettings::new(shape),
            layer: 0,
            mass: 80.0,
            friction: 0.2,
            gravity_factor: 1.0,
            allowed_dofs: AllowedDofs(
                AllowedDofs::TRANSLATION_X.0
                    | AllowedDofs::TRANSLATION_Y.0
                    | AllowedDofs::TRANSLATION_Z.0,
            ),
        }
    }
}

/// A character backed by a dynamic body; the application steers it through its velocity.
#[derive(Debug)]
pub struct Character {
    base: CharacterBase,
    body_id: BodyId,
    layer: ObjectLayer,
}

impl Deref for Character {
    type Target = CharacterBase;
    fn deref(&self) -> &CharacterBase {
        &self.base
    }
}

impl DerefMut for Character {
    fn deref_mut(&mut self) -> &mut CharacterBase {
        &mut self.base
    }
}

/// Skips the character's own body and sensors.
struct CharacterBodyFilter(BodyId);

impl BodyFilter for CharacterBodyFilter {
    fn should_collide(&self, id: BodyId) -> bool {
        id != self.0
    }
    fn should_collide_locked(&self, body: &Body) -> bool {
        !body.is_sensor()
    }
}

impl Character {
    /// Writes the ground state; the body is part of the world state.
    pub fn save_state(&self, out: &mut dyn crate::stream::StreamOut) {
        self.base.save_state(out);
    }

    pub fn restore_state(&mut self, inp: &mut dyn crate::stream::StreamIn) {
        self.base.restore_state(inp);
    }

    /// Creates the body (not yet in the world: call `add_to_physics_system`).
    pub fn new(
        settings: &CharacterSettings,
        position: RVec3,
        rotation: Quat,
        user_data: u64,
        world: &mut PhysicsWorld,
    ) -> Self {
        let base = CharacterBase::new(&settings.base);
        let mut s = BodyCreationSettings::new(
            base.shape.clone(),
            position,
            rotation,
            MotionType::Dynamic,
            settings.layer,
        );
        s.allowed_dofs = settings.allowed_dofs;
        s.enhanced_internal_edge_removal = settings.base.enhanced_internal_edge_removal;
        s.override_mass_properties = OverrideMassProperties::MassAndInertiaProvided;
        s.mass_properties_override.mass = settings.mass;
        s.friction = settings.friction;
        s.gravity_factor = settings.gravity_factor;
        s.user_data = user_data;
        let body_id = world.create_body(&s).unwrap_or(BodyId::INVALID);
        Self {
            base,
            body_id,
            layer: settings.layer,
        }
    }

    /// A character driving a body that already exists (one `new` made, recreated with its id),
    /// e.g. when a world is rebuilt from saved bodies. The ground state starts empty.
    pub fn from_body(settings: &CharacterSettings, body_id: BodyId) -> Self {
        Self {
            base: CharacterBase::new(&settings.base),
            body_id,
            layer: settings.layer,
        }
    }

    /// Removes (if added) and destroys the body.
    pub fn destroy(self, world: &mut PhysicsWorld) {
        world.remove_body(self.body_id);
        world.destroy_body(self.body_id);
    }

    pub fn add_to_physics_system(&self, world: &mut PhysicsWorld, activation: Activation) {
        world.add_body(self.body_id, activation);
    }

    pub fn remove_from_physics_system(&self, world: &mut PhysicsWorld) {
        world.remove_body(self.body_id);
    }

    pub fn activate(&self, world: &mut PhysicsWorld) {
        world.activate_body(self.body_id);
    }

    pub fn body_id(&self) -> BodyId {
        self.body_id
    }

    pub fn layer(&self) -> ObjectLayer {
        self.layer
    }

    pub fn set_layer(&mut self, layer: ObjectLayer, world: &mut PhysicsWorld) {
        self.layer = layer;
        world.set_object_layer(self.body_id, layer);
    }

    pub fn set_linear_and_angular_velocity(
        &self,
        linear: Vec3A,
        angular: Vec3A,
        world: &mut PhysicsWorld,
    ) {
        world.set_linear_and_angular_velocity(self.body_id, linear, angular);
    }

    pub fn linear_velocity(&self, world: &PhysicsWorld) -> Vec3A {
        world.linear_velocity(self.body_id)
    }

    pub fn set_linear_velocity(&self, velocity: Vec3A, world: &mut PhysicsWorld) {
        world.set_linear_velocity(self.body_id, velocity);
    }

    pub fn add_linear_velocity(&self, velocity: Vec3A, world: &mut PhysicsWorld) {
        world.add_linear_velocity(self.body_id, velocity);
    }

    /// An impulse at the center of mass.
    pub fn add_impulse(&self, impulse: Vec3A, world: &mut PhysicsWorld) {
        world.add_impulse(self.body_id, impulse);
    }

    pub fn position_and_rotation(&self, world: &PhysicsWorld) -> (RVec3, Quat) {
        world
            .body(self.body_id)
            .map_or((RVec3::ZERO, Quat::IDENTITY), |b| {
                (b.position(), b.rotation())
            })
    }

    pub fn set_position_and_rotation(
        &self,
        position: RVec3,
        rotation: Quat,
        activation: Activation,
        world: &mut PhysicsWorld,
    ) {
        world.set_position_and_rotation(self.body_id, position, rotation, activation);
    }

    pub fn position(&self, world: &PhysicsWorld) -> RVec3 {
        self.position_and_rotation(world).0
    }

    pub fn set_position(&self, position: RVec3, activation: Activation, world: &mut PhysicsWorld) {
        world.set_position(self.body_id, position, activation);
    }

    pub fn rotation(&self, world: &PhysicsWorld) -> Quat {
        self.position_and_rotation(world).1
    }

    pub fn set_rotation(&self, rotation: Quat, activation: Activation, world: &mut PhysicsWorld) {
        world.set_rotation(self.body_id, rotation, activation);
    }

    pub fn center_of_mass_position(&self, world: &PhysicsWorld) -> RVec3 {
        world
            .body(self.body_id)
            .map_or(RVec3::ZERO, |b| b.center_of_mass_position())
    }

    /// Body origin transform (translation in single precision).
    pub fn world_transform(&self, world: &PhysicsWorld) -> Affine3A {
        world
            .body(self.body_id)
            .map_or(Affine3A::IDENTITY, |b| b.world_transform())
    }

    pub fn transformed_shape(&self, world: &PhysicsWorld) -> Option<TransformedShape> {
        world.body(self.body_id).map(|b| b.transformed_shape())
    }

    /// Collides `shape` placed at `position` with the world (sensors and the character's own
    /// body excluded); hits are relative to `base_offset`.
    #[allow(clippy::too_many_arguments)]
    pub fn check_collision(
        &self,
        world: &PhysicsWorld,
        position: RVec3,
        rotation: Quat,
        movement_direction: Vec3A,
        max_separation_distance: f32,
        shape: &dyn Shape,
        base_offset: RVec3,
        collector: &mut CollideShapeCollector,
    ) {
        let com = position + to_rvec3(rotation * shape.center_of_mass());
        self.check_collision_com(
            world,
            com,
            rotation,
            movement_direction,
            max_separation_distance,
            shape,
            base_offset,
            collector,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn check_collision_com(
        &self,
        world: &PhysicsWorld,
        center_of_mass: RVec3,
        rotation: Quat,
        movement_direction: Vec3A,
        max_separation_distance: f32,
        shape: &dyn Shape,
        base_offset: RVec3,
        collector: &mut CollideShapeCollector,
    ) {
        let bp_filter = DefaultBroadPhaseLayerFilter::new(
            world.object_vs_broad_phase_layer_filter(),
            self.layer,
        );
        let object_filter =
            DefaultObjectLayerFilter::new(world.object_layer_pair_filter(), self.layer);
        let settings = CollideShapeSettings {
            max_separation_distance,
            active_edge_mode: ActiveEdgeMode::CollideOnlyWithActive,
            active_edge_movement_direction: movement_direction,
            back_face_mode: BackFaceMode::IgnoreBackFaces,
            ..Default::default()
        };
        let transform = Affine3A::from_rotation_translation(
            rotation,
            to_vec3a(center_of_mass - base_offset).into(),
        );
        world.narrow_phase_query().collide_shape(
            shape,
            Vec3A::ONE,
            &transform,
            &settings,
            base_offset,
            collector,
            &bp_filter,
            &object_filter,
            &CharacterBodyFilter(self.body_id),
            &DefaultShapeFilter,
        );
    }

    /// Finds the ground: the contact within `max_separation_distance` whose normal points up the
    /// most. Call after every world update.
    pub fn post_simulation(&mut self, max_separation_distance: f32, world: &PhysicsWorld) {
        let Some(body) = world.body(self.body_id) else {
            return;
        };
        let (position, rotation, velocity) =
            (body.position(), body.rotation(), body.linear_velocity());

        struct MostUp {
            up: Vec3A,
            base_offset: RVec3,
            best_dot: f32,
            body_id: BodyId,
            sub_shape_id: SubShapeId,
            position: RVec3,
            normal: Vec3A,
            early_out: f32,
        }
        impl CollisionCollector<CollideShapeResult> for MostUp {
            fn add_hit(&mut self, hit: &CollideShapeResult) {
                let normal = -hit.penetration_axis.normalize();
                let dot = normal.dot(self.up);
                if dot > self.best_dot {
                    self.body_id = hit.body_id2;
                    self.sub_shape_id = hit.sub_shape_id2;
                    self.position = self.base_offset + to_rvec3(hit.contact_point_on2);
                    self.normal = normal;
                    self.best_dot = dot;
                }
            }
            fn early_out_fraction(&self) -> f32 {
                self.early_out
            }
            fn reset_early_out_fraction(&mut self, fraction: f32) {
                self.early_out = fraction;
            }
        }
        let mut collector = MostUp {
            up: self.base.up,
            base_offset: position,
            best_dot: -f32::MAX,
            body_id: BodyId::INVALID,
            sub_shape_id: SubShapeId::EMPTY,
            position: RVec3::ZERO,
            normal: Vec3A::ZERO,
            early_out: CollideShapeResult::INITIAL_EARLY_OUT_FRACTION,
        };
        let shape = self.base.shape.clone();
        self.check_collision(
            world,
            position,
            rotation,
            velocity,
            max_separation_distance,
            &*shape,
            position,
            &mut collector,
        );

        let base = &mut self.base;
        base.ground_body_id = collector.body_id;
        base.ground_sub_shape_id = collector.sub_shape_id;
        base.ground_position = collector.position;
        base.ground_normal = collector.normal;
        match world.body(collector.body_id) {
            Some(ground) => {
                let local = rotation.inverse() * to_vec3a(base.ground_position - position);
                base.ground_state = if base.supporting_volume.signed_distance(local) > 0.0 {
                    GroundState::NotSupported
                } else if base.is_slope_too_steep(base.ground_normal) {
                    GroundState::OnSteepGround
                } else {
                    GroundState::OnGround
                };
                base.ground_material = ground.material(base.ground_sub_shape_id).clone();
                base.ground_velocity = ground.point_velocity(base.ground_position);
                base.ground_user_data = ground.user_data();
            }
            None => {
                base.ground_state = GroundState::InAir;
                base.ground_material = default_material().clone();
                base.ground_velocity = Vec3A::ZERO;
                base.ground_user_data = 0;
            }
        }
    }

    /// Switches the shape (e.g. to crouch). Unless `max_penetration_depth` is `f32::MAX`, the
    /// switch is refused when the new shape would penetrate something deeper than that.
    pub fn set_shape(
        &mut self,
        shape: ShapeRef,
        max_penetration_depth: f32,
        world: &mut PhysicsWorld,
    ) -> bool {
        if max_penetration_depth < f32::MAX {
            struct Blocked {
                max_penetration_depth: f32,
                had_collision: bool,
                early_out: f32,
            }
            impl CollisionCollector<CollideShapeResult> for Blocked {
                fn add_hit(&mut self, hit: &CollideShapeResult) {
                    if hit.penetration_depth > self.max_penetration_depth {
                        self.had_collision = true;
                        self.force_early_out();
                    }
                }
                fn early_out_fraction(&self) -> f32 {
                    self.early_out
                }
                fn reset_early_out_fraction(&mut self, fraction: f32) {
                    self.early_out = fraction;
                }
            }
            let Some(body) = world.body(self.body_id) else {
                return false;
            };
            // The new shape's center of mass, keeping the body origin in place.
            let com = body.center_of_mass_position()
                + to_rvec3(
                    body.rotation() * (shape.center_of_mass() - self.base.shape.center_of_mass()),
                );
            let (rotation, velocity, position) =
                (body.rotation(), body.linear_velocity(), body.position());
            let mut collector = Blocked {
                max_penetration_depth,
                had_collision: false,
                early_out: CollideShapeResult::INITIAL_EARLY_OUT_FRACTION,
            };
            self.check_collision_com(
                world,
                com,
                rotation,
                velocity,
                0.0,
                &*shape,
                position,
                &mut collector,
            );
            if collector.had_collision {
                return false;
            }
        }
        self.base.shape = shape.clone();
        world.set_shape(self.body_id, shape, false, Activation::Activate);
        true
    }

    /// The settings that recreate this character.
    pub fn character_settings(&self, world: &PhysicsWorld) -> CharacterSettings {
        let mut s = CharacterSettings::new(self.base.shape.clone());
        s.base.up = self.base.up;
        s.base.supporting_volume = self.base.supporting_volume;
        s.base.max_slope_angle = self.base.max_slope_angle();
        s.layer = self.layer;
        if let Some(body) = world.body(self.body_id) {
            s.base.enhanced_internal_edge_removal = body.enhanced_internal_edge_removal();
            s.friction = body.friction();
            if let Some(mp) = body.motion_properties() {
                s.mass = 1.0 / mp.inverse_mass();
                s.gravity_factor = mp.gravity_factor();
                s.allowed_dofs = mp.allowed_dofs();
            }
        }
        s
    }
}
