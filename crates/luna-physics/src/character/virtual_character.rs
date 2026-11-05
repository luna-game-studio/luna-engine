//! [`CharacterVirtual`]: a character that is not a body. It moves by collide and slide: gather
//! the contacts around the shape, solve a small velocity problem against the contact planes,
//! sweep along the result, repeat.

use std::collections::BTreeMap;
use std::ops::{Deref, DerefMut};
use std::sync::Arc;

use crate::body::{Activation, Body, BodyCreationSettings, BodyFilter, BodyId, MotionType};
use crate::collision::{
    ActiveEdgeMode, BackFaceMode, CollideShapeCollector, CollideShapeResult, CollideShapeSettings,
    CollisionCollector, CollisionResult, ShapeCast, ShapeCastResult, ShapeCastSettings,
    ShapeFilter,
};
use crate::debug::{CharacterTrace, CharacterVirtualTraceSettings, Color, DebugRenderer};
use crate::geometry::{
    AddConvexRadius, ConvexObject, GjkClosestPoint, Plane, PolygonConvexSupport,
};
use crate::layers::{
    BroadPhaseLayerFilter, DefaultBroadPhaseLayerFilter, DefaultObjectLayerFilter, NoFilter,
    ObjectLayer, ObjectLayerFilter,
};
use crate::material::default_material;
use crate::math::{Affine3A, Quat, RVec3, Real, Vec3A, is_near_zero, square, to_rvec3, to_vec3a};
use crate::query::TransformedShape;
use crate::settings::DEFAULT_COLLISION_TOLERANCE;
use crate::shape::{
    DecoratedShape, RotatedTranslatedShape, ScaledShape, Shape, ShapeRef, ShapeType,
    SubShapeIdCreator, SupportMode, SupportingFace,
};
use crate::world::PhysicsWorld;

use super::base::{CharacterBase, CharacterBaseSettings, GroundState, NO_MAX_SLOPE_ANGLE};
use super::contact::{
    CharacterCollector, CharacterContact, CharacterContactKey, CharacterContactListener,
    CharacterContactSettings, CharacterId, CharacterVsCharacterCollision, OtherCharacter,
};

/// Configuration of a [`CharacterVirtual`].
#[derive(Clone, Debug)]
pub struct CharacterVirtualSettings {
    pub base: CharacterBaseSettings,
    /// Sorts contacts deterministically and names the character in removal callbacks.
    pub id: CharacterId,
    /// Mass (kg); pushes down what the character stands on.
    pub mass: f32,
    /// Max force (N) with which the character pushes other bodies.
    pub max_strength: f32,
    /// Extra offset of the shape in character space.
    pub shape_offset: Vec3A,
    /// With `CollideWithBackFaces` the character cannot pass through back facing triangles.
    pub back_face_mode: BackFaceMode,
    /// How far around the shape to look for contacts. Too small gets the character stuck, too
    /// large causes ghost collisions.
    pub predictive_contact_distance: f32,
    pub max_collision_iterations: u32,
    pub max_constraint_iterations: u32,
    /// Stop when less than this much time is left to simulate.
    pub min_time_remaining: f32,
    /// How far the character may penetrate geometry.
    pub collision_tolerance: f32,
    /// Distance the character keeps from geometry, so sweeps rarely hit anything.
    pub character_padding: f32,
    /// Max hits collected per collision check.
    pub max_num_hits: u32,
    /// Cosine of the max angle between normals of hits that may be merged when there are too
    /// many hits (-1 turns merging off).
    pub hit_reduction_cos_max_angle: f32,
    /// How much of a penetration is resolved per update (0 none, 1 all).
    pub penetration_recovery_speed: f32,
    /// Optional kinematic body that follows the character, so queries, sensors and linear cast
    /// bodies see it.
    pub inner_body_shape: Option<ShapeRef>,
    /// Id for the inner body (for determinism); invalid picks the next free one.
    pub inner_body_id_override: BodyId,
    pub inner_body_layer: ObjectLayer,
}

impl CharacterVirtualSettings {
    /// Defaults with a fresh [`CharacterId`].
    pub fn new(shape: ShapeRef) -> Self {
        Self {
            base: CharacterBaseSettings::new(shape),
            id: CharacterId::next(),
            mass: 70.0,
            max_strength: 100.0,
            shape_offset: Vec3A::ZERO,
            back_face_mode: BackFaceMode::CollideWithBackFaces,
            predictive_contact_distance: 0.1,
            max_collision_iterations: 5,
            max_constraint_iterations: 15,
            min_time_remaining: 1.0e-4,
            collision_tolerance: 1.0e-3,
            character_padding: 0.02,
            max_num_hits: 256,
            hit_reduction_cos_max_angle: 0.999,
            penetration_recovery_speed: 1.0,
            inner_body_shape: None,
            inner_body_id_override: BodyId::INVALID,
            inner_body_layer: 0,
        }
    }
}

/// Settings of [`CharacterVirtual::extended_update`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ExtendedUpdateSettings {
    /// Stick to floor step down (zero turns it off).
    pub stick_to_floor_step_down: Vec3A,
    /// Stair step up (zero turns stair walking off).
    pub walk_stairs_step_up: Vec3A,
    /// Min step forward when walking stairs (the direction follows the velocity).
    pub walk_stairs_min_step_forward: f32,
    /// Step forward used to test for a walkable floor after hitting the side of a step.
    pub walk_stairs_step_forward_test: f32,
    /// Cosine of the max angle between the horizontal ground normal and the forward direction
    /// for which the stair test turns towards the contact normal.
    pub walk_stairs_cos_angle_forward_contact: f32,
    /// Extra step down after a stair step.
    pub walk_stairs_step_down_extra: Vec3A,
}

impl Default for ExtendedUpdateSettings {
    fn default() -> Self {
        Self {
            stick_to_floor_step_down: Vec3A::new(0.0, -0.5, 0.0),
            walk_stairs_step_up: Vec3A::new(0.0, 0.4, 0.0),
            walk_stairs_min_step_forward: 0.02,
            walk_stairs_step_forward_test: 0.15,
            walk_stairs_cos_angle_forward_contact: crate::math::cos(75.0_f32.to_radians()),
            walk_stairs_step_down_extra: Vec3A::ZERO,
        }
    }
}

/// Layer filters of a character query.
#[derive(Clone, Copy)]
pub enum LayerFilters<'a> {
    /// The world's default filters for an object in this layer.
    Layer(ObjectLayer),
    Custom {
        broad_phase: &'a dyn BroadPhaseLayerFilter,
        object: &'a dyn ObjectLayerFilter,
    },
}

/// What a character collides with: layers, bodies, sub shapes and other characters.
#[derive(Clone, Copy)]
pub struct CollideWith<'a> {
    pub layers: LayerFilters<'a>,
    pub body_filter: &'a dyn BodyFilter,
    pub shape_filter: &'a dyn ShapeFilter,
    /// Other characters (characters are not in the broadphase).
    pub characters: Option<&'a dyn CharacterVsCharacterCollision>,
}

impl<'a> CollideWith<'a> {
    /// Everything the world lets an object in `layer` collide with.
    pub fn layer(layer: ObjectLayer) -> Self {
        Self {
            layers: LayerFilters::Layer(layer),
            body_filter: &NoFilter,
            shape_filter: &crate::collision::DefaultShapeFilter,
            characters: None,
        }
    }

    /// Also collides with these characters.
    pub fn with_characters(mut self, characters: &'a dyn CharacterVsCharacterCollision) -> Self {
        self.characters = Some(characters);
        self
    }

    fn with_layers<R>(
        &self,
        world: &PhysicsWorld,
        f: impl FnOnce(&dyn BroadPhaseLayerFilter, &dyn ObjectLayerFilter) -> R,
    ) -> R {
        match self.layers {
            LayerFilters::Layer(layer) => f(
                &DefaultBroadPhaseLayerFilter::new(
                    world.object_vs_broad_phase_layer_filter(),
                    layer,
                ),
                &DefaultObjectLayerFilter::new(world.object_layer_pair_filter(), layer),
            ),
            LayerFilters::Custom {
                broad_phase,
                object,
            } => f(broad_phase, object),
        }
    }
}

/// Skips one body, then asks another filter.
struct IgnoreBodyThen<'a> {
    ignore: BodyId,
    then: &'a dyn BodyFilter,
}

impl BodyFilter for IgnoreBodyThen<'_> {
    fn should_collide(&self, id: BodyId) -> bool {
        id != self.ignore && self.then.should_collide(id)
    }
    fn should_collide_locked(&self, body: &Body) -> bool {
        self.then.should_collide_locked(body)
    }
}

/// A plane the character may not move through, made from a contact.
#[derive(Clone, Copy, Debug)]
struct Constraint {
    /// Index of the contact it was made from.
    contact: usize,
    /// Time of impact (negative when penetrating).
    toi: f32,
    /// Velocity of the contact along the normal (negative when separating).
    projected_velocity: f32,
    /// Velocity of the contact, plus a velocity that resolves penetration.
    linear_velocity: Vec3A,
    /// How far the character can move from the origin.
    plane: Plane,
    is_steep_slope: bool,
}

#[derive(Clone, Copy, Debug, Default)]
struct ListenerContactValue {
    settings: CharacterContactSettings,
    count: u32,
}

/// A character that moves by collision checks only. It is not in the broadphase (give it an inner
/// body to be seen by queries), so the application updates it, usually once per frame after
/// the world update.
pub struct CharacterVirtual {
    base: CharacterBase,
    id: CharacterId,
    listener: Option<Arc<dyn CharacterContactListener>>,
    back_face_mode: BackFaceMode,
    predictive_contact_distance: f32,
    max_collision_iterations: u32,
    max_constraint_iterations: u32,
    min_time_remaining: f32,
    collision_tolerance: f32,
    character_padding: f32,
    max_num_hits: u32,
    hit_reduction_cos_max_angle: f32,
    penetration_recovery_speed: f32,
    enhanced_internal_edge_removal: bool,
    mass: f32,
    max_strength: f32,
    shape_offset: Vec3A,
    /// Position of the base (not the center of mass).
    position: RVec3,
    rotation: Quat,
    linear_velocity: Vec3A,
    active_contacts: Vec<CharacterContact>,
    tracking_contact_changes: u32,
    /// Contacts as the listener has seen them.
    listener_contacts: BTreeMap<CharacterContactKey, ListenerContactValue>,
    last_delta_time: f32,
    max_hits_exceeded: bool,
    user_data: u64,
    inner_body_id: BodyId,
    /// What the character draws while it moves, when turned on.
    pub(crate) trace: Option<Box<CharacterTrace>>,
}

impl Deref for CharacterVirtual {
    type Target = CharacterBase;
    fn deref(&self) -> &CharacterBase {
        &self.base
    }
}

