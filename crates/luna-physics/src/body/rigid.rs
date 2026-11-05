use crate::body::{BodyCreationSettings, BodyId, MotionProperties, MotionType};
use crate::geometry::AABox;
use crate::layers::{BroadPhaseLayer, BroadPhaseLayerInterface, CollisionGroup, ObjectLayer};
use crate::material::MaterialRef;
use crate::math::{Affine3A, Quat, RVec3, Vec3A, to_rvec3, to_vec3a};
use crate::query::TransformedShape;
use crate::shape::{ShapeRef, SubShapeId, SubShapeIdCreator};

const IS_SENSOR: u8 = 1 << 0;
const COLLIDE_KINEMATIC_VS_NON_DYNAMIC: u8 = 1 << 1;
const IS_IN_BROAD_PHASE: u8 = 1 << 2;
const USE_MANIFOLD_REDUCTION: u8 = 1 << 4;
const APPLY_GYROSCOPIC_FORCE: u8 = 1 << 5;
const ENHANCED_INTERNAL_EDGE_REMOVAL: u8 = 1 << 6;

/// A rigid body. Created and owned by the world; reached through its [`BodyId`].
///
/// Hot data first: center of mass position, rotation and world bounds (what the broadphase and
/// narrow phase read), then shape, motion properties and the rarely read settings.
#[derive(Debug)]
#[repr(C, align(16))]
pub struct Body {
    /// World position of the center of mass.
    position: RVec3,
    rotation: Quat,
    bounds: AABox,
    shape: ShapeRef,
    motion: Option<Box<MotionProperties>>,
    user_data: u64,
    collision_group: CollisionGroup,
    friction: f32,
    restitution: f32,
    pub(crate) id: BodyId,
    object_layer: ObjectLayer,
    broad_phase_layer: BroadPhaseLayer,
    motion_type: MotionType,
    flags: u8,
}

impl Body {
    /// A body without id; give it one by adding it to a world.
    pub(crate) fn new(settings: &BodyCreationSettings, bp: &dyn BroadPhaseLayerInterface) -> Self {
        let mut body = Self {
            position: RVec3::ZERO,
            rotation: Quat::IDENTITY,
            bounds: AABox::EMPTY,
            shape: settings.shape.clone(),
            motion: settings
                .has_mass_properties()
                .then(|| Box::new(MotionProperties::new())),
            user_data: 0,
            collision_group: CollisionGroup::default(),
            friction: 0.0,
            restitution: 0.0,
            id: BodyId::INVALID,
            object_layer: 0,
            broad_phase_layer: BroadPhaseLayer(0),
            motion_type: MotionType::Static,
            flags: 0,
        };
        body.apply_body_creation_settings(settings, bp);
        body
    }

    /// Overwrites everything with `settings`; the body must not be in the broadphase and must
    /// have motion properties if the settings need them.
    pub(crate) fn apply_body_creation_settings(
        &mut self,
        s: &BodyCreationSettings,
        bp: &dyn BroadPhaseLayerInterface,
    ) {
        assert!(
            !self.is_in_broad_phase(),
            "remove the body before applying settings"
        );
        self.shape = s.shape.clone();
        self.user_data = s.user_data;
        self.friction = s.friction;
        self.restitution = s.restitution;
        self.motion_type = s.motion_type;
        self.set_flag(IS_SENSOR, s.is_sensor);
        self.set_flag(
            COLLIDE_KINEMATIC_VS_NON_DYNAMIC,
            s.collide_kinematic_vs_non_dynamic,
        );
        self.set_flag(USE_MANIFOLD_REDUCTION, s.use_manifold_reduction);
        self.set_flag(APPLY_GYROSCOPIC_FORCE, s.apply_gyroscopic_force);
        self.set_flag(
            ENHANCED_INTERNAL_EDGE_REMOVAL,
            s.enhanced_internal_edge_removal,
        );
        self.set_object_layer_internal(s.object_layer, bp);
        self.collision_group = s.collision_group.clone();
        if s.has_mass_properties() {
            let mp = self
                .motion
                .as_deref_mut()
                .expect("body was created without motion properties");
            mp.linear_damping = s.linear_damping;
            mp.angular_damping = s.angular_damping;
            mp.max_linear_velocity = s.max_linear_velocity;
            mp.max_angular_velocity = s.max_angular_velocity;
            mp.set_mass_properties(s.allowed_dofs, &s.mass_properties());
            mp.set_linear_velocity(s.linear_velocity);
            mp.set_angular_velocity(s.angular_velocity);
            mp.gravity_factor = s.gravity_factor;
            mp.num_velocity_steps_override = s.num_velocity_steps_override;
            mp.num_position_steps_override = s.num_position_steps_override;
            mp.motion_quality = s.motion_quality;
            mp.allow_sleeping = s.allow_sleeping;
        }
        self.set_position_and_rotation_internal(s.position, s.rotation);
    }

