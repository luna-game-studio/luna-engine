//! Constraints between two bodies (joints), modeled on Jolt Physics: the solver interface, the
//! constraint manager, the parts joints are built from and every joint type.
//!
//! A constraint is created from its settings and two bodies (`BodyId::INVALID` /
//! [`Body::fixed_to_world`] attaches to the world), added to the world, and solved every step
//! together with the contacts of its island: constraints link the islands of the dynamic bodies
//! they connect, are warm started, and are solved before the contacts in every velocity and
//! position iteration, in order of priority.

pub(crate) mod body;
mod cone;
mod distance;
mod fixed;
mod gear;
mod hinge;
mod manager;
pub mod parts;
mod path;
mod point;
mod pulley;
mod rack_and_pinion;
pub(crate) mod serialize;
mod six_dof;
mod slider;
mod spring;
mod swing_twist;
pub(crate) mod util;
pub(crate) mod world;

#[cfg(test)]
mod tests;

pub use body::{ConstraintBody, OtherBodies};
pub use cone::{ConeConstraint, ConeConstraintSettings};
pub use distance::{DistanceConstraint, DistanceConstraintSettings};
pub use fixed::{FixedConstraint, FixedConstraintSettings};
pub use gear::{GearConstraint, GearConstraintSettings};
pub use hinge::{HingeConstraint, HingeConstraintSettings};
pub use manager::{ConstraintId, ConstraintManager};
pub use parts::SwingType;
pub use path::{
    HermitePoint, PathConstraint, PathConstraintPath, PathConstraintPathHermite,
    PathConstraintSettings, PathPoint, PathRotationConstraintType,
};
pub use point::{PointConstraint, PointConstraintSettings};
pub use pulley::{PulleyConstraint, PulleyConstraintSettings};
pub use rack_and_pinion::{RackAndPinionConstraint, RackAndPinionConstraintSettings};
pub use serialize::{AnyConstraintSettings, UserConstraintSettings};
pub use six_dof::{SixDofAxis, SixDofConstraint, SixDofConstraintSettings};
pub use slider::{SliderConstraint, SliderConstraintSettings};
pub use spring::{MotorSettings, MotorState, SpringMode, SpringSettings};
pub use swing_twist::{SwingTwistConstraint, SwingTwistConstraintSettings};

use std::any::Any;
use std::fmt::Debug;

use crate::body::{Body, BodyId, BodyManager};
use crate::math::{Affine3A, Vec3A};
use crate::stream::{StreamIn, StreamOut};

/// The kind of a constraint.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ConstraintSubType {
    Fixed,
    Point,
    Hinge,
    Slider,
    Distance,
    Cone,
    SwingTwist,
    SixDof,
    Path,
    Vehicle,
    RackAndPinion,
    Gear,
    Pulley,
    User1,
    User2,
    User3,
    User4,
}

/// The space constraint settings are given in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ConstraintSpace {
    /// Relative to the center of mass of each body (subtract the shape's center of mass from
    /// positions given relative to the body origin).
    LocalToBodyCom,
    /// World space; converted to the body spaces when the constraint is created.
    #[default]
    WorldSpace,
}

/// Settings every constraint has.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ConstraintSettings {
    /// A disabled constraint is not solved.
    pub enabled: bool,
    /// Constraints of an island are solved from low to high priority, so a higher priority wins.
    /// Unique priorities make the solve order independent of the order constraints were added.
    pub constraint_priority: u32,
    /// Velocity iterations for the island (0 = the world default); the island takes the maximum.
    pub num_velocity_steps_override: u32,
    /// Position iterations for the island (0 = the world default); the island takes the maximum.
    pub num_position_steps_override: u32,
    /// Size used when the constraint is drawn.
    pub draw_constraint_size: f32,
    pub user_data: u64,
}

impl Default for ConstraintSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            constraint_priority: 0,
            num_velocity_steps_override: 0,
            num_position_steps_override: 0,
            draw_constraint_size: 1.0,
            user_data: 0,
        }
    }
}

/// The state every constraint has; constraints hand it out through [`Constraint::base`].
#[derive(Clone, Debug)]
pub struct ConstraintBase {
    settings: ConstraintSettings,
    body1: BodyId,
    body2: BodyId,
}

impl ConstraintBase {
    /// The base of a placeholder: disabled, attached to nothing.
    pub(crate) const fn vacant() -> Self {
        Self {
            settings: ConstraintSettings {
                enabled: false,
                constraint_priority: 0,
                num_velocity_steps_override: 0,
                num_position_steps_override: 0,
                draw_constraint_size: 1.0,
                user_data: 0,
            },
            body1: BodyId::INVALID,
            body2: BodyId::INVALID,
        }
    }