impl DerefMut for CharacterVirtual {
    fn deref_mut(&mut self) -> &mut CharacterBase {
        &mut self.base
    }
}

impl CharacterVirtual {
    /// A character at `position`; creates and adds its inner body when the settings ask for one.
    pub fn new(
        settings: &CharacterVirtualSettings,
        position: RVec3,
        rotation: Quat,
        user_data: u64,
        world: &mut PhysicsWorld,
    ) -> Self {
        assert!(settings.id.is_valid(), "a character needs a valid id");
        let mut character = Self {
            base: CharacterBase::new(&settings.base),
            id: settings.id,
            listener: None,
            back_face_mode: settings.back_face_mode,
            predictive_contact_distance: settings.predictive_contact_distance,
            max_collision_iterations: settings.max_collision_iterations,
            max_constraint_iterations: settings.max_constraint_iterations,
            min_time_remaining: settings.min_time_remaining,
            collision_tolerance: settings.collision_tolerance,
            character_padding: settings.character_padding,
            max_num_hits: settings.max_num_hits,
            hit_reduction_cos_max_angle: settings.hit_reduction_cos_max_angle,
            penetration_recovery_speed: settings.penetration_recovery_speed,
            enhanced_internal_edge_removal: settings.base.enhanced_internal_edge_removal,
            mass: settings.mass,
            max_strength: settings.max_strength,
            shape_offset: settings.shape_offset,
            position,
            rotation,
            linear_velocity: Vec3A::ZERO,
            active_contacts: Vec::new(),
            tracking_contact_changes: 0,
            listener_contacts: BTreeMap::new(),
            last_delta_time: 1.0 / 60.0,
            max_hits_exceeded: false,
            user_data,
            inner_body_id: BodyId::INVALID,
            trace: None,
        };
        if let Some(shape) = &settings.inner_body_shape {
            let mut s = BodyCreationSettings::new(
                shape.clone(),
                character.inner_body_position(),
                rotation,
                MotionType::Kinematic,
                settings.inner_body_layer,
            );
            // Sleeping would stop sensor callbacks.
            s.allow_sleeping = false;
            s.user_data = user_data;
            let id = if settings.inner_body_id_override.is_valid() {
                world.create_body_with_id(settings.inner_body_id_override, &s)
            } else {
                world.create_body(&s)
            };
            if let Some(id) = id {
                character.inner_body_id = id;
                world.add_body(id, Activation::Activate);
            }
        }
        character
    }

    /// Removes and destroys the inner body (if any) and drops the character.
    pub fn destroy(self, world: &mut PhysicsWorld) {
        if self.inner_body_id.is_valid() {
            world.remove_body(self.inner_body_id);
            world.destroy_body(self.inner_body_id);
        }
    }

    pub fn id(&self) -> CharacterId {
        self.id
    }

    pub fn set_listener(&mut self, listener: Option<Arc<dyn CharacterContactListener>>) {
        self.listener = listener;
    }

    pub fn listener(&self) -> Option<&Arc<dyn CharacterContactListener>> {
        self.listener.as_ref()
    }

    pub fn linear_velocity(&self) -> Vec3A {
        self.linear_velocity
    }

    pub fn set_linear_velocity(&mut self, velocity: Vec3A) {
        self.linear_velocity = velocity;
    }

    /// Position of the base of the character.
    pub fn position(&self) -> RVec3 {
        self.position
    }

    /// Teleports the character (and its inner body).
    pub fn set_position(&mut self, position: RVec3, world: &mut PhysicsWorld) {
        self.position = position;
        self.update_inner_body_transform(world);
    }

    pub fn rotation(&self) -> Quat {
        self.rotation
    }

    pub fn set_rotation(&mut self, rotation: Quat, world: &mut PhysicsWorld) {
        self.rotation = rotation;
        self.update_inner_body_transform(world);
    }

    /// Center of mass of the shape, padding included.
    pub fn center_of_mass_position(&self) -> RVec3 {
        self.position
            + to_rvec3(
                self.rotation * (self.shape_offset + self.base.shape.center_of_mass())
                    + self.character_padding * self.base.up,
            )
    }

    pub fn mass(&self) -> f32 {
        self.mass
    }

    pub fn set_mass(&mut self, mass: f32) {
        self.mass = mass;
    }

    pub fn max_strength(&self) -> f32 {
        self.max_strength
    }

    pub fn set_max_strength(&mut self, max_strength: f32) {
        self.max_strength = max_strength;
    }

    pub fn penetration_recovery_speed(&self) -> f32 {
        self.penetration_recovery_speed
    }

    pub fn set_penetration_recovery_speed(&mut self, speed: f32) {
        self.penetration_recovery_speed = speed;
    }

    pub fn enhanced_internal_edge_removal(&self) -> bool {
        self.enhanced_internal_edge_removal
    }

    pub fn set_enhanced_internal_edge_removal(&mut self, on: bool) {
        self.enhanced_internal_edge_removal = on;
    }

    pub fn character_padding(&self) -> f32 {
        self.character_padding
    }

    pub fn max_num_hits(&self) -> u32 {
        self.max_num_hits
    }

    pub fn set_max_num_hits(&mut self, max_hits: u32) {
        self.max_num_hits = max_hits;
    }

    pub fn hit_reduction_cos_max_angle(&self) -> f32 {
        self.hit_reduction_cos_max_angle
    }

    pub fn set_hit_reduction_cos_max_angle(&mut self, cos_max_angle: f32) {
        self.hit_reduction_cos_max_angle = cos_max_angle;
    }

    /// The last collision check found more than `max_num_hits` hits and had to drop some:
    /// the geometry here is too complex for the hit budget.
    pub fn max_hits_exceeded(&self) -> bool {
        self.max_hits_exceeded
    }

    pub fn shape_offset(&self) -> Vec3A {
        self.shape_offset
    }

    /// Moves the shape within the character (this can teleport it into collision).
    pub fn set_shape_offset(&mut self, offset: Vec3A, world: &mut PhysicsWorld) {
        self.shape_offset = offset;
        self.update_inner_body_transform(world);
    }

    pub fn user_data(&self) -> u64 {
        self.user_data
    }

    /// Sets the user data of the character and its inner body.
    pub fn set_user_data(&mut self, user_data: u64, world: &mut PhysicsWorld) {
        self.user_data = user_data;
        if self.inner_body_id.is_valid() {
            world.set_user_data(self.inner_body_id, user_data);
        }
    }

    /// The inner body, or invalid.
    pub fn inner_body_id(&self) -> BodyId {
        self.inner_body_id
    }

    /// Contacts found by the last operation; only those with `had_collision` are touching.
    pub fn active_contacts(&self) -> &[CharacterContact] {
        &self.active_contacts
    }

    /// Touches or touched `body` in the last operation.
    pub fn has_collided_with(&self, body: BodyId) -> bool {
        self.active_contacts
            .iter()
            .any(|c| c.had_collision && c.body_b == body)
    }

    /// Touches or touched the character `id` in the last operation.
    pub fn has_collided_with_character(&self, id: CharacterId) -> bool {
        self.active_contacts
            .iter()
            .any(|c| c.had_collision && c.character_id_b == id)
    }

    /// The character's volume placed in the world (with the inner body's id).
    pub fn transformed_shape(&self) -> TransformedShape {
        TransformedShape::new(
            self.center_of_mass_position(),
            self.rotation,
            self.base.shape.clone(),
            self.inner_body_id,
            SubShapeIdCreator::new(),
        )
    }

    /// The settings that recreate this character.
    pub fn character_virtual_settings(&self, world: &PhysicsWorld) -> CharacterVirtualSettings {
        let mut s = CharacterVirtualSettings::new(self.base.shape.clone());
        s.base.up = self.base.up;
        s.base.supporting_volume = self.base.supporting_volume;
        s.base.max_slope_angle = self.base.max_slope_angle();
        s.base.enhanced_internal_edge_removal = self.enhanced_internal_edge_removal;
        s.id = self.id;
        s.mass = self.mass;
        s.max_strength = self.max_strength;
        s.shape_offset = self.shape_offset;
        s.back_face_mode = self.back_face_mode;
        s.predictive_contact_distance = self.predictive_contact_distance;
        s.max_collision_iterations = self.max_collision_iterations;
        s.max_constraint_iterations = self.max_constraint_iterations;
        s.min_time_remaining = self.min_time_remaining;
        s.collision_tolerance = self.collision_tolerance;
        s.character_padding = self.character_padding;
        s.max_num_hits = self.max_num_hits;
        s.hit_reduction_cos_max_angle = self.hit_reduction_cos_max_angle;
        s.penetration_recovery_speed = self.penetration_recovery_speed;
        if let Some(body) = world.body(self.inner_body_id) {
            s.inner_body_shape = Some(body.shape().clone());
            s.inner_body_id_override = body.id();
            s.inner_body_layer = body.object_layer();
        }
        s
    }

    /// Center of mass placement of `shape` at `position` (without the padding correction of the
    /// distances, with the padding offset along up).
    pub(crate) fn center_of_mass_at(
        &self,
        position: RVec3,
        rotation: Quat,
        shape: &dyn Shape,
    ) -> RVec3 {
        position
            + to_rvec3(
                rotation * (self.shape_offset + shape.center_of_mass())
                    + self.character_padding * self.base.up,
            )
    }

    fn inner_body_position(&self) -> RVec3 {
        self.position
            + to_rvec3(self.rotation * self.shape_offset + self.character_padding * self.base.up)
    }

    /// Moves the inner body to the character.
    pub fn update_inner_body_transform(&self, world: &mut PhysicsWorld) {
        if self.inner_body_id.is_valid() {
            world.set_position_and_rotation(
                self.inner_body_id,
                self.inner_body_position(),
                self.rotation,
                Activation::DontActivate,
            );
        }
    }

    /// Changes the shape of the inner body (call after a successful `set_shape`).
    pub fn set_inner_body_shape(&self, shape: ShapeRef, world: &mut PhysicsWorld) {
        world.set_shape(self.inner_body_id, shape, false, Activation::DontActivate);
    }

    fn adjusted_body_velocity(&self, body: &Body) -> (Vec3A, Vec3A) {
        let (mut linear, mut angular) = if body.is_static() {
            (Vec3A::ZERO, Vec3A::ZERO)
        } else {
            (body.linear_velocity(), body.angular_velocity())
        };
        if let Some(listener) = &self.listener {
            listener.on_adjust_body_velocity(self, body, &mut linear, &mut angular);
        }
        (linear, angular)
    }

    /// Velocity the character needs to follow a body rotating around `center_of_mass`: point
    /// velocity times dt traces a tangent, not the arc, and would drift outwards.
    fn character_ground_velocity(
        &self,
        center_of_mass: RVec3,
        linear_velocity: Vec3A,
        angular_velocity: Vec3A,
        dt: f32,
    ) -> Vec3A {
        let len_sq = angular_velocity.length_squared();
        if len_sq < 1.0e-12 {
            return linear_velocity;
        }
        let len = len_sq.sqrt();
        let rotation = Quat::from_axis_angle((angular_velocity / len).into(), len * dt);
        let new_position =
            center_of_mass + to_rvec3(rotation * to_vec3a(self.position - center_of_mass));
        linear_velocity + to_vec3a(new_position - self.position) / dt
    }

