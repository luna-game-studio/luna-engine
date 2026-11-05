//! A soft body particle and the collision it found this update.

use crate::geometry::Plane;
use crate::math::Vec3A;

/// A simulated particle; positions and velocities are relative to the body's center of mass
/// transform. Change the velocity or inverse mass to drive it; moving it directly can skip
/// collisions.
///
/// Shapes colliding with soft body vertices ([`Shape::collide_soft_body_vertices`]) read
/// `position` and `inv_mass`, and keep the deepest collision plane through
/// [`update_penetration`](Self::update_penetration) and [`set_collision`](Self::set_collision).
///
/// [`Shape::collide_soft_body_vertices`]: crate::shape::Shape::collide_soft_body_vertices
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SoftBodyVertex {
    pub(crate) previous_position: Vec3A,
    pub position: Vec3A,
    pub velocity: Vec3A,
    /// Nearest collision plane, relative to the soft body's center of mass; the normal points
    /// away from the shape.
    pub(crate) collision_plane: Plane,
    /// Index of the colliding shape that produced the plane; negative when none did.
    pub(crate) colliding_shape_index: i32,
    /// Whether the vertex touched something in the last update.
    pub(crate) has_contact: bool,
    /// Deepest penetration found so far (negative: in front of the plane).
    pub(crate) largest_penetration: f32,
    /// Inverse mass; 0 makes the vertex kinematic (shapes skip it).
    pub inv_mass: f32,
}

impl SoftBodyVertex {
    /// A vertex at rest at `position`, without collision.
    pub fn new(position: Vec3A, inv_mass: f32) -> Self {
        Self {
            previous_position: position,
            position,
            velocity: Vec3A::ZERO,
            collision_plane: Plane::default(),
            colliding_shape_index: -1,
            has_contact: false,
            largest_penetration: -f32::MAX,
            inv_mass,
        }
    }

    /// Forgets the collision, ready for a new search.
    pub fn reset_collision(&mut self) {
        self.largest_penetration = -f32::MAX;
        self.colliding_shape_index = -1;
        self.has_contact = false;
    }

    /// Records `penetration` if it is deeper than what was found so far; then the caller must
    /// store the plane with [`set_collision`](Self::set_collision).
    pub fn update_penetration(&mut self, penetration: f32) -> bool {
        if self.largest_penetration >= penetration {
            return false;
        }
        self.largest_penetration = penetration;
        true
    }

    pub fn set_collision(&mut self, plane: Plane, colliding_shape_index: i32) {
        self.collision_plane = plane;
        self.colliding_shape_index = colliding_shape_index;
    }

    pub fn collision_plane(&self) -> &Plane {
        &self.collision_plane
    }

    /// Index of the colliding shape that produced the collision plane (negative: none).
    pub fn colliding_shape_index(&self) -> i32 {
        self.colliding_shape_index
    }

    pub fn largest_penetration(&self) -> f32 {
        self.largest_penetration
    }

    /// Whether the vertex touched something in the last update.
    pub fn has_contact(&self) -> bool {
        self.has_contact
    }
}