    /// The settings that recreate this body; mass is always reported as provided.
    pub fn body_creation_settings(&self) -> BodyCreationSettings {
        let mut s = BodyCreationSettings::new(
            self.shape.clone(),
            self.position(),
            self.rotation,
            self.motion_type,
            self.object_layer,
        );
        s.user_data = self.user_data;
        s.collision_group = self.collision_group.clone();
        s.is_sensor = self.is_sensor();
        s.collide_kinematic_vs_non_dynamic = self.collide_kinematic_vs_non_dynamic();
        s.use_manifold_reduction = self.use_manifold_reduction();
        s.apply_gyroscopic_force = self.apply_gyroscopic_force();
        s.enhanced_internal_edge_removal = self.enhanced_internal_edge_removal();
        s.friction = self.friction;
        s.restitution = self.restitution;
        s.override_mass_properties = crate::body::OverrideMassProperties::MassAndInertiaProvided;
        s.allow_dynamic_or_kinematic = self.motion.is_some();
        match self.motion.as_deref() {
            Some(mp) => {
                s.linear_velocity = mp.linear_velocity;
                s.angular_velocity = mp.angular_velocity;
                s.allowed_dofs = mp.allowed_dofs;
                s.motion_quality = mp.motion_quality;
                s.allow_sleeping = mp.allow_sleeping;
                s.linear_damping = mp.linear_damping;
                s.angular_damping = mp.angular_damping;
                s.max_linear_velocity = mp.max_linear_velocity;
                s.max_angular_velocity = mp.max_angular_velocity;
                s.gravity_factor = mp.gravity_factor;
                s.num_velocity_steps_override = mp.num_velocity_steps_override;
                s.num_position_steps_override = mp.num_position_steps_override;
                s.mass_properties_override = mp.mass_properties();
            }
            None => {
                s.linear_damping = 0.0;
                s.angular_damping = 0.0;
                s.max_linear_velocity = 0.0;
                s.max_angular_velocity = 0.0;
                s.mass_properties_override.mass = f32::MAX;
                s.mass_properties_override.inertia =
                    crate::math::Mat3A::from_diagonal(glam::Vec3::splat(f32::MAX));
            }
        }
        s
    }

    fn set_flag(&mut self, flag: u8, on: bool) {
        if on {
            self.flags |= flag;
        } else {
            self.flags &= !flag;
        }
    }

    pub fn id(&self) -> BodyId {
        self.id
    }

    pub fn motion_type(&self) -> MotionType {
        self.motion_type
    }

    pub fn is_static(&self) -> bool {
        self.motion_type == MotionType::Static
    }

    pub fn is_kinematic(&self) -> bool {
        self.motion_type == MotionType::Kinematic
    }

    pub fn is_dynamic(&self) -> bool {
        self.motion_type == MotionType::Dynamic
    }

    /// Changes the motion type; a body created static needs `allow_dynamic_or_kinematic`.
    pub(crate) fn set_motion_type(&mut self, motion_type: MotionType) {
        assert!(
            motion_type == MotionType::Static || self.motion.is_some(),
            "create the body with allow_dynamic_or_kinematic to make it movable"
        );
        self.motion_type = motion_type;
    }

    /// True when in the active body list (only kinematic and dynamic bodies can be).
    pub fn is_active(&self) -> bool {
        self.index_in_active_bodies() != MotionProperties::INACTIVE
    }

    /// Position in the active list, `MotionProperties::INACTIVE` when not active.
    pub fn index_in_active_bodies(&self) -> u32 {
        self.motion
            .as_ref()
            .map_or(MotionProperties::INACTIVE, |m| m.index_in_active_bodies)
    }

    pub fn is_in_broad_phase(&self) -> bool {
        self.flags & IS_IN_BROAD_PHASE != 0
    }

    pub(crate) fn set_in_broad_phase(&mut self, on: bool) {
        self.set_flag(IS_IN_BROAD_PHASE, on);
    }

    pub fn is_sensor(&self) -> bool {
        self.flags & IS_SENSOR != 0
    }

    pub fn set_is_sensor(&mut self, on: bool) {
        self.set_flag(IS_SENSOR, on);
    }

    pub fn collide_kinematic_vs_non_dynamic(&self) -> bool {
        self.flags & COLLIDE_KINEMATIC_VS_NON_DYNAMIC != 0
    }

    pub fn set_collide_kinematic_vs_non_dynamic(&mut self, on: bool) {
        self.set_flag(COLLIDE_KINEMATIC_VS_NON_DYNAMIC, on);
    }

    pub fn use_manifold_reduction(&self) -> bool {
        self.flags & USE_MANIFOLD_REDUCTION != 0
    }

    pub fn set_use_manifold_reduction(&mut self, on: bool) {
        self.set_flag(USE_MANIFOLD_REDUCTION, on);
    }

    pub fn apply_gyroscopic_force(&self) -> bool {
        self.flags & APPLY_GYROSCOPIC_FORCE != 0
    }

    pub fn set_apply_gyroscopic_force(&mut self, on: bool) {
        self.set_flag(APPLY_GYROSCOPIC_FORCE, on);
    }

    pub fn enhanced_internal_edge_removal(&self) -> bool {
        self.flags & ENHANCED_INTERNAL_EDGE_REMOVAL != 0
    }