    fn fill_contact_properties(
        &self,
        contact: &mut CharacterContact,
        body: &Body,
        base_offset: RVec3,
        hit: &CollideShapeResult,
    ) {
        let (linear, angular) = self.adjusted_body_velocity(body);
        let up = self.base.up;
        contact.position = base_offset + to_rvec3(hit.contact_point_on2);
        contact.linear_velocity =
            linear + angular.cross(to_vec3a(contact.position - body.center_of_mass_position()));
        contact.contact_normal = -hit.penetration_axis.normalize_or_zero();
        contact.surface_normal =
            body.world_space_surface_normal(hit.sub_shape_id2, contact.position);
        // Allow 1 degree of slop: perpendicular is not back facing.
        contact.is_back_facing_contact =
            contact.contact_normal.dot(contact.surface_normal) < -0.0174524;
        if contact.is_back_facing_contact {
            contact.surface_normal = -contact.surface_normal;
        }
        if contact.contact_normal.dot(up) > contact.surface_normal.dot(up) {
            contact.surface_normal = contact.contact_normal;
        }
        contact.distance = -hit.penetration_depth;
        contact.body_b = hit.body_id2;
        contact.sub_shape_id_b = hit.sub_shape_id2;
        contact.motion_type_b = body.motion_type();
        contact.is_sensor_b = body.is_sensor();
        contact.user_data = body.user_data();
        contact.material = body.material(hit.sub_shape_id2).clone();
    }

    fn fill_character_contact_properties(
        contact: &mut CharacterContact,
        other: &CharacterVirtual,
        base_offset: RVec3,
        penetration_axis: Vec3A,
        contact_point_on2: Vec3A,
        penetration_depth: f32,
        sub_shape_id2: crate::shape::SubShapeId,
    ) {
        contact.position = base_offset + to_rvec3(contact_point_on2);
        contact.linear_velocity = other.linear_velocity;
        contact.contact_normal = -penetration_axis.normalize_or_zero();
        contact.surface_normal = contact.contact_normal;
        contact.distance = -penetration_depth;
        contact.character_id_b = other.id;
        contact.sub_shape_id_b = sub_shape_id2;
        // Another character can only be moved in its own update.
        contact.motion_type_b = MotionType::Kinematic;
        contact.is_sensor_b = false;
        contact.user_data = other.user_data;
        contact.material = default_material().clone();
        contact.character_b = Some(OtherCharacter {
            shape: other.base.shape.clone(),
            center_of_mass_position: other.center_of_mass_position(),
            rotation: other.rotation,
            padding: other.character_padding,
        });
    }

