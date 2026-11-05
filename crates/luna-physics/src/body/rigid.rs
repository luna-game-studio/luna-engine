use crate::body::{BodyCreationSettings, BodyId, MotionProperties, MotionType};
use crate::geometry::AABox;
use crate::layers::{BroadPhaseLayer, BroadPhaseLayerInterface, CollisionGroup, ObjectLayer};
use crate::material::MaterialRef;
use crate::math::{Affine3A, Mat3A, Quat, RVec3, Vec3A, to_rvec3, to_vec3a};
use crate::query::TransformedShape;
use crate::shape::{ShapeRef, SubShapeId, SubShapeIdCreator};
use crate::stream::{StreamIn, StreamOut};

const IS_SENSOR: u8 = 1 << 0;
const COLLIDE_KINEMATIC_VS_NON_DYNAMIC: u8 = 1 << 1;
const IS_IN_BROAD_PHASE: u8 = 1 << 2;
const INVALIDATE_CONTACT_CACHE: u8 = 1 << 3;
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

    /// The static body at the origin that constraints use to attach a body to the world. Its id
    /// is `BodyId::INVALID`.
    pub fn fixed_to_world() -> &'static Body {
        static FIXED: std::sync::OnceLock<Body> = std::sync::OnceLock::new();
        FIXED.get_or_init(|| Self {
            position: RVec3::ZERO,
            rotation: Quat::IDENTITY,
            bounds: AABox::EMPTY,
            shape: std::sync::Arc::new(crate::shape::EmptyShape::new(Vec3A::ZERO)),
            motion: None,
            user_data: 0,
            collision_group: CollisionGroup::default(),
            friction: 0.0,
            restitution: 0.0,
            id: BodyId::INVALID,
            object_layer: 0,
            broad_phase_layer: BroadPhaseLayer(0),
            motion_type: MotionType::Static,
            flags: 0,
        })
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
        if self.motion_type == motion_type {
            return;
        }
        self.motion_type = motion_type;
        if let Some(mp) = self.motion.as_deref_mut() {
            if motion_type == MotionType::Static {
                mp.linear_velocity = Vec3A::ZERO;
                mp.angular_velocity = Vec3A::ZERO;
            }
            if motion_type != MotionType::Dynamic {
                mp.reset_force_and_torque();
            }
        }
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

    pub fn motion_properties_mut(&mut self) -> Option<&mut MotionProperties> {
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

    /// Sets the linear velocity without waking the body (asserts the body is movable).
    pub fn set_linear_velocity(&mut self, v: Vec3A) {
        self.mp_mut().set_linear_velocity(v);
    }

    pub fn set_linear_velocity_clamped(&mut self, v: Vec3A) {
        self.mp_mut().set_linear_velocity_clamped(v);
    }

    /// Sets the angular velocity without waking the body (asserts the body is movable).
    pub fn set_angular_velocity(&mut self, w: Vec3A) {
        self.mp_mut().set_angular_velocity(w);
    }

    pub fn set_angular_velocity_clamped(&mut self, w: Vec3A) {
        self.mp_mut().set_angular_velocity_clamped(w);
    }

    /// Velocity of a point given relative to the center of mass (zero for static bodies).
    pub fn point_velocity_com(&self, point_relative_to_com: Vec3A) -> Vec3A {
        match self.motion.as_deref() {
            Some(mp) if !self.is_static() => mp.point_velocity_com(point_relative_to_com),
            _ => Vec3A::ZERO,
        }
    }

    /// Velocity of a world space point on the body.
    pub fn point_velocity(&self, point: RVec3) -> Vec3A {
        self.point_velocity_com(to_vec3a(point - self.position))
    }

    fn mp_mut(&mut self) -> &mut MotionProperties {
        assert!(!self.is_static(), "static bodies have no velocity");
        self.motion
            .as_deref_mut()
            .expect("movable bodies have motion properties")
    }

    fn dynamic_mp_mut(&mut self) -> &mut MotionProperties {
        assert!(self.is_dynamic(), "only dynamic bodies respond to forces");
        self.mp_mut()
    }

    /// Adds a force at the center of mass for the next step (does not wake the body).
    pub fn add_force(&mut self, force: Vec3A) {
        self.dynamic_mp_mut().force += force;
    }

    /// Adds a force at a world space point for the next step (does not wake the body).
    pub fn add_force_at(&mut self, force: Vec3A, point: RVec3) {
        let arm = to_vec3a(point - self.position);
        self.add_force(force);
        self.add_torque(arm.cross(force));
    }

    pub fn add_torque(&mut self, torque: Vec3A) {
        self.dynamic_mp_mut().torque += torque;
    }

    pub fn accumulated_force(&self) -> Vec3A {
        self.motion.as_ref().map_or(Vec3A::ZERO, |m| m.force)
    }

    pub fn accumulated_torque(&self) -> Vec3A {
        self.motion.as_ref().map_or(Vec3A::ZERO, |m| m.torque)
    }

    /// Changes the velocity right away by `impulse / mass` (does not wake the body).
    pub fn add_impulse(&mut self, impulse: Vec3A) {
        let mp = self.dynamic_mp_mut();
        mp.set_linear_velocity_clamped(mp.linear_velocity + impulse * mp.inv_mass);
    }

    /// An impulse at a world space point: changes linear and angular velocity right away.
    pub fn add_impulse_at(&mut self, impulse: Vec3A, point: RVec3) {
        let arm = to_vec3a(point - self.position);
        let rotation = self.rotation;
        let mp = self.dynamic_mp_mut();
        mp.set_linear_velocity_clamped(mp.linear_velocity + impulse * mp.inv_mass);
        let dw = mp.multiply_world_space_inverse_inertia_by_vector(rotation, arm.cross(impulse));
        mp.set_angular_velocity_clamped(mp.angular_velocity + dw);
    }

    pub fn add_angular_impulse(&mut self, angular_impulse: Vec3A) {
        let rotation = self.rotation;
        let mp = self.dynamic_mp_mut();
        let dw = mp.multiply_world_space_inverse_inertia_by_vector(rotation, angular_impulse);
        mp.set_angular_velocity_clamped(mp.angular_velocity + dw);
    }

    /// World space inverse inertia (dynamic bodies only).
    pub fn inverse_inertia(&self) -> Mat3A {
        assert!(self.is_dynamic());
        self.motion
            .as_deref()
            .expect("dynamic bodies have motion properties")
            .inverse_inertia_for_rotation(&Mat3A::from_quat(self.rotation))
    }

    /// Sets the velocities so the body reaches `target_position`/`target_rotation` (of its
    /// origin) in `dt`.
    pub fn move_kinematic(&mut self, target_position: RVec3, target_rotation: Quat, dt: f32) {
        let new_com = target_position + to_rvec3(target_rotation * self.shape.center_of_mass());
        let delta_position = to_vec3a(new_com - self.position);
        let delta_rotation = target_rotation * self.rotation.conjugate();
        self.mp_mut()
            .move_kinematic(delta_position, delta_rotation, dt);
    }

    /// Moves the center of mass by `delta` (locked translation axes ignored).
    pub(crate) fn add_position_step(&mut self, delta: Vec3A) {
        let mask = self.mp_mut().allowed_dofs.translation_mask();
        self.position += to_rvec3(delta * mask);
    }

    pub(crate) fn sub_position_step(&mut self, delta: Vec3A) {
        self.add_position_step(-delta);
    }

    /// Rotates by the axis-angle vector `delta` (angular velocity times time).
    pub(crate) fn add_rotation_step(&mut self, delta: Vec3A) {
        let len = delta.length();
        if len > 1.0e-6 {
            self.rotation =
                (Quat::from_axis_angle((delta / len).into(), len) * self.rotation).normalize();
        }
    }

    pub(crate) fn sub_rotation_step(&mut self, delta: Vec3A) {
        self.add_rotation_step(-delta);
    }

    /// Replaces the shape; the body origin stays where it is, so the center of mass follows the
    /// new shape. Optionally takes the mass and inertia of the new shape.
    pub(crate) fn set_shape_internal(&mut self, shape: ShapeRef, update_mass_properties: bool) {
        let delta_com = shape.center_of_mass() - self.shape.center_of_mass();
        self.shape = shape;
        if update_mass_properties && let Some(mp) = self.motion.as_deref_mut() {
            mp.set_mass_properties(mp.allowed_dofs(), &self.shape.mass_properties());
        }
        self.position += to_rvec3(self.rotation * delta_com);
        self.calculate_world_space_bounds();
    }

    /// Points a soft body's shape at its current vertices (rigid bodies are left alone).
    pub(crate) fn update_soft_body_shape(&mut self) {
        if let Some(soft) = self.motion.as_deref().and_then(|m| m.soft_body()) {
            crate::soft_body::update_shape(&mut self.shape, soft);
        }
    }

    /// Recomputes the world bounds from the current transform.
    pub(crate) fn calculate_world_space_bounds(&mut self) {
        let com = self.center_of_mass_transform();
        self.bounds = match self.soft_body() {
            // A soft body is bounded by its vertices.
            Some(soft) => soft.local_bounds().transformed(&com),
            None => self.shape.world_space_bounds(&com, Vec3A::ONE),
        };
    }

    /// True when cached contacts of this body must not be reused this step.
    pub fn is_collision_cache_invalid(&self) -> bool {
        self.flags & INVALIDATE_CONTACT_CACHE != 0
    }

    /// Flags the contact cache invalid; returns true if it was valid before.
    pub(crate) fn invalidate_contact_cache(&mut self) -> bool {
        let was_valid = !self.is_collision_cache_invalid();
        self.set_flag(INVALIDATE_CONTACT_CACHE, true);
        was_valid
    }

    pub(crate) fn validate_contact_cache(&mut self) {
        self.set_flag(INVALIDATE_CONTACT_CACHE, false);
    }

    /// Manifold reduction is used only when both bodies allow it.
    pub fn use_manifold_reduction_with_body(&self, other: &Body) -> bool {
        self.use_manifold_reduction() && other.use_manifold_reduction()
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
        self.calculate_world_space_bounds();
        if self.motion.is_some() {
            self.reset_sleep_timer();
        }
    }

    /// Writes what the simulation changes: the center of mass transform and the motion state
    /// (not settings such as friction or the shape).
    pub fn save_state(&self, out: &mut dyn StreamOut) {
        out.write(&self.position);
        out.write(&self.rotation);
        if let Some(mp) = &self.motion {
            mp.save_state(out);
        }
    }

    /// Reads what [`save_state`](Self::save_state) wrote and recomputes the world bounds (the
    /// world restores also tell the broadphase).
    pub fn restore_state(&mut self, inp: &mut dyn StreamIn) {
        inp.read(&mut self.position);
        inp.read(&mut self.rotation);
        if let Some(mp) = self.motion.as_deref_mut() {
            mp.restore_state(inp);
        }
        self.update_soft_body_shape();
        self.calculate_world_space_bounds();
    }

    pub fn allow_sleeping(&self) -> bool {
        self.motion.as_ref().is_some_and(|m| m.allow_sleeping)
    }

    /// Lets the body sleep or keeps it awake; allowing it restarts the sleep timer.
    pub fn set_allow_sleeping(&mut self, allow: bool) {
        self.motion
            .as_deref_mut()
            .expect("movable bodies have motion properties")
            .allow_sleeping = allow;
        if allow {
            self.reset_sleep_timer();
        }
    }

    /// Restarts the sleep test, so the body stays awake at least `time_before_sleep`.
    pub(crate) fn reset_sleep_timer(&mut self) {
        let points = self.sleep_test_points();
        self.motion
            .as_deref_mut()
            .expect("movable bodies have motion properties")
            .reset_sleep_test_spheres(&points);
    }

    /// The center of mass plus the two largest axes of the local bounds: if none of these
    /// points moves, the body is at rest.
    fn sleep_test_points(&self) -> [RVec3; 3] {
        let extent = self.shape.local_bounds().extent();
        let axis = |i: usize, length: f32| to_rvec3(self.rotation * (Vec3A::AXES[i] * length));
        // Same tie breaking as the reference engine: a cube drops its y axis.
        let lowest = if extent.x < extent.y {
            if extent.z < extent.x { 2 } else { 0 }
        } else if extent.z < extent.y {
            2
        } else {
            1
        };
        let (a, b) = match lowest {
            0 => (1, 2),
            1 => (0, 2),
            _ => (0, 1),
        };
        [
            self.position,
            self.position + axis(a, extent[a]),
            self.position + axis(b, extent[b]),
        ]
    }

    /// Updates the sleep test; true when the body has been at rest long enough to sleep.
    /// Bodies that may not sleep and sensors (they would miss sleeping bodies) never can.
    pub(crate) fn update_sleep_state(
        &mut self,
        dt: f32,
        max_movement: f32,
        time_before_sleep: f32,
    ) -> bool {
        if !self.allow_sleeping() || self.is_sensor() {
            return false;
        }
        let points = self.sleep_test_points();
        self.motion
            .as_deref_mut()
            .expect("movable bodies have motion properties")
            .update_sleep_state(&points, dt, max_movement, time_before_sleep)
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
    /// first; inactive and static bodies sort last; soft bodies are never body 1) and the
    /// collision groups must agree.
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
        if !other.is_soft_body() && index1 >= other.index_in_active_bodies() {
            return false;
        }
        self.collision_group.can_collide(&other.collision_group)
    }
}