    /// The base of a constraint between `body1` and `body2`.
    pub fn new(settings: &ConstraintSettings, body1: &Body, body2: &Body) -> Self {
        debug_assert!(settings.num_velocity_steps_override < 256);
        debug_assert!(settings.num_position_steps_override < 256);
        debug_assert!(
            body1.id() != body2.id() || !body1.id().is_valid(),
            "a constraint needs two different bodies"
        );
        debug_assert!(
            !body1.is_soft_body() && !body2.is_soft_body(),
            "constraints join rigid bodies only"
        );
        Self {
            settings: *settings,
            body1: body1.id(),
            body2: body2.id(),
        }
    }
}

/// A constraint between two bodies, solved with sequential impulses. Body 1 is usually the
/// parent and body 2 the child.
///
/// The solver calls `setup_velocity_constraint` once per step, `warm_start_velocity_constraint`
/// once, `solve_velocity_constraint` every velocity iteration and `solve_position_constraint`
/// every position iteration. Only dynamic bodies can be changed while solving.
pub trait Constraint: Any + Send + Sync + Debug {
    fn base(&self) -> &ConstraintBase;
    fn base_mut(&mut self) -> &mut ConstraintBase;
    fn sub_type(&self) -> ConstraintSubType;

    /// Constraint space to body 1 center of mass space; the first column is the main axis (the
    /// hinge axis, the slider direction, ...).
    fn constraint_to_body1_matrix(&self) -> Affine3A;
    /// Constraint space to body 2 center of mass space.
    fn constraint_to_body2_matrix(&self) -> Affine3A;

    /// The center of mass of `body` moved by `delta_com` (in its local space).
    fn notify_shape_changed(&mut self, body: BodyId, delta_com: Vec3A);
    /// Forgets the impulses of the last step.
    fn reset_warm_start(&mut self);
    /// Reads the bodies of other constraints this one depends on (a gear reads the bodies of its
    /// hinges); called every step before `setup_velocity_constraint`.
    fn update_linked_bodies(&mut self, _bodies: &BodyManager) {}
    fn setup_velocity_constraint(&mut self, b1: &Body, b2: &Body, dt: f32);
    fn warm_start_velocity_constraint(
        &mut self,
        b1: &mut ConstraintBody,
        b2: &mut ConstraintBody,
        ratio: f32,
    );
    /// One velocity iteration; returns true if an impulse was applied.
    fn solve_velocity_constraint(
        &mut self,
        b1: &mut ConstraintBody,
        b2: &mut ConstraintBody,
        dt: f32,
    ) -> bool;
    /// One position iteration; returns true if a body was moved.
    fn solve_position_constraint(
        &mut self,
        b1: &mut ConstraintBody,
        b2: &mut ConstraintBody,
        dt: f32,
        baumgarte: f32,
    ) -> bool;

    /// Body 1 (`BodyId::INVALID` for the world).
    /// Writes the state the simulation changes (enabled, accumulated impulses, motor state and
    /// targets); configuration is not included.
    fn save_state(&self, out: &mut dyn StreamOut) {
        out.write(&self.base().settings.enabled);
    }

    /// Reads what [`save_state`](Self::save_state) wrote.
    fn restore_state(&mut self, inp: &mut dyn StreamIn) {
        inp.read(&mut self.base_mut().settings.enabled);
    }

    fn body1(&self) -> BodyId {
        self.base().body1
    }

    /// Body 2 (`BodyId::INVALID` for the world).
    fn body2(&self) -> BodyId {
        self.base().body2
    }

    fn enabled(&self) -> bool {
        self.base().settings.enabled
    }

    /// Whether the constraint can be solved (it is enabled and, for a path constraint, has a
    /// path).
    fn is_active(&self) -> bool {
        self.enabled()
    }

    /// Disabling is how breakable constraints are made: read the total lambdas after a step and
    /// disable the constraint when they get too large.
    fn set_enabled(&mut self, enabled: bool) {
        self.base_mut().settings.enabled = enabled;
    }

    fn constraint_priority(&self) -> u32 {
        self.base().settings.constraint_priority
    }

    fn set_constraint_priority(&mut self, priority: u32) {
        self.base_mut().settings.constraint_priority = priority;
    }

    fn num_velocity_steps_override(&self) -> u32 {
        self.base().settings.num_velocity_steps_override
    }

    fn set_num_velocity_steps_override(&mut self, n: u32) {
        debug_assert!(n < 256);
        self.base_mut().settings.num_velocity_steps_override = n;
    }

    fn num_position_steps_override(&self) -> u32 {
        self.base().settings.num_position_steps_override
    }