    /// Collides `shape` at `position` with the world and the other characters; hits are
    /// relative to `base_offset`. Contacts up to `max_separation_distance` (plus the padding)
    /// away are reported.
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
        with: &CollideWith,
    ) {
        /// Reports character hits like body hits.
        struct Plain<'a, 'b>(&'a mut CollideShapeCollector<'b>);
        impl CollisionCollector<CollideShapeResult> for Plain<'_, '_> {
            fn add_hit(&mut self, hit: &CollideShapeResult) {
                self.0.add_hit(hit);
            }
            fn early_out_fraction(&self) -> f32 {
                self.0.early_out_fraction()
            }
            fn reset_early_out_fraction(&mut self, fraction: f32) {
                self.0.reset_early_out_fraction(fraction);
            }
        }
        impl CharacterCollector<CollideShapeResult> for Plain<'_, '_> {
            fn add_character_hit(&mut self, _other: &CharacterVirtual, hit: &CollideShapeResult) {
                self.0.add_hit(hit);
            }
        }
        self.collide_at(
            world,
            position,
            rotation,
            movement_direction,
            max_separation_distance,
            shape,
            base_offset,
            &mut Plain(collector),
            with,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn collide_at(
        &self,
        world: &PhysicsWorld,
        position: RVec3,
        rotation: Quat,
        movement_direction: Vec3A,
        max_separation_distance: f32,
        shape: &dyn Shape,
        base_offset: RVec3,
        collector: &mut dyn CharacterCollector<CollideShapeResult>,
        with: &CollideWith,
    ) {
        let com = self.center_of_mass_at(position, rotation, shape);
        let transform =
            Affine3A::from_rotation_translation(rotation, to_vec3a(com - base_offset).into());
        let settings = CollideShapeSettings {
            back_face_mode: self.back_face_mode,
            active_edge_movement_direction: movement_direction,
            max_separation_distance: self.character_padding + max_separation_distance,
            active_edge_mode: ActiveEdgeMode::CollideOnlyWithActive,
            ..Default::default()
        };
        let body_filter = IgnoreBodyThen {
            ignore: self.inner_body_id,
            then: with.body_filter,
        };
        let query = world.narrow_phase_query();
        with.with_layers(world, |bp, ol| {
            if self.enhanced_internal_edge_removal {
                query.collide_shape_with_internal_edge_removal(
                    shape,
                    Vec3A::ONE,
                    &transform,
                    &settings,
                    base_offset,
                    collector,
                    bp,
                    ol,
                    &body_filter,
                    with.shape_filter,
                );
            } else {
                query.collide_shape(
                    shape,
                    Vec3A::ONE,
                    &transform,
                    &settings,
                    base_offset,
                    collector,
                    bp,
                    ol,
                    &body_filter,
                    with.shape_filter,
                );
            }
        });
        if let Some(characters) = with.characters {
            characters.collide_character(self, com, rotation, &settings, base_offset, collector);
        }
    }

    /// Contacts of `shape` at `position`, sorted, with the padding taken off the distances.
    /// Returns whether the hit budget was exceeded.
    fn get_contacts_at_position(
        &self,
        world: &PhysicsWorld,
        position: RVec3,
        movement_direction: Vec3A,
        shape: &dyn Shape,
        contacts: &mut Vec<CharacterContact>,
        with: &CollideWith,
    ) -> bool {
        contacts.clear();
        let mut collector = ContactCollector {
            world,
            character: self,
            base_offset: self.position,
            contacts,
            max_hits: self.max_num_hits as usize,
            hit_reduction_cos_max_angle: self.hit_reduction_cos_max_angle,
            max_hits_exceeded: false,
            early_out: CollideShapeResult::INITIAL_EARLY_OUT_FRACTION,
        };
        self.collide_at(
            world,
            position,
            self.rotation,
            movement_direction,
            self.predictive_contact_distance,
            shape,
            self.position,
            &mut collector,
            with,
        );
        let exceeded = collector.max_hits_exceeded;
        // Broadphase order is not deterministic, so sort.
        contacts.sort_by_key(|c| c.key());
        // Keep a little distance from everything: sweeps then rarely hit anything.
        for c in contacts.iter_mut() {
            c.distance -= self.character_padding;
            if let Some(other) = &c.character_b {
                c.distance -= other.padding;
            }
        }
        exceeded
    }

    /// Drops the shallower of two penetrating contacts with the same body whose normals
    /// oppose each other; keeping both gets the character stuck.
    fn remove_conflicting_contacts(
        &self,
        contacts: &mut Vec<CharacterContact>,
        ignored: &mut Vec<CharacterContactKey>,
    ) {
        // Small penetrations always happen; the padding was taken off the distances.
        let min_required_penetration = 1.25 * self.character_padding;
        let mut c1 = 0;
        while c1 < contacts.len() {
            let mut removed_c1 = false;
            if contacts[c1].distance <= -min_required_penetration {
                let mut c2 = c1 + 1;
                while c2 < contacts.len() {
                    let (a, b) = (&contacts[c1], &contacts[c2]);
                    if a.is_same_body(b)
                        && b.distance <= -min_required_penetration
                        && a.contact_normal.dot(b.contact_normal) < 0.0
                    {
                        if a.distance < b.distance {
                            ignored.push(b.key());
                            contacts.remove(c2);
                            continue;
                        }
                        ignored.push(a.key());
                        contacts.remove(c1);
                        removed_c1 = true;
                        break;
                    }
                    c2 += 1;
                }
            }
            if !removed_c1 {
                c1 += 1;
            }
        }
    }

    fn validate_contact(&self, contact: &CharacterContact) -> bool {
        match &self.listener {
            None => true,
            Some(l) if contact.is_with_character() => {
                l.on_character_contact_validate(self, contact)
            }
            Some(l) => l.on_contact_validate(self, contact),
        }
    }

    /// Reports a contact as added (or persisted, once per tracking scope) to the listener.
    fn contact_added(
        &mut self,
        contact: &CharacterContact,
        settings: &mut CharacterContactSettings,
    ) {
        let Some(listener) = self.listener.clone() else {
            return;
        };
        let key = contact.key();
        match self.listener_contacts.get_mut(&key) {
            Some(value) => {
                value.count += 1;
                if value.count == 1 {
                    if contact.is_with_character() {
                        listener.on_character_contact_persisted(self, contact, settings);
                    } else {
                        listener.on_contact_persisted(self, contact, settings);
                    }
                    self.listener_contacts.get_mut(&key).unwrap().settings = *settings;
                } else {
                    *settings = value.settings;
                }
            }
            None => {
                if contact.is_with_character() {
                    listener.on_character_contact_added(self, contact, settings);
                } else {
                    listener.on_contact_added(self, contact, settings);
                }
                self.listener_contacts.insert(
                    key,
                    ListenerContactValue {
                        settings: *settings,
                        count: 0,
                    },
                );
            }
        }
    }

    /// Sweeps the shape (without padding, ignoring initial overlaps) along `displacement`; the
    /// hit fraction is moved back so the padding does not touch it. `None` when nothing blocks.
    fn validate_movement(
        &self,
        world: &PhysicsWorld,
        position: RVec3,
        displacement: Vec3A,
        ignored: &[CharacterContactKey],
        with: &CollideWith,
    ) -> Option<CharacterContact> {
        let displacement_len_sq = displacement.length_squared();
        if displacement_len_sq < 1.0e-8 {
            return None;
        }
        let shape = &*self.base.shape;
        let base_offset = self.center_of_mass_at(position, self.rotation, shape);
        let settings = ShapeCastSettings {
            back_face_mode_triangles: self.back_face_mode,
            back_face_mode_convex: BackFaceMode::IgnoreBackFaces,
            active_edge_mode: ActiveEdgeMode::CollideOnlyWithActive,
            use_shrunken_shape_and_convex_radius: true,
            return_deepest_point: false,
            ..Default::default()
        };
        let character_padding_fraction = self.character_padding / displacement_len_sq.sqrt();
        let mut contact = CharacterContact {
            fraction: 1.0 + character_padding_fraction,
            ..Default::default()
        };
        self.cast::<true>(
            world,
            base_offset,
            displacement,
            &settings,
            ignored,
            &mut contact,
            with,
        );
        if !contact.body_b.is_valid() && !contact.character_id_b.is_valid() {
            return None;
        }

        let mut character_padding = self.character_padding;
        let ts = match &contact.character_b {
            Some(other) => {
                character_padding += other.padding;
                Some(TransformedShape::new(
                    other.center_of_mass_position,
                    other.rotation,
                    other.shape.clone(),
                    BodyId::INVALID,
                    SubShapeIdCreator::new(),
                ))
            }
            // The body may have been removed since the cast.
            None => world.body(contact.body_b).map(|b| b.transformed_shape()),
        };
        let mut corrected = false;
        if let Some(ts) = ts {
            let com = Affine3A::from_rotation_translation(
                ts.shape_rotation,
                to_vec3a(ts.shape_position_com - base_offset).into(),
            );
            let mut face = SupportingFace::new();
            ts.shape.supporting_face(
                contact.sub_shape_id_b,
                ts.shape_rotation.inverse() * -contact.contact_normal,
                ts.shape_scale,
                &com,
                &mut face,
            );
            if face.len() >= 2 {
                // Hit the face inflated by the padding instead of the inner shape.
                let polygon = PolygonConvexSupport { vertices: &face };
                let inflated = AddConvexRadius::new(&polygon, character_padding);
                corrected = correct_fraction_for_character_padding(
                    shape,
                    &Affine3A::from_quat(self.rotation),
                    displacement,
                    Vec3A::ONE,
                    &inflated,
                    &mut contact.fraction,
                );
            }
        }
        if !corrected {
            // Move back so the padding does not touch the hit point.
            contact.fraction = (contact.fraction - character_padding_fraction).max(0.0);
        }
        // Float precision can push the fraction just past 1.
        contact.fraction = contact.fraction.min(1.0);
        Some(contact)
    }

    /// Sweeps the shape plus padding along `displacement`, initial overlaps included.
    fn get_first_contact_for_sweep(
        &self,
        world: &PhysicsWorld,
        position: RVec3,
        displacement: Vec3A,
        ignored: &[CharacterContactKey],
        with: &CollideWith,
    ) -> Option<CharacterContact> {
        let base_offset = self.center_of_mass_at(position, self.rotation, &*self.base.shape);
        let settings = ShapeCastSettings {
            extra_convex_radius: self.character_padding,
            back_face_mode_triangles: self.back_face_mode,
            back_face_mode_convex: BackFaceMode::IgnoreBackFaces,
            active_edge_mode: ActiveEdgeMode::CollideOnlyWithActive,
            use_shrunken_shape_and_convex_radius: true,
            return_deepest_point: false,
            ..Default::default()
        };
        let mut contact = CharacterContact {
            fraction: 1.0 + f32::MIN_POSITIVE,
            ..Default::default()
        };
        self.cast::<false>(
            world,
            base_offset,
            displacement,
            &settings,
            ignored,
            &mut contact,
            with,
        );
        (contact.body_b.is_valid() || contact.character_id_b.is_valid()).then_some(contact)
    }

    /// Casts the shape (center of mass at `base_offset`) through the world and the other
    /// characters and keeps the first blocking hit in `contact`.
    #[allow(clippy::too_many_arguments)]
    fn cast<const IGNORE_INITIAL_OVERLAP: bool>(
        &self,
        world: &PhysicsWorld,
        base_offset: RVec3,
        displacement: Vec3A,
        settings: &ShapeCastSettings,
        ignored: &[CharacterContactKey],
        contact: &mut CharacterContact,
        with: &CollideWith,
    ) {
        let initial_early_out = if IGNORE_INITIAL_OVERLAP {
            contact.fraction
        } else {
            ShapeCastResult::INITIAL_EARLY_OUT_FRACTION
        };
        let mut collector = ContactCastCollector::<IGNORE_INITIAL_OVERLAP> {
            world,
            character: self,
            base_offset,
            displacement,
            ignored,
            contact,
            early_out: initial_early_out,
        };
        let shape_cast = ShapeCast::new(
            &*self.base.shape,
            Vec3A::ONE,
            Affine3A::from_quat(self.rotation),
            displacement,
        );
        let body_filter = IgnoreBodyThen {
            ignore: self.inner_body_id,
            then: with.body_filter,
        };
        let query = world.narrow_phase_query();
        with.with_layers(world, |bp, ol| {
            query.cast_shape(
                &shape_cast,
                settings,
                base_offset,
                &mut collector,
                bp,
                ol,
                &body_filter,
                with.shape_filter,
            );
        });
        if let Some(characters) = with.characters {
            characters.cast_character(
                self,
                base_offset,
                self.rotation,
                displacement,
                settings,
                base_offset,
                &mut collector,
            );
        }
    }

    /// Turns contacts into planes around the origin that confine the character's movement.
    fn determine_constraints(&self, contacts: &[CharacterContact], dt: f32) -> Vec<Constraint> {
        let up = self.base.up;
        let mut constraints = Vec::with_capacity(contacts.len() * 2);
        for (i, c) in contacts.iter().enumerate() {
            let mut contact_velocity = c.linear_velocity;
            // Penetrating: push the character out at the recovery speed.
            if c.distance < 0.0 {
                contact_velocity -=
                    c.contact_normal * c.distance * self.penetration_recovery_speed / dt;
            }
            let mut constraint = Constraint {
                contact: i,
                toi: 0.0,
                projected_velocity: 0.0,
                linear_velocity: contact_velocity,
                plane: Plane::new(c.contact_normal, c.distance),
                is_steep_slope: false,
            };
            let mut vertical = None;
            if self.base.is_slope_too_steep(c.surface_normal) {
                // Only slopes that point up; the contact normal slides better than the surface
                // normal, which may oppose the movement.
                let dot = c.contact_normal.dot(up);
                // A horizontal normal already is a vertical plane.
                if dot > 1.0e-3 {
                    constraint.is_steep_slope = true;
                    let normal = (c.contact_normal - dot * up).normalize();
                    // A vertical plane that holds the character back. Only the projected
                    // contact velocity is kept: the penetration velocity can get characters
                    // surrounded by steep slopes stuck.
                    vertical = Some(Constraint {
                        contact: i,
                        toi: 0.0,
                        projected_velocity: 0.0,
                        linear_velocity: c.linear_velocity.dot(normal) * normal,
                        plane: Plane::new(normal, c.distance / normal.dot(c.contact_normal)),
                        is_steep_slope: false,
                    });
                }
            }
            constraints.push(constraint);
            constraints.extend(vertical);
        }
        constraints
    }

    /// First contact with a body: validate, report and push the body. False when the
    /// constraint should be ignored.
    fn handle_contact(
        &mut self,
        world: &mut PhysicsWorld,
        velocity: Vec3A,
        contact: &mut CharacterContact,
        dt: f32,
    ) -> bool {
        if !self.validate_contact(contact) {
            return false;
        }
        contact.had_collision = true;
        let mut settings = CharacterContactSettings::default();
        self.contact_added(contact, &mut settings);
        contact.can_push_character = settings.can_push_character;

        // Sensors only get the added callback.
        if contact.is_sensor_b {
            return false;
        }
        if !settings.can_receive_impulses || contact.motion_type_b != MotionType::Dynamic {
            return true;
        }
        let Some(body) = world
            .body(contact.body_b)
            .filter(|b| b.is_in_broad_phase() && b.is_dynamic())
        else {
            // Removed since: no more collision with it.
            return false;
        };

        // The velocity change that makes B move at the character's speed at the contact point.
        const DAMPING: f32 = 0.9;
        const PENETRATION_RESOLUTION: f32 = 0.4;
        let relative_velocity = velocity - contact.linear_velocity;
        let projected_velocity = relative_velocity.dot(contact.contact_normal);
        let delta_velocity =
            -projected_velocity * DAMPING - contact.distance.min(0.0) * PENETRATION_RESOLUTION / dt;
        if delta_velocity < 0.0 {
            return true;
        }

        // Inverse mass of B at the contact point along the normal.
        let r = to_vec3a(contact.position - body.center_of_mass_position());
        let jacobian = r.cross(contact.contact_normal);
        let inverse_mass = body.motion_properties().map_or(0.0, |m| m.inverse_mass());
        let inv_effective_mass = (body.inverse_inertia() * jacobian).dot(jacobian) + inverse_mass;
        // The strength is a force: the impulse is at most F dt.
        let impulse = (delta_velocity / inv_effective_mass).min(self.max_strength * dt);
        let mut world_impulse = -impulse * contact.contact_normal;
        // No downward push: gravity is applied separately.
        let up = self.base.up;
        let impulse_dot_up = world_impulse.dot(up);
        if impulse_dot_up < 0.0 {
            world_impulse -= impulse_dot_up * up;
        }
        world.add_impulse_at(contact.body_b, world_impulse, contact.position);
        true
    }

    /// Slides along the constraint planes from the origin for as long as possible. Returns
    /// the time simulated and the displacement.
    #[allow(clippy::too_many_arguments)]
    fn solve_constraints(
        &mut self,
        world: &mut PhysicsWorld,
        velocity: Vec3A,
        dt: f32,
        mut time_remaining: f32,
        contacts: &mut [CharacterContact],
        constraints: &mut [Constraint],
        ignored: &mut Vec<CharacterContactKey>,
        draw: bool,
    ) -> (f32, Vec3A) {
        if constraints.is_empty() {
            return (time_remaining, velocity * time_remaining);
        }
        let up = self.base.up;
        let mut sorted: Vec<usize> = (0..constraints.len()).collect();
        let initial_velocity = velocity;
        let mut velocity = velocity;
        // Detects the velocity reversing.
        let mut last_velocity = initial_velocity;
        let mut displacement = Vec3A::ZERO;
        let mut time_simulated = 0.0;
        // Constraints hit without moving a significant distance since.
        let mut previous: Vec<usize> = Vec::with_capacity(self.max_constraint_iterations as usize);

        for iteration in 0..self.max_constraint_iterations {
            for c in constraints.iter_mut() {
                c.projected_velocity = c.plane.normal().dot(c.linear_velocity - velocity);
                c.toi = if c.projected_velocity < 1.0e-6 {
                    f32::MAX
                } else {
                    let distance = c.plane.signed_distance(displacement);
                    if distance - c.projected_velocity * time_remaining > -1.0e-4 {
                        // Too little penetration: accept the movement.
                        f32::MAX
                    } else {
                        (distance / c.projected_velocity).max(0.0)
                    }
                };
            }

            sorted.sort_by(|&a, &b| {
                let (a, b) = (&constraints[a], &constraints[b]);
                if a.toi <= 0.0 && b.toi <= 0.0 {
                    // Both hit now: the one that pushes hardest first (penetrating contacts
                    // carry extra velocity, so the deepest goes first).
                    b.projected_velocity.total_cmp(&a.projected_velocity)
                } else if a.toi != b.toi {
                    a.toi.total_cmp(&b.toi)
                } else {
                    contacts[b.contact]
                        .motion_type_b
                        .cmp(&contacts[a.contact].motion_type_b)
                }
            });

            let mut constraint = None;
            for &ci in &sorted {
                if constraints[ci].toi >= time_remaining {
                    // The goal is reachable.
                    displacement += velocity * time_remaining;
                    time_simulated += time_remaining;
                    return (time_simulated, displacement);
                }
                let contact = &mut contacts[constraints[ci].contact];
                if contact.was_discarded {
                    continue;
                }
                if !contact.had_collision && !self.handle_contact(world, velocity, contact, dt) {
                    contact.was_discarded = true;
                    ignored.push(contact.key());
                    continue;
                }
                if !contact.can_push_character {
                    constraints[ci].linear_velocity = Vec3A::ZERO;
                }
                constraint = Some(ci);
                break;
            }
            let Some(ci) = constraint else {
                // Every constraint was discarded.
                displacement += velocity * time_remaining;
                time_simulated += time_remaining;
                return (time_simulated, displacement);
            };

            // Move to the contact.
            let toi = constraints[ci].toi;
            displacement += velocity * toi;
            time_remaining -= toi;
            time_simulated += toi;
            if time_remaining < self.min_time_remaining {
                return (time_simulated, displacement);
            }
            if toi > 1.0e-4 {
                previous.clear();
            }

            let plane_normal = constraints[ci].plane.normal();
            if constraints[ci].is_steep_slope {
                // Cancel the velocity into the slope first, so the character does not slide up
                // a little before hitting the vertical plane (jitter).
                let vertical_plane_normal = plane_normal - plane_normal.dot(up) * up;
                let relative_velocity = velocity - constraints[ci].linear_velocity;
                velocity -= relative_velocity.dot(vertical_plane_normal).min(0.0)
                    * vertical_plane_normal
                    / vertical_plane_normal.length_squared();
            }

            // Cancel the relative velocity along the normal.
            let relative_velocity = velocity - constraints[ci].linear_velocity;
            let mut new_velocity = velocity - relative_velocity.dot(plane_normal) * plane_normal;

            // Find the previous plane the new velocity violates most.
            let mut highest_penetration = 0.0;
            let mut other = None;
            for &pi in &previous {
                if pi == ci {
                    continue;
                }
                let other_normal = constraints[pi].plane.normal();
                let penetration =
                    (constraints[pi].linear_velocity - new_velocity).dot(other_normal);
                if penetration > highest_penetration {
                    // About 10 degrees of slack: (anti) parallel planes have no slide direction.
                    let dot = other_normal.dot(plane_normal);
                    if dot < 0.984 && dot > -0.984 {
                        highest_penetration = penetration;
                        other = Some(pi);
                    }
                }
                // Cancel each plane's velocity into the other so the character does not ping
                // pong between them.
                let v = constraints[ci].linear_velocity;
                constraints[ci].linear_velocity -= v.dot(other_normal).min(0.0) * other_normal;
                let v = constraints[pi].linear_velocity;
                constraints[pi].linear_velocity -= v.dot(plane_normal).min(0.0) * plane_normal;
            }

            if let Some(oi) = other {
                // Slide along the crease of the two planes.
                let other_normal = constraints[oi].plane.normal();
                let slide_dir = plane_normal.cross(other_normal).normalize();
                let velocity_in_slide_dir = new_velocity.dot(slide_dir) * slide_dir;
                let v = constraints[ci].linear_velocity;
                let perpendicular_velocity = v - v.dot(slide_dir) * slide_dir;
                let v = constraints[oi].linear_velocity;
                let other_perpendicular_velocity = v - v.dot(slide_dir) * slide_dir;
                new_velocity =
                    velocity_in_slide_dir + perpendicular_velocity + other_perpendicular_velocity;
            }

            if let Some(listener) = &self.listener {
                let contact = &contacts[constraints[ci].contact];
                if contact.is_with_character() {
                    listener.on_character_contact_solve(self, contact, velocity, &mut new_velocity);
                } else {
                    listener.on_contact_solve(self, contact, velocity, &mut new_velocity);
                }
            }

            if draw {
                let at = self.position + RVec3::new(0.0, 0.0, 2.5 * (iteration + 1) as Real);
                let other_normal = other.map(|oi| constraints[oi].plane.normal());
                if let Some(r) = self.tracer(|s| s.constraints) {
                    r.draw_plane(at, plane_normal, Color::CYAN, 1.0);
                    if let Some(n) = other_normal {
                        r.draw_plane(at, n, Color::BLUE, 1.0);
                    }
                    r.draw_arrow(at, at + to_rvec3(velocity), Color::GREEN, 0.05);
                    r.draw_arrow(at, at + to_rvec3(new_velocity), Color::RED, 0.05);
                }
            }

            velocity = new_velocity;
            previous.push(ci);

            // Done when this plane does not push and no velocity is left.
            if constraints[ci].projected_velocity < 1.0e-8 && velocity.length_squared() < 1.0e-8 {
                return (time_simulated, displacement);
            }
            // A moving plane sets the velocity; otherwise stop when the velocity reversed.
            let v = constraints[ci].linear_velocity;
            if !is_near_zero(v, 1.0e-8) {
                last_velocity = v;
            } else if velocity.dot(last_velocity) < 0.0 {
                return (time_simulated, displacement);
            }
        }
        (time_simulated, displacement)
    }

    /// Marks touching contacts as colliding and finds the ground.
    fn update_supporting_contact(
        &mut self,
        world: &mut PhysicsWorld,
        skip_contact_velocity_check: bool,
    ) {
        // Close contacts the character does not move away from collide. Keep what a move
        // already marked.
        for i in 0..self.active_contacts.len() {
            let c = &self.active_contacts[i];
            if !c.was_discarded
                && !c.had_collision
                && c.distance < self.collision_tolerance
                && (skip_contact_velocity_check
                    || c.surface_normal
                        .dot(self.linear_velocity - c.linear_velocity)
                        <= 1.0e-4)
            {
                if self.validate_contact(c) {
                    let c = c.clone();
                    self.contact_added(&c, &mut CharacterContactSettings::default());
                    self.active_contacts[i].had_collision = true;
                } else {
                    self.active_contacts[i].was_discarded = true;
                }
            }
        }

        let up = self.base.up;
        let inv_rotation = self.rotation.inverse();
        let mut num_supported = 0;
        let mut num_sliding = 0;
        let mut num_avg_normal = 0;
        let mut avg_normal = Vec3A::ZERO;
        let mut avg_velocity = Vec3A::ZERO;
        let mut supporting_contact = None;
        let mut max_cos_angle = -f32::MAX;
        let mut deepest_contact = None;
        let mut smallest_distance = f32::MAX;
        for (i, c) in self.active_contacts.iter().enumerate() {
            if !c.had_collision || c.was_discarded {
                continue;
            }
            let cos_angle = c.surface_normal.dot(up);
            if c.distance < smallest_distance {
                deepest_contact = Some(i);
                smallest_distance = c.distance;
            }
            // Contacts in front of the supporting plane cannot support.
            let local = inv_rotation * to_vec3a(c.position - self.position);
            if self.base.supporting_volume.signed_distance(local) > 0.0 {
                continue;
            }
            if max_cos_angle < cos_angle {
                supporting_contact = Some(i);
                max_cos_angle = cos_angle;
            }
            let is_supported = self.base.cos_max_slope_angle > NO_MAX_SLOPE_ANGLE
                || cos_angle >= self.base.cos_max_slope_angle;
            if is_supported {
                num_supported += 1;
            } else {
                num_sliding += 1;
            }
            // Contacts less than 85 degrees from up make the average normal.
            if cos_angle >= 0.08 {
                avg_normal += c.surface_normal;
                num_avg_normal += 1;
                if c.motion_type_b != MotionType::Kinematic || !is_supported {
                    avg_velocity += c.linear_velocity;
                } else if let Some(body) = world.body(c.body_b).filter(|b| b.is_in_broad_phase()) {
                    // Follow a supporting kinematic body at the character's position, not at
                    // the contact point.
                    let (linear, angular) = self.adjusted_body_velocity(body);
                    avg_velocity += self.character_ground_velocity(
                        body.center_of_mass_position(),
                        linear,
                        angular,
                        self.last_delta_time,
                    );
                } else {
                    avg_velocity += c.linear_velocity;
                }
            }
        }

        let best_contact = supporting_contact.or(deepest_contact);
        let base = &mut self.base;
        if num_avg_normal >= 1 {
            base.ground_normal = avg_normal.normalize();
            base.ground_velocity = avg_velocity / num_avg_normal as f32;
        } else if let Some(i) = best_contact {
            base.ground_normal = self.active_contacts[i].surface_normal;
            base.ground_velocity = self.active_contacts[i].linear_velocity;
        } else {
            base.ground_normal = Vec3A::ZERO;
            base.ground_velocity = Vec3A::ZERO;
        }
        match best_contact {
            Some(i) => {
                let c = &self.active_contacts[i];
                base.ground_body_id = c.body_b;
                base.ground_sub_shape_id = c.sub_shape_id_b;
                base.ground_position = c.position;
                base.ground_material = c.material.clone();
                base.ground_user_data = c.user_data;
            }
            None => {
                base.ground_body_id = BodyId::INVALID;
                base.ground_sub_shape_id = crate::shape::SubShapeId::EMPTY;
                base.ground_position = RVec3::ZERO;
                base.ground_material = default_material().clone();
                base.ground_user_data = 0;
            }
        }

        self.base.ground_state = if num_supported > 0 {
            GroundState::OnGround
        } else if num_sliding > 0 {
            let deepest = &self.active_contacts[deepest_contact.unwrap()];
            if (self.linear_velocity - deepest.linear_velocity).dot(up) > 1.0e-4 {
                // Moving up relative to the ground: not on it.
                GroundState::OnSteepGround
            } else {
                // Sliding contacts can hold the character in a funnel; it is supported when it
                // cannot move down between them.
                let mut contacts = self.active_contacts.clone();
                let mut constraints = self.determine_constraints(&contacts, self.last_delta_time);
                let mut ignored = Vec::with_capacity(contacts.len());
                let (time_simulated, displacement) = self.solve_constraints(
                    world,
                    -up,
                    1.0,
                    1.0,
                    &mut contacts,
                    &mut constraints,
                    &mut ignored,
                    false,
                );
                let min_required_displacement_sq = square(0.6 * self.last_delta_time);
                if time_simulated < 0.001
                    || displacement.length_squared() < min_required_displacement_sq
                {
                    GroundState::OnGround
                } else {
                    GroundState::OnSteepGround
                }
            }
        } else if best_contact.is_some() {
            GroundState::NotSupported
        } else {
            GroundState::InAir
        };
    }

    /// Replaces the active contacts and finds the ground.
    fn store_active_contacts(&mut self, world: &mut PhysicsWorld, contacts: Vec<CharacterContact>) {
        self.start_tracking_contact_changes();
        self.active_contacts = contacts;
        self.update_supporting_contact(world, true);
        self.finish_tracking_contact_changes();
    }

    /// Slides the shape from `position` with `velocity` for `dt` and returns where it ends up.
    /// With `store_contacts` the contacts found become the active contacts.
    #[allow(clippy::too_many_arguments)]
    fn move_shape(
        &mut self,
        world: &mut PhysicsWorld,
        mut position: RVec3,
        velocity: Vec3A,
        dt: f32,
        store_contacts: bool,
        draw_constraints: bool,
        with: &CollideWith,
    ) -> RVec3 {
        let movement_direction = velocity.normalize_or_zero();
        let shape = self.base.shape.clone();
        let mut time_remaining = dt;
        let mut iteration = 0;
        let mut contacts = Vec::with_capacity(self.max_num_hits as usize);
        while iteration < self.max_collision_iterations && time_remaining >= self.min_time_remaining
        {
            iteration += 1;
            self.max_hits_exceeded = self.get_contacts_at_position(
                world,
                position,
                movement_direction,
                &*shape,
                &mut contacts,
                with,
            );
            let mut ignored = Vec::with_capacity(contacts.len());
            self.remove_conflicting_contacts(&mut contacts, &mut ignored);
            let mut constraints = self.determine_constraints(&contacts, dt);
            let draw = draw_constraints && iteration == 1;
            if draw {
                let position = self.position;
                if let Some(r) = self.tracer(|s| s.constraints) {
                    for c in &constraints {
                        let contact = &contacts[c.contact];
                        let to_plane = to_rvec3(-c.plane.constant() * c.plane.normal());
                        r.draw_marker(contact.position, Color::YELLOW, 0.05);
                        let surface = contact.position - to_plane;
                        r.draw_arrow(contact.position, surface, Color::YELLOW, 0.05);
                        let at = position + to_plane;
                        r.draw_plane(at, c.plane.normal(), Color::CYAN, 1.0);
                        let normal = at + to_rvec3(contact.surface_normal);
                        r.draw_arrow(at, normal, Color::RED, 0.05);
                    }
                }
            }
            let (mut time_simulated, mut displacement) = self.solve_constraints(
                world,
                velocity,
                dt,
                time_remaining,
                &mut contacts,
                &mut constraints,
                &mut ignored,
                draw,
            );
            // The colliding contacts are marked now.
            if store_contacts {
                self.active_contacts.clone_from(&contacts);
            }
            // Make sure the path is really free.
            if let Some(hit) = self.validate_movement(world, position, displacement, &ignored, with)
            {
                displacement *= hit.fraction;
                time_simulated *= hit.fraction;
            }
            position += to_rvec3(displacement);
            time_remaining -= time_simulated;
            // No progress: stop for this update.
            if displacement.length_squared() < 1.0e-8 {
                break;
            }
        }
        position
    }

    /// Removes the part of `desired_velocity` that pushes into steep slopes the character
    /// touches. Call before `update` so the character does not climb them.
    pub fn cancel_velocity_towards_steep_slopes(&self, desired_velocity: Vec3A) -> Vec3A {
        // `walk_stairs` can set the state to on ground while touching a steep slope.
        if matches!(
            self.base.ground_state,
            GroundState::OnGround | GroundState::InAir
        ) {
            return desired_velocity;
        }
        let up = self.base.up;
        let mut velocity = desired_velocity;
        for c in &self.active_contacts {
            if c.had_collision && !c.was_discarded && self.base.is_slope_too_steep(c.surface_normal)
            {
                // The contact normal slides better (the surface normal may oppose the movement).
                let normal = c.contact_normal - c.contact_normal.dot(up) * up;
                let normal_len_sq = normal.length_squared();
                if normal_len_sq > 1.0e-12 {
                    let dot = normal.dot(velocity);
                    if dot < 0.0 {
                        velocity -= dot * normal / normal_len_sq;
                    }
                }
            }
        }
        velocity
    }

    /// Starts collecting contact changes so a sequence of operations (e.g. `update` then
    /// `walk_stairs`) reports each contact once. Nests; pair with
    /// [`finish_tracking_contact_changes`](Self::finish_tracking_contact_changes).
    pub fn start_tracking_contact_changes(&mut self) {
        self.tracking_contact_changes += 1;
        if self.tracking_contact_changes > 1 {
            return;
        }
        debug_assert!(self.listener_contacts.is_empty());
        if self.listener.is_none() {
            return;
        }
        for c in &self.active_contacts {
            if c.had_collision {
                self.listener_contacts
                    .insert(c.key(), ListenerContactValue::default());
            }
        }
    }

    /// Ends a tracking scope; the outermost one reports the removed contacts.
    pub fn finish_tracking_contact_changes(&mut self) {
        assert!(
            self.tracking_contact_changes > 0,
            "more finish than start tracking contact changes calls"
        );
        self.tracking_contact_changes -= 1;
        if self.tracking_contact_changes > 0 {
            return;
        }
        let Some(listener) = self.listener.clone() else {
            return;
        };
        // Several operations can leave contacts the listener saw that are no longer active:
        // resync with the active list.
        for value in self.listener_contacts.values_mut() {
            value.count = 0;
        }
        for c in &self.active_contacts {
            if c.had_collision
                && let Some(value) = self.listener_contacts.get_mut(&c.key())
            {
                value.count = 1;
            }
        }
        let listener_contacts = std::mem::take(&mut self.listener_contacts);
        for (key, value) in &listener_contacts {
            if value.count == 0 {
                if key.character_id_b.is_valid() {
                    listener.on_character_contact_removed(
                        self,
                        key.character_id_b,
                        key.sub_shape_id_b,
                    );
                } else {
                    listener.on_contact_removed(self, key.body_b, key.sub_shape_id_b);
                }
            }
        }
    }

    /// Moves the character with its velocity for `dt`, sliding along whatever it hits (set the
    /// velocity like a kinematic body's; gravity is up to the caller). Pushes dynamic bodies it
    /// runs into and presses down on what it stands on with `gravity`. Ground state, active
    /// contacts and the inner body are updated.
    pub fn update(
        &mut self,
        dt: f32,
        gravity: Vec3A,
        world: &mut PhysicsWorld,
        with: &CollideWith,
    ) {
        if dt <= 0.0 {
            return;
        }
        self.start_trace();
        self.start_tracking_contact_changes();
        self.last_delta_time = dt;
        self.position = self.move_shape(
            world,
            self.position,
            self.linear_velocity,
            dt,
            true,
            true,
            with,
        );
        self.update_supporting_contact(world, false);
        self.update_inner_body_transform(world);

        // Press on the ground: P = F dt = m g dt.
        if self.base.ground_body_id.is_valid() && self.mass > 0.0 {
            let normal_dot_gravity = self.base.ground_normal.dot(gravity);
            if normal_dot_gravity < 0.0 {
                let world_impulse =
                    -(self.mass * normal_dot_gravity / gravity.length() * dt) * gravity;
                world.add_impulse_at(
                    self.base.ground_body_id,
                    world_impulse,
                    self.base.ground_position,
                );
            }
        }
        self.finish_tracking_contact_changes();
    }

    /// Finds the contacts at the current position, e.g. after a teleport.
    pub fn refresh_contacts(&mut self, world: &mut PhysicsWorld, with: &CollideWith) {
        let mut contacts = Vec::with_capacity(self.max_num_hits as usize);
        let shape = self.base.shape.clone();
        self.max_hits_exceeded = self.get_contacts_at_position(
            world,
            self.position,
            self.linear_velocity.normalize_or_zero(),
            &*shape,
            &mut contacts,
            with,
        );
        self.store_active_contacts(world, contacts);
    }

    /// Re-estimates the ground velocity from the ground body (no collision detection, so
    /// cheaper but less accurate than `refresh_contacts`).
    pub fn update_ground_velocity(&mut self, world: &PhysicsWorld) {
        if let Some(body) = world
            .body(self.base.ground_body_id)
            .filter(|b| b.is_in_broad_phase())
        {
            let (linear, angular) = self.adjusted_body_velocity(body);
            self.base.ground_velocity = self.character_ground_velocity(
                body.center_of_mass_position(),
                linear,
                angular,
                self.last_delta_time,
            );
        }
    }

    /// Moves to `position`, where the character touches `contact`, and refreshes the contacts.
    fn move_to_contact(
        &mut self,
        world: &mut PhysicsWorld,
        position: RVec3,
        contact: &CharacterContact,
        with: &CollideWith,
    ) {
        self.set_position(position, world);
        self.contact_added(contact, &mut CharacterContactSettings::default());
        let mut contacts = Vec::with_capacity(self.max_num_hits as usize + 1);
        let shape = self.base.shape.clone();
        self.max_hits_exceeded = self.get_contacts_at_position(
            world,
            self.position,
            self.linear_velocity.normalize_or_zero(),
            &*shape,
            &mut contacts,
            with,
        );
        // The contact we moved to collides.
        let mut found = false;
        for c in &mut contacts {
            if c.body_b == contact.body_b && c.sub_shape_id_b == contact.sub_shape_id_b {
                c.had_collision = true;
                found = true;
            }
        }
        if !found {
            let mut copy = contact.clone();
            copy.had_collision = true;
            contacts.push(copy);
        }
        self.store_active_contacts(world, contacts);
        debug_assert!(self.base.ground_state != GroundState::InAir);
        self.update_inner_body_transform(world);
    }

    /// Switches the shape (e.g. to crouch). Unless `max_penetration_depth` is `f32::MAX`, the
    /// switch is refused when the new shape would penetrate a non-sensor deeper than that.
    /// Call `set_inner_body_shape` afterwards if needed.
    pub fn set_shape(
        &mut self,
        shape: ShapeRef,
        max_penetration_depth: f32,
        world: &mut PhysicsWorld,
        with: &CollideWith,
    ) -> bool {
        if Arc::ptr_eq(&shape, &self.base.shape) {
            return true;
        }
        if max_penetration_depth < f32::MAX {
            let mut contacts = Vec::with_capacity(self.max_num_hits as usize);
            self.max_hits_exceeded = self.get_contacts_at_position(
                world,
                self.position,
                self.linear_velocity.normalize_or_zero(),
                &*shape,
                &mut contacts,
                with,
            );
            if contacts
                .iter()
                .any(|c| c.distance < -max_penetration_depth && !c.is_sensor_b)
            {
                return false;
            }
            self.store_active_contacts(world, contacts);
        }
        self.base.shape = shape;
        true
    }

    /// The character moved into a steep slope (e.g. a wall) while moving with
    /// `linear_velocity`: it may be a stair to walk up with `walk_stairs`.
    pub fn can_walk_stairs(&self, linear_velocity: Vec3A) -> bool {
        if !self.base.is_supported() {
            return false;
        }
        let up = self.base.up;
        let horizontal_velocity = linear_velocity - linear_velocity.dot(up) * up;
        if is_near_zero(horizontal_velocity, 1.0e-6) {
            return false;
        }
        self.active_contacts.iter().any(|c| {
            c.had_collision
                && !c.was_discarded
                && c.surface_normal
                    .dot(horizontal_velocity - c.linear_velocity)
                    < 0.0
                && self.base.is_slope_too_steep(c.surface_normal)
        })
    }

    /// Tries to step up a stair: sweep up by `step_up`, forward by `step_forward`, then down
    /// again (plus `step_down_extra`). When the floor found there is too steep (the side of a
    /// step at high frame rates), the floor is tested again `step_forward_test` from the up
    /// position. Returns whether the character moved.
    #[allow(clippy::too_many_arguments)]
    pub fn walk_stairs(
        &mut self,
        dt: f32,
        step_up: Vec3A,
        step_forward: Vec3A,
        step_forward_test: Vec3A,
        step_down_extra: Vec3A,
        world: &mut PhysicsWorld,
        with: &CollideWith,
    ) -> bool {
        self.start_tracking_contact_changes();
        let result = self.walk_stairs_internal(
            dt,
            step_up,
            step_forward,
            step_forward_test,
            step_down_extra,
            world,
            with,
        );
        self.finish_tracking_contact_changes();
        result
    }

    #[allow(clippy::too_many_arguments)]
    fn walk_stairs_internal(
        &mut self,
        dt: f32,
        step_up: Vec3A,
        step_forward: Vec3A,
        step_forward_test: Vec3A,
        step_down_extra: Vec3A,
        world: &mut PhysicsWorld,
        with: &CollideWith,
    ) -> bool {
        let up_axis = self.base.up;
        // Moving up ignores initial collisions and the padding on the sides, which makes it
        // easier.
        let mut up = step_up;
        if let Some(contact) = self.validate_movement(world, self.position, up, &[], with) {
            if contact.fraction < 1.0e-6 {
                return false;
            }
            up *= contact.fraction;
        }
        let up_position = self.position + to_rvec3(up);
        let walk_stairs = |s: &CharacterVirtualTraceSettings| s.walk_stairs;
        self.trace_arrow(walk_stairs, self.position, up_position, Color::WHITE);

        // Steep slopes we push into (before `move_shape` changes the active contacts).
        let character_velocity = step_forward / dt;
        let steep_slope_normals: Vec<Vec3A> = self
            .active_contacts
            .iter()
            .filter(|c| {
                c.had_collision
                    && !c.was_discarded
                    && c.surface_normal.dot(character_velocity - c.linear_velocity) < 0.0
                    && self.base.is_slope_too_steep(c.surface_normal)
            })
            .map(|c| c.surface_normal)
            .collect();
        if steep_slope_normals.is_empty() {
            return false;
        }

        // Horizontal movement.
        let new_position = self.move_shape(
            world,
            up_position,
            character_velocity,
            dt,
            false,
            false,
            with,
        );
        let horizontal_movement = to_vec3a(new_position - up_position);
        let horizontal_movement_sq = horizontal_movement.length_squared();
        if horizontal_movement_sq < 1.0e-8 {
            return false;
        }

        // Sliding along the slopes is no progress: walking the stairs would add speed on top
        // of the normal movement.
        let step_forward_length = step_forward.length();
        let step_forward_normalized = step_forward / step_forward_length;
        let made_progress = steep_slope_normals.iter().any(|&normal| {
            let direction = normal.dot(up_axis) * up_axis - normal;
            let direction_len = direction.length();
            if direction_len <= 1.0e-6 {
                return false;
            }
            let direction = direction / direction_len;
            // Within 45 degrees of forward, and at least 5% of the step.
            direction.dot(step_forward_normalized) > std::f32::consts::FRAC_1_SQRT_2
                && direction.dot(horizontal_movement) > 0.05 * step_forward_length
        });
        if !made_progress {
            return false;
        }
        self.trace_arrow(walk_stairs, up_position, new_position, Color::WHITE);

        // Down as far as we went up, plus the extra.
        let down = -up + step_down_extra;
        let Some(contact) = self.get_first_contact_for_sweep(world, new_position, down, &[], with)
        else {
            // No floor: in mid air.
            return false;
        };
        let final_position = new_position + to_rvec3(contact.fraction * down);
        let mut surface_normal = contact.surface_normal;
        let too_steep = self.base.is_slope_too_steep(surface_normal);
        let color = if too_steep { Color::RED } else { Color::WHITE };
        self.trace_arrow(walk_stairs, new_position, final_position, color);
        let normal = contact.position + to_rvec3(contact.surface_normal);
        self.trace_arrow(walk_stairs, contact.position, normal, color);
        self.trace_shape_at(walk_stairs, final_position, color);

        if too_steep {
            if is_near_zero(step_forward_test, 1.0e-12) {
                return false;
            }
            // A small step forward may hit the edge of the step with a too horizontal normal:
            // test the floor further along.
            let test_position = self.move_shape(
                world,
                up_position,
                step_forward_test / dt,
                dt,
                false,
                false,
                with,
            );
            let test_horizontal_movement_sq =
                to_vec3a(test_position - up_position).length_squared();
            if test_horizontal_movement_sq <= horizontal_movement_sq + 1.0e-8 {
                return false;
            }
            self.trace_arrow(walk_stairs, up_position, test_position, Color::CYAN);
            let Some(test_contact) =
                self.get_first_contact_for_sweep(world, test_position, down, &[], with)
            else {
                return false;
            };
            surface_normal = test_contact.surface_normal;
            let too_steep = self.base.is_slope_too_steep(surface_normal);
            let landed = test_position + to_rvec3(test_contact.fraction * down);
            let color = if too_steep { Color::RED } else { Color::CYAN };
            self.trace_arrow(walk_stairs, test_position, landed, color);
            let normal = test_contact.position + to_rvec3(test_contact.surface_normal);
            self.trace_arrow(walk_stairs, test_contact.position, normal, color);
            self.trace_shape_at(walk_stairs, landed, color);
            if too_steep {
                return false;
            }
        }

        // No height gained: pointless.
        if to_vec3a(final_position - self.position).dot(surface_normal) < 1.0e-4 {
            return false;
        }

        self.move_to_contact(world, final_position, &contact, with);
        // The contact normal may be too steep while the forward test found a walkable floor.
        self.base.ground_state = GroundState::OnGround;
        true
    }

    /// Keeps the character on the floor: sweeps down by `step_down` and moves onto the floor
    /// if it finds one. Without this a character running over a small step loses contact
    /// (its vertical velocity is zero). Returns whether it moved.
    pub fn stick_to_floor(
        &mut self,
        step_down: Vec3A,
        world: &mut PhysicsWorld,
        with: &CollideWith,
    ) -> bool {
        self.start_tracking_contact_changes();
        let result =
            match self.get_first_contact_for_sweep(world, self.position, step_down, &[], with) {
                Some(contact) => {
                    let new_position = self.position + to_rvec3(contact.fraction * step_down);
                    let stick = |s: &CharacterVirtualTraceSettings| s.stick_to_floor;
                    self.trace_arrow(stick, self.position, new_position, Color::ORANGE);
                    self.trace_shape_at(stick, new_position, Color::ORANGE);
                    self.move_to_contact(world, new_position, &contact, with);
                    true
                }
                None => false,
            };
        self.finish_tracking_contact_changes();
        result
    }

    /// `update` plus `stick_to_floor` and `walk_stairs`. Set the velocity first, typically:
    /// on ground and not moving away from it: ground velocity + input + jump + dt * gravity;
    /// otherwise: current vertical velocity + input + dt * gravity.
    pub fn extended_update(
        &mut self,
        dt: f32,
        gravity: Vec3A,
        settings: &ExtendedUpdateSettings,
        world: &mut PhysicsWorld,
        with: &CollideWith,
    ) {
        self.start_tracking_contact_changes();
        let up = self.base.up;

        let desired_velocity = self.linear_velocity;
        self.linear_velocity = self.cancel_velocity_towards_steep_slopes(desired_velocity);

        let old_position = self.position;
        let mut ground_to_air = self.base.is_supported();
        self.update(dt, gravity, world, with);
        if self.base.is_supported() {
            ground_to_air = false;
        }

        // Went from supported to not supported: stick to the floor unless moving up.
        if ground_to_air && !is_near_zero(settings.stick_to_floor_step_down, 1.0e-12) {
            let velocity = to_vec3a(self.position - old_position).dot(up) / dt;
            if velocity <= 1.0e-6 {
                self.stick_to_floor(settings.stick_to_floor_step_down, world, with);
            }
        }

        if !is_near_zero(settings.walk_stairs_step_up, 1.0e-12) {
            let mut desired_horizontal_step = desired_velocity * dt;
            desired_horizontal_step -= desired_horizontal_step.dot(up) * up;
            let desired_horizontal_step_len = desired_horizontal_step.length();
            if desired_horizontal_step_len > 0.0 {
                // Only movement in the desired direction counts (sliding downhill while
                // climbing is no progress).
                let mut achieved_horizontal_step = to_vec3a(self.position - old_position);
                achieved_horizontal_step -= achieved_horizontal_step.dot(up) * up;
                let step_forward_normalized = desired_horizontal_step / desired_horizontal_step_len;
                let achieved_horizontal_step_len = achieved_horizontal_step
                    .dot(step_forward_normalized)
                    .max(0.0);

                if achieved_horizontal_step_len + 1.0e-4 < desired_horizontal_step_len
                    && self.can_walk_stairs(desired_velocity)
                {
                    // Test towards the contact that opposes the movement most, so stairs can be
                    // walked at an angle.
                    let mut walk_stairs_direction = step_forward_normalized;
                    let mut max_dot = settings.walk_stairs_cos_angle_forward_contact;
                    for c in &self.active_contacts {
                        if c.had_collision
                            && !c.was_discarded
                            && c.surface_normal.dot(desired_velocity - c.linear_velocity) < 0.0
                            && self.base.is_slope_too_steep(c.surface_normal)
                        {
                            let test = c.surface_normal.dot(up) * up - c.surface_normal;
                            let test_len = test.length();
                            if test_len > 1.0e-6 {
                                let test = test / test_len;
                                let dot = test.dot(step_forward_normalized);
                                if dot > max_dot {
                                    walk_stairs_direction = test;
                                    max_dot = dot;
                                }
                            }
                        }
                    }
                    // A minimum step forward: at high frame rates the step is too small to get
                    // onto the stair.
                    let step_forward = walk_stairs_direction
                        * settings
                            .walk_stairs_min_step_forward
                            .max(desired_horizontal_step_len - achieved_horizontal_step_len);
                    let step_forward_test =
                        walk_stairs_direction * settings.walk_stairs_step_forward_test;
                    self.walk_stairs(
                        dt,
                        settings.walk_stairs_step_up,
                        step_forward,
                        step_forward_test,
                        settings.walk_stairs_step_down_extra,
                        world,
                        with,
                    );
                }
            }
        }
        self.finish_tracking_contact_changes();
    }
}

/// Moves `fraction` back so the shape (placed by `start`, scaled by `scale`) stops at
/// `polygon` (the hit face inflated by the padding). False when the shape type is not
/// supported.
fn correct_fraction_for_character_padding(
    shape: &dyn Shape,
    start: &Affine3A,
    displacement: Vec3A,
    scale: Vec3A,
    polygon: &impl ConvexObject,
    fraction: &mut f32,
) -> bool {
    if shape.shape_type() == ShapeType::Convex {
        let Some(convex) = shape.as_convex() else {
            return false;
        };
        let support = convex.support_function(SupportMode::IncludeConvexRadius, scale);
        return GjkClosestPoint::default().cast_shape(
            start,
            displacement,
            DEFAULT_COLLISION_TOLERANCE,
            &support,
            polygon,
            fraction,
        );
    }
    if let Some(rt) = shape.downcast_ref::<RotatedTranslatedShape>() {
        return correct_fraction_for_character_padding(
            &**rt.inner_shape(),
            &(*start * Affine3A::from_quat(rt.rotation())),
            displacement,
            rt.transform_scale(scale),
            polygon,
            fraction,
        );
    }
    if let Some(scaled) = shape.downcast_ref::<ScaledShape>() {
        return correct_fraction_for_character_padding(
            &**scaled.inner_shape(),
            start,
            displacement,
            scale * scaled.scale(),
            polygon,
            fraction,
        );
    }
    if let Some(compound) = shape.as_compound() {
        let mut corrected = false;
        for sub in compound.sub_shapes() {
            corrected |= correct_fraction_for_character_padding(
                &*sub.shape,
                &(*start * sub.local_transform_no_scale(scale)),
                displacement,
                sub.transform_scale(scale),
                polygon,
                fraction,
            );
        }
        return corrected;
    }
    debug_assert!(
        false,
        "shape type not supported by the character padding correction"
    );
    false
}

/// Collects contacts around the character, merging near duplicates when the hit budget runs
/// out.
struct ContactCollector<'a> {
    world: &'a PhysicsWorld,
    character: &'a CharacterVirtual,
    base_offset: RVec3,
    contacts: &'a mut Vec<CharacterContact>,
    max_hits: usize,
    hit_reduction_cos_max_angle: f32,
    max_hits_exceeded: bool,
    early_out: f32,
}

