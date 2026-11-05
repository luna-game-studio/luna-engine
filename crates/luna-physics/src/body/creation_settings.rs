use std::sync::Arc;

use crate::layers::{CollisionGroup, ObjectLayer};
use crate::math::{PI, Quat, RVec3, Vec3A};
use crate::shape::{MassProperties, ShapeRef, ShapeSettings};

/// How a body moves. Ordered static < kinematic < dynamic.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum MotionType {
    /// Never moves; has no motion properties unless created with `allow_dynamic_or_kinematic`.
    Static,
    /// Moved by setting velocities; not pushed by other bodies.
    Kinematic,
    /// Moved by forces and collisions.
    #[default]
    Dynamic,
}

/// How carefully fast bodies are kept from tunneling.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum MotionQuality {
    #[default]
    Discrete,
    /// Casts the shape along its path when it moves more than a fraction of its inner radius.
    LinearCast,
}

/// Which mass and inertia `BodyCreationSettings::mass_properties` produces.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum OverrideMassProperties {
    /// Mass and inertia from the shape and its density.
    #[default]
    CalculateMassAndInertia,
    /// Mass from `mass_properties_override`, inertia from the shape scaled to that mass.
    CalculateInertia,
    /// Mass and inertia taken from `mass_properties_override`.
    MassAndInertiaProvided,
}

/// Degrees of freedom a body may move in (world axes). `NONE` is invalid; use a static body.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct AllowedDofs(pub u8);

impl AllowedDofs {
    pub const NONE: Self = Self(0);
    pub const ALL: Self = Self(0b11_1111);
    pub const TRANSLATION_X: Self = Self(0b00_0001);
    pub const TRANSLATION_Y: Self = Self(0b00_0010);
    pub const TRANSLATION_Z: Self = Self(0b00_0100);
    pub const ROTATION_X: Self = Self(0b00_1000);
    pub const ROTATION_Y: Self = Self(0b01_0000);
    pub const ROTATION_Z: Self = Self(0b10_0000);
    /// Move in X and Y, rotate around Z.
    pub const PLANE_2D: Self = Self(0b10_0011);

    /// Translation axes as a 0/1 mask per component.
    pub fn translation_mask(self) -> Vec3A {
        Self::axis_mask(self.0)
    }

    /// Rotation axes as a 0/1 mask per component.
    pub fn rotation_mask(self) -> Vec3A {
        Self::axis_mask(self.0 >> 3)
    }

    fn axis_mask(bits: u8) -> Vec3A {
        let bit = |i: u8| if bits & (1 << i) != 0 { 1.0 } else { 0.0 };
        Vec3A::new(bit(0), bit(1), bit(2))
    }
}

impl Default for AllowedDofs {
    fn default() -> Self {
        Self::ALL
    }
}

impl std::ops::BitOr for AllowedDofs {
    type Output = Self;
    fn bitor(self, rhs: Self) -> Self {
        Self(self.0 | rhs.0)
    }
}