    pub fn set_enhanced_internal_edge_removal(&mut self, on: bool) {
        self.set_flag(ENHANCED_INTERNAL_EDGE_REMOVAL, on);
    }

    pub fn object_layer(&self) -> ObjectLayer {
        self.object_layer
    }

    pub fn broad_phase_layer(&self) -> BroadPhaseLayer {
        self.broad_phase_layer
    }

    pub(crate) fn set_object_layer_internal(
        &mut self,
        layer: ObjectLayer,
        bp: &dyn BroadPhaseLayerInterface,
    ) {
        self.object_layer = layer;
        self.broad_phase_layer = bp.broad_phase_layer(layer);
    }

    pub fn collision_group(&self) -> &CollisionGroup {
        &self.collision_group
    }

    pub fn set_collision_group(&mut self, group: CollisionGroup) {
        self.collision_group = group;
    }

    pub fn friction(&self) -> f32 {
        self.friction
    }

    pub fn set_friction(&mut self, friction: f32) {
        self.friction = friction;
    }

    pub fn restitution(&self) -> f32 {
        self.restitution
    }

    pub fn set_restitution(&mut self, restitution: f32) {
        self.restitution = restitution;
    }

    pub fn user_data(&self) -> u64 {
        self.user_data
    }

    pub fn set_user_data(&mut self, user_data: u64) {
        self.user_data = user_data;
    }

    pub fn shape(&self) -> &ShapeRef {
        &self.shape
    }

    pub fn motion_properties(&self) -> Option<&MotionProperties> {
        self.motion.as_deref()
    }

    pub(crate) fn motion_properties_mut(&mut self) -> Option<&mut MotionProperties> {
        self.motion.as_deref_mut()
    }

    /// Linear velocity of the center of mass (zero for bodies without motion properties).
    pub fn linear_velocity(&self) -> Vec3A {
        self.motion
            .as_ref()
            .map_or(Vec3A::ZERO, |m| m.linear_velocity)
    }

    pub fn angular_velocity(&self) -> Vec3A {
        self.motion
            .as_ref()
            .map_or(Vec3A::ZERO, |m| m.angular_velocity)
    }

    /// Position of the body origin (not the center of mass).
    pub fn position(&self) -> RVec3 {
        self.position - to_rvec3(self.rotation * self.shape.center_of_mass())
    }

    pub fn rotation(&self) -> Quat {
        self.rotation
    }

    pub fn center_of_mass_position(&self) -> RVec3 {
        self.position
    }

    /// Body origin transform (translation in single precision).
    pub fn world_transform(&self) -> Affine3A {
        Affine3A::from_rotation_translation(self.rotation, to_vec3a(self.position()).into())
    }

    /// Center of mass transform (translation in single precision).
    pub fn center_of_mass_transform(&self) -> Affine3A {
        Affine3A::from_rotation_translation(self.rotation, to_vec3a(self.position).into())
    }

    pub fn inverse_center_of_mass_transform(&self) -> Affine3A {
        self.center_of_mass_transform().inverse()
    }

    pub fn world_space_bounds(&self) -> &AABox {
        &self.bounds
    }

    /// Places the body origin at `position` with `rotation` and recomputes its bounds; the
    /// broadphase is not notified.
    pub(crate) fn set_position_and_rotation_internal(&mut self, position: RVec3, rotation: Quat) {
        self.position = position + to_rvec3(rotation * self.shape.center_of_mass());
        self.rotation = rotation;
        self.bounds = self
            .shape
            .world_space_bounds(&self.center_of_mass_transform(), Vec3A::ONE);
    }

    /// The shape placed in the world, for queries.
    pub fn transformed_shape(&self) -> TransformedShape {
        TransformedShape::new(
            self.position,
            self.rotation,
            self.shape.clone(),
            self.id,
            SubShapeIdCreator::new(),
        )
    }

    /// World space surface normal of sub shape `id` at world position `position`.
    pub fn world_space_surface_normal(&self, id: SubShapeId, position: RVec3) -> Vec3A {
        let local = self.rotation.inverse() * to_vec3a(position - self.position);
        (self.rotation * self.shape.surface_normal(id, local)).normalize()
    }

    pub fn material(&self, id: SubShapeId) -> &MaterialRef {
        self.shape.material(id)
    }

    /// Whether active `self` and `other` should form a broadphase pair: someone must be dynamic
    /// (or kinematic vs sensor, or opted in), each pair is reported once (lower active index
    /// first; inactive and static bodies sort last) and the collision groups must agree.
    pub fn find_colliding_pairs_can_collide(&self, other: &Body) -> bool {
        if !self.collide_kinematic_vs_non_dynamic()
            && !other.collide_kinematic_vs_non_dynamic()
            && !self.is_dynamic()
            && !other.is_dynamic()
            && !(self.is_kinematic() && other.is_sensor())
            && !(other.is_kinematic() && self.is_sensor())
        {
            return false;
        }
        let index1 = self.index_in_active_bodies();
        debug_assert!(
            index1 != MotionProperties::INACTIVE,
            "body 1 must be active"
        );
        if index1 >= other.index_in_active_bodies() {
            return false;
        }
        self.collision_group.can_collide(&other.collision_group)
    }
}