impl ContactCollector<'_> {
    /// Makes room for one more contact; false when the budget is exhausted.
    fn make_room(&mut self) -> bool {
        if self.contacts.len() < self.max_hits {
            return true;
        }
        self.max_hits_exceeded = true;
        if self.hit_reduction_cos_max_angle > -1.0 {
            // Of two contacts with the same body and nearly the same normal, drop the farther.
            let contacts = &mut *self.contacts;
            let mut i = contacts.len() as isize - 1;
            while i >= 0 {
                let mut j = i - 1;
                while j >= 0 {
                    let (iu, ju) = (i as usize, j as usize);
                    if contacts[iu].is_same_body(&contacts[ju])
                        && contacts[iu].contact_normal.dot(contacts[ju].contact_normal)
                            > self.hit_reduction_cos_max_angle
                    {
                        let i_is_last = iu == contacts.len() - 1;
                        if contacts[iu].distance > contacts[ju].distance {
                            // `i` now holds an element that was already processed.
                            contacts.swap_remove(iu);
                            break;
                        }
                        contacts.swap_remove(ju);
                        // `i` moved to `j`; it is visited again later.
                        if i_is_last {
                            break;
                        }
                    }
                    j -= 1;
                }
                i -= 1;
            }
        }
        if self.contacts.len() >= self.max_hits {
            self.force_early_out();
            return false;
        }
        true
    }
}

