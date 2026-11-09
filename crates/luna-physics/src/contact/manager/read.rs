//! Reading the contact constraints of the last step.

use super::MAX_CONTACT_POINTS;
use crate::body::BodyId;
use crate::math::{RVec3, Vec3A, to_rvec3};
use crate::world::PhysicsWorld;

/// A contact constraint of the last step: `normal` points from body 1 towards body 2,
/// `points[..num_points]` are the contact points halfway between both surfaces in world space,
/// and `impulses` the impulse (N·s) the solver applied along the normal at each.
#[derive(Clone, Copy, Debug, Default)]
pub struct ContactInfo {
    pub body1: BodyId,
    pub body2: BodyId,
    pub normal: Vec3A,
    pub num_points: usize,
    pub points: [RVec3; MAX_CONTACT_POINTS],
    pub impulses: [f32; MAX_CONTACT_POINTS],
}

impl PhysicsWorld {
    /// The contact constraints of the last collision step that had awake bodies, whose bodies
    /// both still exist.
    pub fn contacts(&self) -> impl Iterator<Item = ContactInfo> + '_ {
        let manifolds = &self.contacts.read_cache().manifolds;
        self.contacts.constraints.iter().filter_map(move |c| {
            let m = manifolds.get(c.cached_manifold as usize)?;
            let (b1, b2) = (self.bodies.get(c.id1)?, self.bodies.get(c.id2)?);
            let (t1, t2) = (b1.center_of_mass_transform(), b2.center_of_mass_transform());
            let mut info = ContactInfo {
                body1: c.id1,
                body2: c.id2,
                normal: c.normal,
                num_points: c.num_points,
                ..Default::default()
            };
            for i in 0..c.num_points {
                let on1 = t1.transform_point3a(m.points[i].position1);
                let on2 = t2.transform_point3a(m.points[i].position2);
                info.points[i] = to_rvec3((on1 + on2) * 0.5);
                info.impulses[i] = c.points[i].non_penetration.total_lambda();
            }
            Some(info)
        })
    }
}