    fn set_num_position_steps_override(&mut self, n: u32) {
        debug_assert!(n < 256);
        self.base_mut().settings.num_position_steps_override = n;
    }

    fn draw_constraint_size(&self) -> f32 {
        self.base().settings.draw_constraint_size
    }

    fn set_draw_constraint_size(&mut self, size: f32) {
        self.base_mut().settings.draw_constraint_size = size;
    }

    fn user_data(&self) -> u64 {
        self.base().settings.user_data
    }

    fn set_user_data(&mut self, user_data: u64) {
        self.base_mut().settings.user_data = user_data;
    }

    /// The settings shared by all constraints, as they are now.
    fn constraint_settings(&self) -> ConstraintSettings {
        self.base().settings
    }

    /// Settings that create a constraint like this one, for constraint types from outside this
    /// crate (see [`AnyConstraintSettings::from_constraint`]). None by default.
    fn user_settings(&self) -> Option<Box<dyn UserConstraintSettings>> {
        None
    }

    /// Bodies besides body 1 and body 2 the constraint acts on this step (the ground under the
    /// wheels of a vehicle). They are woken and joined to the island like body 2, the constraint
    /// is solved on one thread, and the solver calls the `*_with_others` methods with them.
    fn other_bodies(&self) -> &[BodyId] {
        &[]
    }

    fn setup_velocity_constraint_with_others(
        &mut self,
        b1: &Body,
        b2: &Body,
        _others: &BodyManager,
        dt: f32,
    ) {
        self.setup_velocity_constraint(b1, b2, dt);
    }

    fn warm_start_velocity_constraint_with_others(
        &mut self,
        b1: &mut ConstraintBody,
        b2: &mut ConstraintBody,
        _others: &mut OtherBodies,
        ratio: f32,
    ) {
        self.warm_start_velocity_constraint(b1, b2, ratio);
    }

    fn solve_velocity_constraint_with_others(
        &mut self,
        b1: &mut ConstraintBody,
        b2: &mut ConstraintBody,
        _others: &mut OtherBodies,
        dt: f32,
    ) -> bool {
        self.solve_velocity_constraint(b1, b2, dt)
    }

    fn solve_position_constraint_with_others(
        &mut self,
        b1: &mut ConstraintBody,
        b2: &mut ConstraintBody,
        _others: &mut OtherBodies,
        dt: f32,
        baumgarte: f32,
    ) -> bool {
        self.solve_position_constraint(b1, b2, dt, baumgarte)
    }
}

impl dyn Constraint {
    pub fn downcast_ref<T: Constraint>(&self) -> Option<&T> {
        (self as &dyn Any).downcast_ref()
    }

    pub fn downcast_mut<T: Constraint>(&mut self) -> Option<&mut T> {
        (self as &mut dyn Any).downcast_mut()
    }
}

/// Settings that create a constraint between two bodies.
pub trait TwoBodyConstraintSettings {
    /// Creates the constraint; pass [`Body::fixed_to_world`] to attach a body to the world.
    fn create(&self, body1: &Body, body2: &Body) -> Box<dyn Constraint>;
}

/// Implements the `base` accessors of a constraint whose base field is `base`.
macro_rules! constraint_base {
    ($sub_type:ident) => {
        fn base(&self) -> &crate::constraints::ConstraintBase {
            &self.base
        }

        fn base_mut(&mut self) -> &mut crate::constraints::ConstraintBase {
            &mut self.base
        }

        fn sub_type(&self) -> crate::constraints::ConstraintSubType {
            crate::constraints::ConstraintSubType::$sub_type
        }
    };
}
pub(crate) use constraint_base;

/// Implements `TwoBodyConstraintSettings` for settings with a `Constraint::new(settings, b1, b2)`.
macro_rules! two_body_settings {
    ($settings:ty, $constraint:ty) => {
        impl crate::constraints::TwoBodyConstraintSettings for $settings {
            fn create(
                &self,
                body1: &crate::body::Body,
                body2: &crate::body::Body,
            ) -> Box<dyn crate::constraints::Constraint> {
                Box::new(<$constraint>::new(self, body1, body2))
            }
        }
    };
}
pub(crate) use two_body_settings;

/// Implements `save_state` / `restore_state` of a joint: the base state, then the listed fields.
macro_rules! constraint_state {
    ($($field:ident),* $(,)?) => {
        fn save_state(&self, out: &mut dyn crate::stream::StreamOut) {
            out.write(&self.base.settings.enabled);
            $(out.write(&self.$field);)*
        }

        fn restore_state(&mut self, inp: &mut dyn crate::stream::StreamIn) {
            inp.read(&mut self.base.settings.enabled);
            $(inp.read(&mut self.$field);)*
        }
    };
}
pub(crate) use constraint_state;