impl CollisionCollector<CollideShapeResult> for ContactCollector<'_> {
    fn add_hit(&mut self, hit: &CollideShapeResult) {
        if !self.make_room() {
            return;
        }
        if let Some(body) = self
            .world
            .body(hit.body_id2)
            .filter(|b| b.is_in_broad_phase())
        {
            let mut contact = CharacterContact::default();
            self.character
                .fill_contact_properties(&mut contact, body, self.base_offset, hit);
            contact.fraction = 0.0;
            self.contacts.push(contact);
        }
    }
    fn early_out_fraction(&self) -> f32 {
        self.early_out
    }
    fn reset_early_out_fraction(&mut self, fraction: f32) {
        self.early_out = fraction;
    }
}

impl CharacterCollector<CollideShapeResult> for ContactCollector<'_> {
    fn add_character_hit(&mut self, other: &CharacterVirtual, hit: &CollideShapeResult) {
        if !self.make_room() {
            return;
        }
        let mut contact = CharacterContact::default();
        CharacterVirtual::fill_character_contact_properties(
            &mut contact,
            other,
            self.base_offset,
            hit.penetration_axis,
            hit.contact_point_on2,
            hit.penetration_depth,
            hit.sub_shape_id2,
        );
        contact.fraction = 0.0;
        self.contacts.push(contact);
    }
}

