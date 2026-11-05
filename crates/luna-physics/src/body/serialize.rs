//! Binary save and restore of body creation settings.

use std::sync::Arc;

use super::{AllowedDofs, BodyCreationSettings, MotionQuality, MotionType, OverrideMassProperties};
use crate::layers::CollisionGroup;
use crate::math::{Quat, RVec3, Vec3A, to_vec3a};
use crate::serialize::{
    GroupFilterToIdMap, IdToGroupFilterMap, IdToMaterialMap, MaterialToIdMap, RestoreError,
    at_least, check, enum_from, fits, is_usable_inertia, is_valid_rotation,
    restore_group_filter_reference, save_group_filter_reference,
};
use crate::shape::{
    EmptyShape, IdToShapeMap, MassProperties, ShapeToIdMap, restore_shape_with_children,
    save_shape_with_children,
};
use crate::stream::{StreamIn, StreamOut};

pub(crate) fn save_collision_group(out: &mut dyn StreamOut, g: &CollisionGroup) {
    out.write(&g.group_id);
    out.write(&g.sub_group_id);
}

pub(crate) fn restore_collision_group(inp: &mut dyn StreamIn, g: &mut CollisionGroup) {
    inp.read(&mut g.group_id);
    inp.read(&mut g.sub_group_id);
}

impl BodyCreationSettings {
    /// Writes every field except the shape and the group filter (see
    /// [`save_with_children`](Self::save_with_children)).
    pub fn save_binary_state(&self, out: &mut dyn StreamOut) {
        out.write(&self.position);
        out.write(&self.rotation);
        out.write(&self.linear_velocity);
        out.write(&self.angular_velocity);
        out.write(&self.user_data);
        save_collision_group(out, &self.collision_group);
        out.write(&self.object_layer);
        out.write(&(self.motion_type as u8));
        out.write(&self.allowed_dofs.0);
        out.write(&[
            self.allow_dynamic_or_kinematic,
            self.is_sensor,
            self.collide_kinematic_vs_non_dynamic,
            self.use_manifold_reduction,
            self.apply_gyroscopic_force,
        ]);
        out.write(&(self.motion_quality as u8));
        out.write(&[self.enhanced_internal_edge_removal, self.allow_sleeping]);
        out.write(&[
            self.friction,
            self.restitution,
            self.linear_damping,
            self.angular_damping,
            self.max_linear_velocity,
            self.max_angular_velocity,
            self.gravity_factor,
        ]);
        out.write(&self.num_velocity_steps_override);
        out.write(&self.num_position_steps_override);
        out.write(&(self.override_mass_properties as u8));
        out.write(&self.inertia_multiplier);
        out.write(&self.mass_properties_override.mass);
        out.write(&self.mass_properties_override.inertia);
    }

    /// Reads what [`save_binary_state`](Self::save_binary_state) wrote into `self` (the shape
    /// and the group filter stay).
    pub fn restore_binary_state(&mut self, inp: &mut dyn StreamIn) -> Result<(), RestoreError> {
        inp.read(&mut self.position);
        inp.read(&mut self.rotation);
        inp.read(&mut self.linear_velocity);
        inp.read(&mut self.angular_velocity);
        inp.read(&mut self.user_data);
        restore_collision_group(inp, &mut self.collision_group);
        inp.read(&mut self.object_layer);
        let motion_type: u8 = inp.read_value();
        inp.read(&mut self.allowed_dofs.0);
        let [a, b, c, d, e] = inp.read_value::<[bool; 5]>();
        let motion_quality: u8 = inp.read_value();
        let [f, g] = inp.read_value::<[bool; 2]>();
        let [
            friction,
            restitution,
            linear,
            angular,
            max_linear,
            max_angular,
            gravity,
        ] = inp.read_value::<[f32; 7]>();
        inp.read(&mut self.num_velocity_steps_override);
        inp.read(&mut self.num_position_steps_override);
        let override_mass_properties: u8 = inp.read_value();
        inp.read(&mut self.inertia_multiplier);
        inp.read(&mut self.mass_properties_override.mass);
        inp.read(&mut self.mass_properties_override.inertia);
        if inp.is_failed() {
            return Err(RestoreError::new("Error reading body creation settings"));
        }
        use MotionType as M;
        self.motion_type = enum_from(
            motion_type,
            &[M::Static, M::Kinematic, M::Dynamic],
            "motion type",
        )?;
        self.motion_quality = enum_from(
            motion_quality,
            &[MotionQuality::Discrete, MotionQuality::LinearCast],
            "motion quality",
        )?;
        use OverrideMassProperties as O;
        self.override_mass_properties = enum_from(
            override_mass_properties,
            &[
                O::CalculateMassAndInertia,
                O::CalculateInertia,
                O::MassAndInertiaProvided,
            ],
            "mass override",
        )?;
        [
            self.allow_dynamic_or_kinematic,
            self.is_sensor,
            self.collide_kinematic_vs_non_dynamic,
            self.use_manifold_reduction,
            self.apply_gyroscopic_force,
        ] = [a, b, c, d, e];
        [self.enhanced_internal_edge_removal, self.allow_sleeping] = [f, g];
        self.friction = friction;
        self.restitution = restitution;
        self.linear_damping = linear;
        self.angular_damping = angular;
        self.max_linear_velocity = max_linear;
        self.max_angular_velocity = max_angular;
        self.gravity_factor = gravity;
        Ok(())
    }

