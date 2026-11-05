//! Rack and pinion joint: couples the rotation of a hinged pinion to the translation of a sliding
//! rack.

use crate::body::{Body, BodyId, BodyManager};
use crate::constraints::body::{ConstraintBody, to_local_dir};
use crate::constraints::gear::{LinkedBodies, axis_frame};
use crate::constraints::parts::RackAndPinionConstraintPart;
use crate::constraints::util::center_angle_around_zero;
use crate::constraints::{
    Constraint, ConstraintBase, ConstraintSettings, ConstraintSpace, HingeConstraint,
    SliderConstraint, constraint_base, constraint_state, two_body_settings,
};
use crate::math::{Affine3A, PI, Vec3A};

#[derive(Clone, Debug, PartialEq)]
pub struct RackAndPinionConstraintSettings {
    pub common: ConstraintSettings,
    pub space: ConstraintSpace,
    /// Rotation axis of the pinion (body 1).
    pub hinge_axis: Vec3A,
    /// Sliding axis of the rack (body 2).
    pub slider_axis: Vec3A,
    /// Pinion rotation (radians) per unit of rack translation (see [`Self::set_ratio`]).
    pub ratio: f32,
}

impl Default for RackAndPinionConstraintSettings {
    fn default() -> Self {
        Self {
            common: ConstraintSettings::default(),
            space: ConstraintSpace::WorldSpace,
            hinge_axis: Vec3A::X,
            slider_axis: Vec3A::X,
            ratio: 1.0,
        }
    }
}

impl RackAndPinionConstraintSettings {
    /// The ratio of a rack with `num_teeth_rack` teeth over `rack_length` and a pinion with
    /// `num_teeth_pinion` teeth.
    pub fn set_ratio(&mut self, num_teeth_rack: u32, rack_length: f32, num_teeth_pinion: u32) {
        self.ratio = 2.0 * PI * num_teeth_rack as f32 / (rack_length * num_teeth_pinion as f32);
    }
}

/// Keeps `rotation = ratio * translation`. The pinion needs a hinge and the rack a slider; pass
/// them with [`Self::set_constraints`] to also correct drift in position.
#[derive(Clone, Debug)]
pub struct RackAndPinionConstraint {
    base: ConstraintBase,
    local_space_hinge_axis: Vec3A,
    local_space_slider_axis: Vec3A,
    ratio: f32,
    linked: Option<(HingeConstraint, SliderConstraint, [LinkedBodies; 2])>,
    world_space_hinge_axis: Vec3A,
    world_space_slider_axis: Vec3A,
    part: RackAndPinionConstraintPart,
}

two_body_settings!(RackAndPinionConstraintSettings, RackAndPinionConstraint);

impl RackAndPinionConstraint {
    pub fn new(s: &RackAndPinionConstraintSettings, body1: &Body, body2: &Body) -> Self {
        let (hinge, slider) = match s.space {
            ConstraintSpace::WorldSpace => (
                to_local_dir(body1, s.hinge_axis).normalize(),
                to_local_dir(body2, s.slider_axis).normalize(),
            ),
            ConstraintSpace::LocalToBodyCom => (s.hinge_axis, s.slider_axis),
        };
        Self {
            base: ConstraintBase::new(&s.common, body1, body2),
            local_space_hinge_axis: hinge,
            local_space_slider_axis: slider,
            ratio: s.ratio,
            linked: None,
            world_space_hinge_axis: Vec3A::ZERO,
            world_space_slider_axis: Vec3A::ZERO,
            part: RackAndPinionConstraintPart::default(),
        }
    }

    /// The hinge of the pinion and the slider of the rack; their positions drive the position
    /// correction. They are copied, so pass them again after changing them.
    pub fn set_constraints(&mut self, pinion: &HingeConstraint, rack: &SliderConstraint) {
        self.linked = Some((
            pinion.clone(),
            rack.clone(),
            [LinkedBodies::new(pinion), LinkedBodies::new(rack)],
        ));
    }

    pub fn total_lambda(&self) -> f32 {
        self.part.total_lambda()
    }

    pub fn settings(&self) -> RackAndPinionConstraintSettings {
        RackAndPinionConstraintSettings {
            common: self.constraint_settings(),
            space: ConstraintSpace::LocalToBodyCom,
            hinge_axis: self.local_space_hinge_axis,
            slider_axis: self.local_space_slider_axis,
            ratio: self.ratio,
        }
    }

    fn calculate_constraint_properties(&mut self, b1: &Body, b2: &Body) {
        self.world_space_hinge_axis = b1.rotation() * self.local_space_hinge_axis;
        self.world_space_slider_axis = b2.rotation() * self.local_space_slider_axis;
        self.part.calculate_constraint_properties(
            b1,
            self.world_space_hinge_axis,
            b2,
            self.world_space_slider_axis,
            self.ratio,
        );
    }
}

impl Constraint for RackAndPinionConstraint {
    constraint_base!(RackAndPinion);
    constraint_state!(part);

    fn constraint_to_body1_matrix(&self) -> Affine3A {
        axis_frame(self.local_space_hinge_axis)
    }

    fn constraint_to_body2_matrix(&self) -> Affine3A {
        axis_frame(self.local_space_slider_axis)
    }

    fn notify_shape_changed(&mut self, _body: BodyId, _delta_com: Vec3A) {}

    fn reset_warm_start(&mut self) {
        self.part.deactivate();
    }

    fn update_linked_bodies(&mut self, bodies: &BodyManager) {
        for linked in self.linked.iter_mut().flat_map(|(_, _, l)| l) {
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
            self.world_space_hinge_axis,
            b2,
            self.world_space_slider_axis,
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
        let Some((pinion, rack, [pinion_bodies, rack_bodies])) = &self.linked else {
            return false;
        };
        let rotation = pinion.angle_from_rotations(
            pinion_bodies.get(0, b1, b2).0,
            pinion_bodies.get(1, b1, b2).0,
        );
        let (r1, com1) = rack_bodies.get(0, b1, b2);
        let (r2, com2) = rack_bodies.get(1, b1, b2);
        let translation = rack.position_from(r1, com1, r2, com2);
        let error = center_angle_around_zero((rotation - self.ratio * translation) % (2.0 * PI));
        if error == 0.0 {
            return false;
        }
        self.calculate_constraint_properties(b1, b2);
        self.part
            .solve_position_constraint(b1, b2, error, baumgarte)
    }
}