/// Keeps the first cast hit that would penetrate deeper than the collision tolerance.
struct ContactCastCollector<'a, const IGNORE_INITIAL_OVERLAP: bool> {
    world: &'a PhysicsWorld,
    character: &'a CharacterVirtual,
    base_offset: RVec3,
    displacement: Vec3A,
    ignored: &'a [CharacterContactKey],
    contact: &'a mut CharacterContact,
    early_out: f32,
}

impl<const IGNORE_INITIAL_OVERLAP: bool> ContactCastCollector<'_, IGNORE_INITIAL_OVERLAP> {
    /// Hits we care about: closer than the best so far (the world and the characters are
    /// searched separately), not at the start when ignoring overlaps, and not moving away.
    fn wants(&self, hit: &ShapeCastResult) -> bool {
        hit.fraction < self.contact.fraction
            && (!IGNORE_INITIAL_OVERLAP || hit.fraction > 0.0)
            && hit.penetration_axis.dot(self.displacement) > 0.0
            && !self
                .ignored
                .iter()
                .any(|c| c.body_b == hit.body_id2 && c.sub_shape_id_b == hit.sub_shape_id2)
    }

    fn consider(&mut self, mut contact: CharacterContact, fraction: f32) {
        contact.fraction = fraction;
        if contact.distance + contact.contact_normal.dot(self.displacement)
            < -self.character.collision_tolerance
            && self.character.validate_contact(&contact)
        {
            *self.contact = contact;
            self.early_out = self.early_out.min(fraction);
        }
    }
}