    /// Writes the settings, the shape with its children and materials, and the group filter;
    /// objects already in the maps are written as ids.
    pub fn save_with_children(
        &self,
        out: &mut dyn StreamOut,
        shapes: &mut ShapeToIdMap,
        materials: &mut MaterialToIdMap,
        group_filters: &mut GroupFilterToIdMap,
    ) {
        self.save_binary_state(out);
        save_shape_with_children(&self.shape, out, shapes, materials);
        save_group_filter_reference(
            out,
            self.collision_group.group_filter.as_ref(),
            group_filters,
        );
    }

    /// Reads what [`save_with_children`](Self::save_with_children) wrote.
    pub fn restore_with_children(
        inp: &mut dyn StreamIn,
        shapes: &mut IdToShapeMap,
        materials: &mut IdToMaterialMap,
        group_filters: &mut IdToGroupFilterMap,
    ) -> Result<Self, RestoreError> {
        let mut s = Self::new(
            Arc::new(EmptyShape::default()),
            RVec3::ZERO,
            Quat::IDENTITY,
            MotionType::Dynamic,
            0,
        );
        s.allowed_dofs = AllowedDofs::ALL;
        s.mass_properties_override = MassProperties::default();
        s.restore_binary_state(inp)?;
        s.shape = restore_shape_with_children(inp, shapes, materials)?
            .ok_or_else(|| RestoreError::new("Body has no shape"))?;
        s.collision_group.group_filter = restore_group_filter_reference(inp, group_filters)?;
        s.validate()?;
        Ok(s)
    }

    /// Rejects settings a world cannot make a body from: values that are not finite, a rotation
    /// that is not normalized, a velocity above its maximum, a position or shape outside the
    /// broadphase, more solver steps than a body holds, a moving body with a shape that must be
    /// static, or, for a body that can move, no degrees of freedom or no valid mass.
    pub(crate) fn validate(&self) -> Result<(), RestoreError> {
        let floats = [
            self.friction,
            self.restitution,
            self.linear_damping,
            self.angular_damping,
            self.max_linear_velocity,
            self.max_angular_velocity,
            self.gravity_factor,
            self.inertia_multiplier,
        ];
        let bounds = self.shape.local_bounds();
        let mut valid = floats.iter().all(|f| f.is_finite())
            && [
                self.friction,
                self.restitution,
                self.linear_damping,
                self.angular_damping,
            ]
            .iter()
            .all(|&f| f >= 0.0)
            && self.position.is_finite()
            && fits(to_vec3a(self.position))
            && is_valid_rotation(self.rotation)
            && at_least(self.max_linear_velocity, 0.0)
            && at_least(self.max_angular_velocity, 0.0)
            && self.gravity_factor.abs() <= MAX_GRAVITY_FACTOR
            && self.linear_velocity.length() <= self.max_linear_velocity
            && self.angular_velocity.length() <= self.max_angular_velocity
            && fits(bounds.min)
            && fits(bounds.max)
            && self.num_velocity_steps_override <= MAX_STEPS_OVERRIDE
            && self.num_position_steps_override <= MAX_STEPS_OVERRIDE
            && (self.motion_type == MotionType::Static || !self.shape.must_be_static())
            // A swept shape needs an inner radius to measure its motion against.
            && (self.motion_type != MotionType::Dynamic
                || self.motion_quality != MotionQuality::LinearCast
                || self.shape.inner_radius() > 0.0);
        if valid && self.has_mass_properties() {
            let mp = self.mass_properties();
            let moves = self.allowed_dofs.translation_mask() != Vec3A::ZERO;
            valid = self.allowed_dofs.0 & AllowedDofs::ALL.0 != 0
                && is_usable_inertia(&mp.inertia)
                && if moves {
                    at_least(mp.mass, MIN_MASS)
                } else {
                    mp.mass.is_finite()
                };
        }
        check(valid, "body creation settings")
    }
}

/// Strongest gravity factor a restored body may have; stronger ones overflow its velocity in a
/// step.
pub(crate) const MAX_GRAVITY_FACTOR: f32 = 1.0e6;

/// Lightest mass a restored body can move with; lighter ones overflow their velocities.
const MIN_MASS: f32 = 1.0e-9;

