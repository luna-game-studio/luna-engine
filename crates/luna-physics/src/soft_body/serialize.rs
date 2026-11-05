//! Binary save and restore of soft body creation settings and of shared settings with their
//! materials.

use std::sync::Arc;

use super::{SoftBodyCreationSettings, SoftBodySharedSettings};
use crate::body::serialize::{MAX_GRAVITY_FACTOR, MAX_STEPS_OVERRIDE};
use crate::body::serialize::{restore_collision_group, save_collision_group};
use crate::material::default_material;
use crate::math::{Quat, RVec3, to_vec3a};
use crate::serialize::{
    GroupFilterToIdMap, IdToGroupFilterMap, IdToMaterialMap, IdToObjectMap, MaterialToIdMap,
    ObjectToIdMap, RestoreError, at_least, check, fits, is_valid_rotation, read_bytes,
    restore_group_filter_reference, restore_material_list, restore_object_reference,
    save_group_filter_reference, save_material_list, save_object_reference, write_bytes,
};
use crate::stream::{StreamIn, StreamOut};

pub type SharedSettingsToIdMap = ObjectToIdMap<SoftBodySharedSettings>;
pub type IdToSharedSettingsMap = IdToObjectMap<SoftBodySharedSettings>;

impl SoftBodySharedSettings {
    /// Writes the settings and their materials, or only an id when `map` has them already.
    pub fn save_with_materials(
        self: &Arc<Self>,
        out: &mut dyn StreamOut,
        map: &mut SharedSettingsToIdMap,
        materials: &mut MaterialToIdMap,
    ) {
        save_object_reference(out, Some(self), map, |s, out| {
            write_bytes(out, &s.save_binary_state());
            let list: Vec<_> = s.materials.iter().map(|m| Some(m.clone())).collect();
            save_material_list(out, &list, materials);
        });
    }

    /// Reads what [`save_with_materials`](Self::save_with_materials) wrote.
    pub fn restore_with_materials(
        inp: &mut dyn StreamIn,
        map: &mut IdToSharedSettingsMap,
        materials: &mut IdToMaterialMap,
    ) -> Result<Option<Arc<Self>>, RestoreError> {
        restore_object_reference(inp, map, |inp| {
            let data = read_bytes(inp);
            let mut s = Self::restore_binary_state(&data)
                .ok_or_else(|| RestoreError::new("Failed to restore soft body settings"))?;
            s.materials = restore_material_list(inp, materials)?
                .into_iter()
                .map(|m| m.unwrap_or_else(|| default_material().clone()))
                .collect();
            check(s.is_valid(), "soft body face material")?;
            Ok(Arc::new(s))
        })
    }
}

impl SoftBodyCreationSettings {
    /// Writes every field except the shared settings and the group filter (see
    /// [`save_with_children`](Self::save_with_children)).
    pub fn save_binary_state(&self, out: &mut dyn StreamOut) {
        out.write(&self.position);
        out.write(&self.rotation);
        out.write(&self.user_data);
        out.write(&self.object_layer);
        save_collision_group(out, &self.collision_group);
        out.write(&self.num_iterations);
        out.write(&[
            self.linear_damping,
            self.max_linear_velocity,
            self.restitution,
            self.friction,
            self.pressure,
            self.gravity_factor,
            self.vertex_radius,
        ]);
        out.write(&[
            self.update_position,
            self.make_rotation_identity,
            self.allow_sleeping,
            self.faces_double_sided,
        ]);
    }

    /// Reads what [`save_binary_state`](Self::save_binary_state) wrote into `self` (the shared
    /// settings and the group filter stay).
    pub fn restore_binary_state(&mut self, inp: &mut dyn StreamIn) -> Result<(), RestoreError> {
        inp.read(&mut self.position);
        inp.read(&mut self.rotation);
        inp.read(&mut self.user_data);
        inp.read(&mut self.object_layer);
        restore_collision_group(inp, &mut self.collision_group);
        inp.read(&mut self.num_iterations);
        let mut floats = [
            self.linear_damping,
            self.max_linear_velocity,
            self.restitution,
            self.friction,
            self.pressure,
            self.gravity_factor,
            self.vertex_radius,
        ];
        inp.read(&mut floats);
        let mut flags = [
            self.update_position,
            self.make_rotation_identity,
            self.allow_sleeping,
            self.faces_double_sided,
        ];
        inp.read(&mut flags);
        if inp.is_failed() {
            return Err(RestoreError::new(
                "Error reading soft body creation settings",
            ));
        }
        [
            self.linear_damping,
            self.max_linear_velocity,
            self.restitution,
            self.friction,
            self.pressure,
            self.gravity_factor,
            self.vertex_radius,
        ] = floats;
        [
            self.update_position,
            self.make_rotation_identity,
            self.allow_sleeping,
            self.faces_double_sided,
        ] = flags;
        Ok(())
    }