impl<const IGNORE_INITIAL_OVERLAP: bool> CollisionCollector<ShapeCastResult>
    for ContactCastCollector<'_, IGNORE_INITIAL_OVERLAP>
{
    fn add_hit(&mut self, hit: &ShapeCastResult) {
        if !self.wants(hit) {
            return;
        }
        let Some(body) = self
            .world
            .body(hit.body_id2)
            .filter(|b| b.is_in_broad_phase())
        else {
            return;
        };
        // Sweeps report no added callbacks, so sensors can be skipped.
        if body.is_sensor() {
            return;
        }
        let mut contact = CharacterContact::default();
        let as_collide = CollideShapeResult {
            contact_point_on1: hit.contact_point_on1,
            contact_point_on2: hit.contact_point_on2,
            penetration_axis: hit.penetration_axis,
            penetration_depth: hit.penetration_depth,
            sub_shape_id1: hit.sub_shape_id1,
            sub_shape_id2: hit.sub_shape_id2,
            body_id2: hit.body_id2,
            ..Default::default()
        };
        self.character
            .fill_contact_properties(&mut contact, body, self.base_offset, &as_collide);
        self.consider(contact, hit.fraction);
    }
    fn early_out_fraction(&self) -> f32 {
        self.early_out
    }
    fn reset_early_out_fraction(&mut self, fraction: f32) {
        self.early_out = fraction;
    }
}

impl<const IGNORE_INITIAL_OVERLAP: bool> CharacterCollector<ShapeCastResult>
    for ContactCastCollector<'_, IGNORE_INITIAL_OVERLAP>
{
    fn add_character_hit(&mut self, other: &CharacterVirtual, hit: &ShapeCastResult) {
        if !self.wants(hit) {
            return;
        }
        let mut contact = CharacterContact::default();
        CharacterVirtual::fill_character_contact_properties(
            &mut contact,
            other,
            self.base_offset,
            hit.penetration_axis,
            hit.contact_point_on2,
            hit.penetration_depth,
            hit.sub_shape_id2,
        );
        self.consider(contact, hit.fraction);
    }
}

impl CharacterVirtual {
    /// Writes what moving the character changes: the ground, position, rotation, velocity, the
    /// last time step and the contacts it collided with (used at the start of the next update).
    pub fn save_state(&self, out: &mut dyn crate::stream::StreamOut) {
        self.base.save_state(out);
        out.write(&self.position);
        out.write(&self.rotation);
        out.write(&self.linear_velocity);
        out.write(&self.last_delta_time);
        out.write(&self.max_hits_exceeded);
        let contacts: Vec<_> = self
            .active_contacts
            .iter()
            .filter(|c| c.had_collision)
            .collect();
        out.write(&(contacts.len() as u32));
        for c in contacts {
            out.write(c);
        }
    }

    /// Reads what [`save_state`](Self::save_state) wrote. The inner body is not moved: restore
    /// the world state too, or call `set_position`. A position outside the world, a rotation
    /// that is not normalized or a negative time step fails the stream.
    pub fn restore_state(&mut self, inp: &mut dyn crate::stream::StreamIn) {
        self.base.restore_state(inp);
        inp.read(&mut self.position);
        inp.read(&mut self.rotation);
        inp.read(&mut self.linear_velocity);
        inp.read(&mut self.last_delta_time);
        inp.read(&mut self.max_hits_exceeded);
        // Only contacts with a collision were saved; drop the others so a validating read
        // compares like with like.
        self.active_contacts.retain(|c| c.had_collision);
        inp.read(&mut self.active_contacts);
        let valid = crate::serialize::fits(to_vec3a(self.position))
            && self.rotation.is_normalized()
            && self.last_delta_time >= 0.0;
        if !valid {
            inp.fail();
        }
    }
}
