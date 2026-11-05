//! What both character controllers share: the up axis, the max slope, the supporting volume and
//! the ground the character stands on.

use crate::body::BodyId;
use crate::geometry::Plane;
use crate::material::{MaterialRef, default_material};
use crate::math::{PI, RVec3, Vec3A, acos, cos};
use crate::shape::{ShapeRef, SubShapeId};
use crate::stream::{StreamIn, StreamOut};

/// At or above this cosine of the max slope angle every slope is walkable.
pub(super) const NO_MAX_SLOPE_ANGLE: f32 = 0.9999;

/// How the character relates to the ground below it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum GroundState {
    /// On walkable ground: the character can move freely.
    OnGround,
    /// On a slope too steep to climb; the caller applies downward velocity to slide off it.
    OnSteepGround,
    /// Touching something that does not support it, so it should fall. The ground getters
    /// describe the touched object.
    NotSupported,
    /// Touching nothing.
    #[default]
    InAir,
}

/// Configuration shared by both character controllers.
#[derive(Clone, Debug)]
pub struct CharacterBaseSettings {
    /// Up direction of the character.
    pub up: Vec3A,
    /// Plane in character space: contacts behind it can support the character, contacts in
    /// front of it only block it. The default accepts every contact.
    pub supporting_volume: Plane,
    /// Steepest slope the character can still walk on (radians).
    pub max_slope_angle: f32,
    /// Removes ghost hits against internal edges of meshes (smoother, more expensive).
    pub enhanced_internal_edge_removal: bool,
    /// The character's volume, with its bottom at the origin (usually a capsule).
    pub shape: ShapeRef,
}

impl CharacterBaseSettings {
    pub fn new(shape: ShapeRef) -> Self {
        Self {
            up: Vec3A::Y,
            supporting_volume: Plane::new(Vec3A::Y, -1.0e10),
            max_slope_angle: 50.0 * PI / 180.0,
            enhanced_internal_edge_removal: false,
            shape,
        }
    }
}

/// Shape, orientation and ground state of a character.
#[derive(Clone, Debug)]
pub struct CharacterBase {
    pub(super) shape: ShapeRef,
    pub(super) up: Vec3A,
    pub(super) supporting_volume: Plane,
    pub(super) cos_max_slope_angle: f32,
    pub(super) ground_state: GroundState,
    pub(super) ground_body_id: BodyId,
    pub(super) ground_sub_shape_id: SubShapeId,
    pub(super) ground_position: RVec3,
    pub(super) ground_normal: Vec3A,
    pub(super) ground_velocity: Vec3A,
    pub(super) ground_material: MaterialRef,
    pub(super) ground_user_data: u64,
}

impl CharacterBase {
    pub(super) fn new(settings: &CharacterBaseSettings) -> Self {
        Self {
            shape: settings.shape.clone(),
            up: settings.up,
            supporting_volume: settings.supporting_volume,
            cos_max_slope_angle: cos(settings.max_slope_angle),
            ground_state: GroundState::InAir,
            ground_body_id: BodyId::INVALID,
            ground_sub_shape_id: SubShapeId::EMPTY,
            ground_position: RVec3::ZERO,
            ground_normal: Vec3A::ZERO,
            ground_velocity: Vec3A::ZERO,
            ground_material: default_material().clone(),
            ground_user_data: 0,
        }
    }

    pub fn set_max_slope_angle(&mut self, angle: f32) {
        self.cos_max_slope_angle = cos(angle);
    }

    pub fn max_slope_angle(&self) -> f32 {
        acos(self.cos_max_slope_angle)
    }

    pub fn cos_max_slope_angle(&self) -> f32 {
        self.cos_max_slope_angle
    }

    pub fn set_up(&mut self, up: Vec3A) {
        self.up = up;
    }

    pub fn up(&self) -> Vec3A {
        self.up
    }

    pub fn supporting_volume(&self) -> &Plane {
        &self.supporting_volume
    }

    pub fn set_supporting_volume(&mut self, plane: Plane) {
        self.supporting_volume = plane;
    }

    /// True when ground with this normal is too steep to walk on.
    pub fn is_slope_too_steep(&self, normal: Vec3A) -> bool {
        self.cos_max_slope_angle < NO_MAX_SLOPE_ANGLE
            && normal.dot(self.up) < self.cos_max_slope_angle
    }

    pub fn shape(&self) -> &ShapeRef {
        &self.shape
    }

    pub fn ground_state(&self) -> GroundState {
        self.ground_state
    }

    /// On walkable or steep ground.
    pub fn is_supported(&self) -> bool {
        matches!(
            self.ground_state,
            GroundState::OnGround | GroundState::OnSteepGround
        )
    }

    /// Contact point with the ground.
    pub fn ground_position(&self) -> RVec3 {
        self.ground_position
    }

    pub fn ground_normal(&self) -> Vec3A {
        self.ground_normal
    }

    /// World space velocity of the ground.
    pub fn ground_velocity(&self) -> Vec3A {
        self.ground_velocity
    }

    pub fn ground_material(&self) -> &MaterialRef {
        &self.ground_material
    }

    /// Body the character stands on (it may have been removed since).
    pub fn ground_body_id(&self) -> BodyId {
        self.ground_body_id
    }

    pub fn ground_sub_shape_id(&self) -> SubShapeId {
        self.ground_sub_shape_id
    }

    /// User data of the body the character stands on.
    pub fn ground_user_data(&self) -> u64 {
        self.ground_user_data
    }
}

impl crate::stream::StreamValue for GroundState {
    fn write_to(&self, out: &mut dyn StreamOut) {
        out.write(&(*self as u8));
    }
    fn read_from(&mut self, inp: &mut dyn StreamIn) {
        let mut v = *self as u8;
        inp.read(&mut v);
        *self = match v {
            0 => Self::OnGround,
            1 => Self::OnSteepGround,
            2 => Self::NotSupported,
            _ => Self::InAir,
        };
    }
}

impl CharacterBase {
    /// Writes the ground state and contact (not its material and user data, which are reset on
    /// restore).
    pub fn save_state(&self, out: &mut dyn StreamOut) {
        out.write(&self.ground_state);
        out.write(&self.ground_body_id);
        out.write(&self.ground_sub_shape_id);
        out.write(&self.ground_position);
        out.write(&self.ground_normal);
        out.write(&self.ground_velocity);
    }

    pub fn restore_state(&mut self, inp: &mut dyn StreamIn) {
        inp.read(&mut self.ground_state);
        inp.read(&mut self.ground_body_id);
        inp.read(&mut self.ground_sub_shape_id);
        inp.read(&mut self.ground_position);
        inp.read(&mut self.ground_normal);
        inp.read(&mut self.ground_velocity);
        self.ground_user_data = 0;
        self.ground_material = default_material().clone();
    }
}