    /// Writes the settings, the shared settings with their materials and the group filter;
    /// objects already in the maps are written as ids.
    pub fn save_with_children(
        &self,
        out: &mut dyn StreamOut,
        shared: &mut SharedSettingsToIdMap,
        materials: &mut MaterialToIdMap,
        group_filters: &mut GroupFilterToIdMap,
    ) {
        self.save_binary_state(out);
        self.settings.save_with_materials(out, shared, materials);
        save_group_filter_reference(
            out,
            self.collision_group.group_filter.as_ref(),
            group_filters,
        );
    }

    /// Reads what [`save_with_children`](Self::save_with_children) wrote.
    pub fn restore_with_children(
        inp: &mut dyn StreamIn,
        shared: &mut IdToSharedSettingsMap,
        materials: &mut IdToMaterialMap,
        group_filters: &mut IdToGroupFilterMap,
    ) -> Result<Self, RestoreError> {
        let mut s = Self::new(Default::default(), RVec3::ZERO, Quat::IDENTITY, 0);
        s.restore_binary_state(inp)?;
        s.settings = SoftBodySharedSettings::restore_with_materials(inp, shared, materials)?
            .ok_or_else(|| RestoreError::new("Soft body has no shared settings"))?;
        s.collision_group.group_filter = restore_group_filter_reference(inp, group_filters)?;
        s.validate()?;
        Ok(s)
    }

    /// Rejects settings a world cannot make a soft body from: values that are not finite, a
    /// rotation that is not normalized, a position outside the broadphase or more iterations
    /// than a soft body may ask for.
    pub(crate) fn validate(&self) -> Result<(), RestoreError> {
        let floats = [
            self.linear_damping,
            self.max_linear_velocity,
            self.restitution,
            self.friction,
            self.pressure,
            self.gravity_factor,
        ];
        let valid = floats.iter().all(|f| f.is_finite())
            && at_least(self.vertex_radius, 0.0)
            && [self.linear_damping, self.restitution, self.friction]
                .iter()
                .all(|&f| f >= 0.0)
            && self.gravity_factor.abs() <= MAX_GRAVITY_FACTOR
            && self.position.is_finite()
            && fits(to_vec3a(self.position))
            && is_valid_rotation(self.rotation)
            && self.num_iterations <= MAX_STEPS_OVERRIDE;
        check(valid, "soft body creation settings")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layers::{CollisionGroup, GroupFilterTable};
    use crate::material::PhysicsMaterialSimple;
    use crate::stream::StreamReader;

    #[test]
    fn creation_settings_round_trip_with_shared_settings_and_materials() {
        let mut shared = SoftBodySharedSettings::create_cube(3, 0.5);
        shared.materials = vec![
            Arc::new(PhysicsMaterialSimple::new("Rubber", [1, 2, 3, 4])),
            default_material().clone(),
        ];
        shared.optimize();
        let shared = Arc::new(shared);
        let mut a = SoftBodyCreationSettings::new(
            shared.clone(),
            RVec3::new(1.0, 2.0, 3.0),
            Quat::from_rotation_x(0.5),
            2,
        );
        a.user_data = 9;
        a.collision_group = CollisionGroup::new(Some(Arc::new(GroupFilterTable::new(3))), 1, 2);
        a.num_iterations = 7;
        a.linear_damping = 0.3;
        a.max_linear_velocity = 50.0;
        a.restitution = 0.2;
        a.friction = 0.6;
        a.pressure = 1000.0;
        a.gravity_factor = 0.5;
        a.vertex_radius = 0.01;
        a.update_position = false;
        a.make_rotation_identity = false;
        a.allow_sleeping = false;
        a.faces_double_sided = true;
        let mut b = a.clone();
        b.position = RVec3::new(-1.0, 0.0, 0.0);

        let mut out = Vec::new();
        let (mut sm, mut mm, mut gm) = Default::default();
        a.save_with_children(&mut out, &mut sm, &mut mm, &mut gm);
        b.save_with_children(&mut out, &mut sm, &mut mm, &mut gm);
        let mut inp = StreamReader::new(&out);
        let (mut si, mut mi, mut gi) = Default::default();
        let ra =
            SoftBodyCreationSettings::restore_with_children(&mut inp, &mut si, &mut mi, &mut gi)
                .unwrap();
        let rb =
            SoftBodyCreationSettings::restore_with_children(&mut inp, &mut si, &mut mi, &mut gi)
                .unwrap();
        assert!(inp.is_eof());
        assert_eq!(format!("{ra:?}"), format!("{a:?}"));
        assert_eq!(format!("{rb:?}"), format!("{b:?}"));
        assert!(Arc::ptr_eq(&ra.settings, &rb.settings));
        assert!(Arc::ptr_eq(&ra.settings.materials[1], default_material()));
        assert!(
            SoftBodyCreationSettings::restore_with_children(
                &mut StreamReader::new(&out[..out.len() / 2]),
                &mut Default::default(),
                &mut Default::default(),
                &mut Default::default()
            )
            .is_err()
        );
    }
}