/// Everything needed to create a rigid body. Defaults match Jolt.
#[derive(Clone, Debug)]
pub struct BodyCreationSettings {
    /// Position of the body (not of the center of mass).
    pub position: RVec3,
    pub rotation: Quat,
    /// World space linear velocity of the center of mass (m/s).
    pub linear_velocity: Vec3A,
    /// World space angular velocity (rad/s).
    pub angular_velocity: Vec3A,
    pub user_data: u64,
    pub object_layer: ObjectLayer,
    pub collision_group: CollisionGroup,
    pub motion_type: MotionType,
    pub allowed_dofs: AllowedDofs,
    /// Give a static body motion properties so it can later become kinematic or dynamic.
    pub allow_dynamic_or_kinematic: bool,
    /// Reports contacts but gets no collision response.
    pub is_sensor: bool,
    /// Kinematic bodies also make contacts with static and kinematic bodies.
    pub collide_kinematic_vs_non_dynamic: bool,
    /// Merge coplanar manifolds from different sub shapes.
    pub use_manifold_reduction: bool,
    pub apply_gyroscopic_force: bool,
    pub motion_quality: MotionQuality,
    pub enhanced_internal_edge_removal: bool,
    pub allow_sleeping: bool,
    pub friction: f32,
    pub restitution: f32,
    pub linear_damping: f32,
    pub angular_damping: f32,
    /// m/s
    pub max_linear_velocity: f32,
    /// rad/s
    pub max_angular_velocity: f32,
    pub gravity_factor: f32,
    /// 0 uses the world's default.
    pub num_velocity_steps_override: u32,
    /// 0 uses the world's default.
    pub num_position_steps_override: u32,
    pub override_mass_properties: OverrideMassProperties,
    /// Scales computed (not provided) inertia.
    pub inertia_multiplier: f32,
    pub mass_properties_override: MassProperties,
    pub shape: ShapeRef,
    /// The settings `shape` was created from, when known. Object streams write these instead of
    /// turning the built shape back into settings, so they keep what the built shape does not
    /// (hull input points and tolerance, mesh and height field input). Reading a stream fills
    /// it; keep it in step with `shape` when changing either.
    pub shape_settings: Option<Arc<dyn ShapeSettings>>,
}

impl BodyCreationSettings {
    pub fn new(
        shape: ShapeRef,
        position: RVec3,
        rotation: Quat,
        motion_type: MotionType,
        object_layer: ObjectLayer,
    ) -> Self {
        Self {
            position,
            rotation,
            linear_velocity: Vec3A::ZERO,
            angular_velocity: Vec3A::ZERO,
            user_data: 0,
            object_layer,
            collision_group: CollisionGroup::default(),
            motion_type,
            allowed_dofs: AllowedDofs::ALL,
            allow_dynamic_or_kinematic: false,
            is_sensor: false,
            collide_kinematic_vs_non_dynamic: false,
            use_manifold_reduction: true,
            apply_gyroscopic_force: false,
            motion_quality: MotionQuality::Discrete,
            enhanced_internal_edge_removal: false,
            allow_sleeping: true,
            friction: 0.2,
            restitution: 0.0,
            linear_damping: 0.05,
            angular_damping: 0.05,
            max_linear_velocity: 500.0,
            max_angular_velocity: 0.25 * PI * 60.0,
            gravity_factor: 1.0,
            num_velocity_steps_override: 0,
            num_position_steps_override: 0,
            override_mass_properties: OverrideMassProperties::CalculateMassAndInertia,
            inertia_multiplier: 1.0,
            mass_properties_override: MassProperties::default(),
            shape,
            shape_settings: None,
        }
    }

    /// True when the body gets motion properties (and therefore mass properties).
    pub fn has_mass_properties(&self) -> bool {
        self.allow_dynamic_or_kinematic || self.motion_type != MotionType::Static
    }

    /// Mass and inertia according to `override_mass_properties`.
    pub fn mass_properties(&self) -> MassProperties {
        match self.override_mass_properties {
            OverrideMassProperties::CalculateMassAndInertia => {
                let mut m = self.shape.mass_properties();
                m.inertia *= self.inertia_multiplier;
                m
            }
            OverrideMassProperties::CalculateInertia => {
                let mut m = self.shape.mass_properties();
                m.scale_to_mass(self.mass_properties_override.mass);
                m.inertia *= self.inertia_multiplier;
                m
            }
            OverrideMassProperties::MassAndInertiaProvided => self.mass_properties_override,
        }
    }
}