/// Most solver steps a body or constraint can ask for.
pub(crate) const MAX_STEPS_OVERRIDE: u32 = 255;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layers::GroupFilterTable;
    use crate::math::{Mat3A, Vec3A};
    use crate::shape::{BoxShape, ShapeRef};
    use crate::stream::StreamReader;

    fn settings(shape: ShapeRef) -> BodyCreationSettings {
        let mut s = BodyCreationSettings::new(
            shape,
            RVec3::new(1.0, 2.0, 3.0),
            Quat::from_rotation_z(0.3),
            MotionType::Kinematic,
            3,
        );
        s.linear_velocity = Vec3A::new(1.0, -2.0, 0.5);
        s.angular_velocity = Vec3A::new(0.1, 0.2, 0.3);
        s.user_data = 1234;
        s.collision_group = CollisionGroup::new(Some(Arc::new(GroupFilterTable::new(4))), 7, 2);
        s.allowed_dofs = AllowedDofs::PLANE_2D;
        s.allow_dynamic_or_kinematic = true;
        s.is_sensor = true;
        s.collide_kinematic_vs_non_dynamic = true;
        s.use_manifold_reduction = false;
        s.apply_gyroscopic_force = true;
        s.motion_quality = MotionQuality::LinearCast;
        s.enhanced_internal_edge_removal = true;
        s.allow_sleeping = false;
        s.friction = 0.7;
        s.restitution = 0.4;
        s.linear_damping = 0.11;
        s.angular_damping = 0.12;
        s.max_linear_velocity = 33.0;
        s.max_angular_velocity = 44.0;
        s.gravity_factor = 0.5;
        s.num_velocity_steps_override = 13;
        s.num_position_steps_override = 4;
        s.override_mass_properties = OverrideMassProperties::MassAndInertiaProvided;
        s.inertia_multiplier = 2.5;
        s.mass_properties_override = MassProperties {
            mass: 12.0,
            inertia: Mat3A::from_diagonal(glam::Vec3::new(1.0, 2.0, 3.0)),
        };
        s
    }

    #[test]
    fn every_field_round_trips_and_shared_objects_stay_shared() {
        let shape: ShapeRef = Arc::new(BoxShape::new(Vec3A::new(1.0, 2.0, 3.0), 0.05));
        let a = settings(shape.clone());
        let mut b = settings(shape);
        b.collision_group.group_filter = a.collision_group.group_filter.clone();
        b.position = RVec3::new(-5.0, 0.0, 0.0);

        let mut out = Vec::new();
        let (mut sm, mut mm, mut gm) = Default::default();
        a.save_with_children(&mut out, &mut sm, &mut mm, &mut gm);
        b.save_with_children(&mut out, &mut sm, &mut mm, &mut gm);

        let mut inp = StreamReader::new(&out);
        let (mut si, mut mi, mut gi) = Default::default();
        let ra = BodyCreationSettings::restore_with_children(&mut inp, &mut si, &mut mi, &mut gi)
            .unwrap();
        let rb = BodyCreationSettings::restore_with_children(&mut inp, &mut si, &mut mi, &mut gi)
            .unwrap();
        assert!(inp.is_eof());
        assert_eq!(format!("{ra:?}"), format!("{a:?}"));
        assert_eq!(format!("{rb:?}"), format!("{b:?}"));
        assert!(Arc::ptr_eq(&ra.shape, &rb.shape));
        // Identity comparison of the shape and filter: shared between the restored ones.
        let mut expected = rb.clone();
        expected.position = ra.position;
        assert_eq!(ra, expected);
    }

    #[test]
    fn invalid_enums_and_cut_off_data_are_rejected() {
        let s = settings(Arc::new(BoxShape::new(Vec3A::ONE, 0.05)));
        let mut out = Vec::new();
        s.save_binary_state(&mut out);
        let mut r = s.clone();
        assert!(r.restore_binary_state(&mut StreamReader::new(&out)).is_ok());
        assert!(
            r.restore_binary_state(&mut StreamReader::new(&out[..out.len() - 1]))
                .is_err()
        );
        // The motion type follows position, rotation, velocities, user data, group and layer.
        let mut prefix = Vec::new();
        let p: &mut dyn StreamOut = &mut prefix;
        p.write(&s.position);
        p.write(&s.rotation);
        p.write(&s.linear_velocity);
        p.write(&s.angular_velocity);
        p.write(&s.user_data);
        save_collision_group(p, &s.collision_group);
        p.write(&s.object_layer);
        let at = prefix.len();
        assert_eq!(out[at], MotionType::Kinematic as u8);
        out[at] = 9;
        assert!(
            r.restore_binary_state(&mut StreamReader::new(&out))
                .is_err()
        );
    }
}
