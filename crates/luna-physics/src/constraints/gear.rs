//! Gear joint: couples the rotation of two hinged bodies with a fixed ratio.

use crate::body::{Body, BodyId, BodyManager};
use crate::constraints::body::{ConstraintBody, to_local_dir};
use crate::constraints::parts::GearConstraintPart;
use crate::constraints::util::center_angle_around_zero;
use crate::constraints::world::body_or_world;
use crate::constraints::{
    Constraint, ConstraintBase, ConstraintSettings, ConstraintSpace, HingeConstraint,
    constraint_base, constraint_state, two_body_settings,
};
use crate::math::{Affine3A, Mat3A, PI, Quat, RVec3, Vec3A, normalized_perpendicular};

#[derive(Clone, Debug, PartialEq)]
pub struct GearConstraintSettings {
    pub common: ConstraintSettings,
    pub space: ConstraintSpace,
    /// Rotation axis of body 1.
    pub hinge_axis1: Vec3A,
    /// Rotation axis of body 2.
    pub hinge_axis2: Vec3A,
    /// Rotation of body 1 times `ratio` is minus the rotation of body 2 (see [`Self::set_ratio`]).
    pub ratio: f32,
}

impl Default for GearConstraintSettings {
    fn default() -> Self {
        Self {
            common: ConstraintSettings::default(),
            space: ConstraintSpace::WorldSpace,
            hinge_axis1: Vec3A::X,
            hinge_axis2: Vec3A::X,
            ratio: 1.0,
        }
    }
}

impl GearConstraintSettings {
    /// The ratio of two gears with the given numbers of teeth.
    pub fn set_ratio(&mut self, num_teeth_gear1: u32, num_teeth_gear2: u32) {
        self.ratio = num_teeth_gear2 as f32 / num_teeth_gear1 as f32;
    }
}

/// The two bodies of a joint another constraint reads, as of the last setup. A body that is also
/// being solved by the reading constraint is read live instead.
#[derive(Clone, Debug)]
pub(crate) struct LinkedBodies {
    ids: [BodyId; 2],
    rotations: [Quat; 2],
    coms: [RVec3; 2],
}

impl LinkedBodies {
    pub(crate) fn new(joint: &dyn Constraint) -> Self {
        Self {
            ids: [joint.body1(), joint.body2()],
            rotations: [Quat::IDENTITY; 2],
            coms: [RVec3::ZERO; 2],
        }
    }

    pub(crate) fn update(&mut self, bodies: &BodyManager) {
        for i in 0..2 {
            if let Some(b) = body_or_world(bodies, self.ids[i]) {
                self.rotations[i] = b.rotation();
                self.coms[i] = b.center_of_mass_position();
            }
        }
    }

    /// Rotation and center of mass of body `i` of the joint.
    // shortcut: a body outside `b1`/`b2` is read as of the last setup, so a moving frame lags by
    // the position iterations of one step; read it live if gears on moving frames need it.
    pub(crate) fn get(&self, i: usize, b1: &Body, b2: &Body) -> (Quat, RVec3) {
        let id = self.ids[i];
        if id.is_valid() {
            for b in [b1, b2] {
                if b.id() == id {
                    return (b.rotation(), b.center_of_mass_position());
                }
            }
        }
        (self.rotations[i], self.coms[i])
    }
}

/// A frame whose first column is `axis`.
pub(crate) fn axis_frame(axis: Vec3A) -> Affine3A {
    let perp = normalized_perpendicular(axis);
    Affine3A::from_mat3(Mat3A::from_cols(axis, perp, axis.cross(perp)).into())
}

/// Keeps `rotation1 + ratio * rotation2 = 0` around the hinge axes. The bodies need hinges of
/// their own; pass them with [`Self::set_constraints`] to also correct drift in position.
#[derive(Clone, Debug)]
pub struct GearConstraint {
    base: ConstraintBase,
    local_space_hinge_axis1: Vec3A,
    local_space_hinge_axis2: Vec3A,
    ratio: f32,
    gears: Option<[(HingeConstraint, LinkedBodies); 2]>,
    world_space_hinge_axis1: Vec3A,
    world_space_hinge_axis2: Vec3A,
    part: GearConstraintPart,
}

two_body_settings!(GearConstraintSettings, GearConstraint);