/// Field-wise equality; the shape and the group filter compare by identity, the shape settings
/// (which describe the shape) are not compared.
impl PartialEq for BodyCreationSettings {
    fn eq(&self, o: &Self) -> bool {
        self.position == o.position
            && self.rotation == o.rotation
            && self.linear_velocity == o.linear_velocity
            && self.angular_velocity == o.angular_velocity
            && self.user_data == o.user_data
            && self.object_layer == o.object_layer
            && self.collision_group == o.collision_group
            && self.motion_type == o.motion_type
            && self.allowed_dofs == o.allowed_dofs
            && self.allow_dynamic_or_kinematic == o.allow_dynamic_or_kinematic
            && self.is_sensor == o.is_sensor
            && self.collide_kinematic_vs_non_dynamic == o.collide_kinematic_vs_non_dynamic
            && self.use_manifold_reduction == o.use_manifold_reduction
            && self.apply_gyroscopic_force == o.apply_gyroscopic_force
            && self.motion_quality == o.motion_quality
            && self.enhanced_internal_edge_removal == o.enhanced_internal_edge_removal
            && self.allow_sleeping == o.allow_sleeping
            && self.friction == o.friction
            && self.restitution == o.restitution
            && self.linear_damping == o.linear_damping
            && self.angular_damping == o.angular_damping
            && self.max_linear_velocity == o.max_linear_velocity
            && self.max_angular_velocity == o.max_angular_velocity
            && self.gravity_factor == o.gravity_factor
            && self.num_velocity_steps_override == o.num_velocity_steps_override
            && self.num_position_steps_override == o.num_position_steps_override
            && self.override_mass_properties == o.override_mass_properties
            && self.inertia_multiplier == o.inertia_multiplier
            && self.mass_properties_override == o.mass_properties_override
            && std::ptr::addr_eq(Arc::as_ptr(&self.shape), Arc::as_ptr(&o.shape))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::Mat3A;
    use crate::shape::BoxShape;

    fn unit_box() -> ShapeRef {
        Arc::new(BoxShape::new(Vec3A::ONE, 0.05))
    }

    #[test]
    fn defaults_match_jolt() {
        let s = BodyCreationSettings::new(
            unit_box(),
            RVec3::ZERO,
            Quat::IDENTITY,
            MotionType::Dynamic,
            0,
        );
        assert_eq!(s.friction, 0.2);
        assert_eq!(s.restitution, 0.0);
        assert_eq!((s.linear_damping, s.angular_damping), (0.05, 0.05));
        assert_eq!(s.max_linear_velocity, 500.0);
        assert!((s.max_angular_velocity - 47.12389).abs() < 1.0e-4);
        assert_eq!(s.gravity_factor, 1.0);
        assert_eq!(s.allowed_dofs, AllowedDofs::ALL);
        assert!(s.use_manifold_reduction && s.allow_sleeping);
        assert!(!s.is_sensor && !s.allow_dynamic_or_kinematic && !s.apply_gyroscopic_force);
        assert_eq!(s.motion_quality, MotionQuality::Discrete);
        assert_eq!(s.collision_group, CollisionGroup::default());
        assert_eq!(
            AllowedDofs::PLANE_2D,
            AllowedDofs::TRANSLATION_X | AllowedDofs::TRANSLATION_Y | AllowedDofs::ROTATION_Z
        );
    }

    #[test]
    fn mass_properties_follow_the_override_mode() {
        let mut s = BodyCreationSettings::new(
            unit_box(),
            RVec3::ZERO,
            Quat::IDENTITY,
            MotionType::Dynamic,
            0,
        );
        // 2 m cube of density 1000.
        let computed = s.mass_properties();
        assert!((computed.mass - 8000.0).abs() < 1.0e-2);

        s.inertia_multiplier = 2.0;
        assert!(
            s.mass_properties()
                .inertia
                .abs_diff_eq(computed.inertia * 2.0, 1.0e-2)
        );

        s.override_mass_properties = OverrideMassProperties::CalculateInertia;
        s.mass_properties_override.mass = 4000.0;
        let half = s.mass_properties();
        assert_eq!(half.mass, 4000.0);
        assert!(half.inertia.abs_diff_eq(computed.inertia, 1.0e-2));

        s.override_mass_properties = OverrideMassProperties::MassAndInertiaProvided;
        s.mass_properties_override = MassProperties {
            mass: 3.0,
            inertia: Mat3A::from_diagonal(glam::Vec3::splat(5.0)),
        };
        assert_eq!(s.mass_properties(), s.mass_properties_override);
        assert!(s.has_mass_properties());
        s.motion_type = MotionType::Static;
        assert!(!s.has_mass_properties());
    }
}