impl GearConstraint {
    pub fn new(s: &GearConstraintSettings, body1: &Body, body2: &Body) -> Self {
        let (a1, a2) = match s.space {
            ConstraintSpace::WorldSpace => (
                to_local_dir(body1, s.hinge_axis1).normalize(),
                to_local_dir(body2, s.hinge_axis2).normalize(),
            ),
            ConstraintSpace::LocalToBodyCom => (s.hinge_axis1, s.hinge_axis2),
        };
        Self {
            base: ConstraintBase::new(&s.common, body1, body2),
            local_space_hinge_axis1: a1,
            local_space_hinge_axis2: a2,
            ratio: s.ratio,
            gears: None,
            world_space_hinge_axis1: Vec3A::ZERO,
            world_space_hinge_axis2: Vec3A::ZERO,
            part: GearConstraintPart::default(),
        }
    }

    /// The hinges of body 1 and body 2; their angles drive the position correction. They are
    /// copied, so pass them again after changing them.
    pub fn set_constraints(&mut self, gear1: &HingeConstraint, gear2: &HingeConstraint) {
        self.gears = Some([
            (gear1.clone(), LinkedBodies::new(gear1)),
            (gear2.clone(), LinkedBodies::new(gear2)),
        ]);
    }

    pub fn total_lambda(&self) -> f32 {
        self.part.total_lambda()
    }

    pub fn settings(&self) -> GearConstraintSettings {
        GearConstraintSettings {
            common: self.constraint_settings(),
            space: ConstraintSpace::LocalToBodyCom,
            hinge_axis1: self.local_space_hinge_axis1,
            hinge_axis2: self.local_space_hinge_axis2,
            ratio: self.ratio,
        }
    }

    fn calculate_constraint_properties(&mut self, b1: &Body, b2: &Body) {
        self.world_space_hinge_axis1 = b1.rotation() * self.local_space_hinge_axis1;
        self.world_space_hinge_axis2 = b2.rotation() * self.local_space_hinge_axis2;
        self.part.calculate_constraint_properties(
            b1,
            self.world_space_hinge_axis1,
            b2,
            self.world_space_hinge_axis2,
            self.ratio,
        );
    }
}

impl Constraint for GearConstraint {
    constraint_base!(Gear);
    constraint_state!(part);

    fn constraint_to_body1_matrix(&self) -> Affine3A {
        axis_frame(self.local_space_hinge_axis1)
    }

    fn constraint_to_body2_matrix(&self) -> Affine3A {
        axis_frame(self.local_space_hinge_axis2)
    }

    fn notify_shape_changed(&mut self, _body: BodyId, _delta_com: Vec3A) {}

    fn reset_warm_start(&mut self) {
        self.part.deactivate();
    }

    fn update_linked_bodies(&mut self, bodies: &BodyManager) {
        for (_, linked) in self.gears.iter_mut().flatten() {
            linked.update(bodies);
        }
    }

    fn setup_velocity_constraint(&mut self, b1: &Body, b2: &Body, _dt: f32) {
        self.calculate_constraint_properties(b1, b2);
    }

    fn warm_start_velocity_constraint(
        &mut self,
        b1: &mut ConstraintBody,
        b2: &mut ConstraintBody,
        ratio: f32,
    ) {
        self.part.warm_start(b1, b2, ratio);
    }

    fn solve_velocity_constraint(
        &mut self,
        b1: &mut ConstraintBody,
        b2: &mut ConstraintBody,
        _dt: f32,
    ) -> bool {
        self.part.solve_velocity_constraint(
            b1,
            self.world_space_hinge_axis1,
            b2,
            self.world_space_hinge_axis2,
            self.ratio,
        )
    }

    fn solve_position_constraint(
        &mut self,
        b1: &mut ConstraintBody,
        b2: &mut ConstraintBody,
        _dt: f32,
        baumgarte: f32,
    ) -> bool {
        let Some(gears) = &self.gears else {
            return false;
        };
        let [rot1, rot2] = gears.each_ref().map(|(hinge, linked)| {
            let (r1, _) = linked.get(0, b1, b2);
            let (r2, _) = linked.get(1, b1, b2);
            hinge.angle_from_rotations(r1, r2)
        });
        let error = center_angle_around_zero((rot1 + self.ratio * rot2) % (2.0 * PI));
        if error == 0.0 {
            return false;
        }
        self.calculate_constraint_properties(b1, b2);
        self.part
            .solve_position_constraint(b1, b2, error, baumgarte)
    }
}
