//! Character contacts, the contact listener and character vs character collision.

use std::sync::atomic::{AtomicU32, Ordering};

use crate::body::{Body, BodyId, MotionType};
use crate::collision::{
    CollideShapeResult, CollideShapeSettings, CollisionCollector, CollisionResult,
    DefaultShapeFilter, ShapeCast, ShapeCastResult, ShapeCastSettings,
    cast_shape_vs_shape_world_space, collide_shape_vs_shape,
};
use crate::geometry::ray::{RayInvDirection, ray_aabox_hits};
use crate::material::{MaterialRef, default_material};
use crate::math::{Affine3A, Quat, RVec3, Vec3A, to_vec3a};
use crate::shape::{ShapeRef, SubShapeId, SubShapeIdCreator};

use super::CharacterVirtual;

/// Identifies a [`CharacterVirtual`]; used to sort contacts deterministically and to report
/// contacts with characters that may have been deleted.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct CharacterId(u32);

static NEXT_CHARACTER_ID: AtomicU32 = AtomicU32::new(1);

impl CharacterId {
    pub const INVALID: Self = Self(u32::MAX);

    /// A chosen id; never give two characters the same one.
    pub const fn new(value: u32) -> Self {
        Self(value)
    }

    pub const fn value(self) -> u32 {
        self.0
    }

    pub const fn is_valid(self) -> bool {
        self.0 != u32::MAX
    }

    /// The next id of a global counter that starts at 1.
    pub fn next() -> Self {
        loop {
            let id = NEXT_CHARACTER_ID.fetch_add(1, Ordering::Relaxed);
            if id != u32::MAX {
                return Self(id);
            }
        }
    }

    /// Restarts the global counter, e.g. to make a second run hand out the same ids.
    pub fn set_next(value: u32) {
        NEXT_CHARACTER_ID.store(value, Ordering::Relaxed);
    }
}

impl Default for CharacterId {
    fn default() -> Self {
        Self::INVALID
    }
}

/// Lets a contact listener change how the character and the touched object interact.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CharacterContactSettings {
    /// The velocity of the touched object can push the character.
    pub can_push_character: bool,
    /// The character can push the touched body with impulses (rigid bodies only: another
    /// character only moves in its own update).
    pub can_receive_impulses: bool,
}

impl Default for CharacterContactSettings {
    fn default() -> Self {
        Self {
            can_push_character: true,
            can_receive_impulses: true,
        }
    }
}

/// The body (or character) and sub shape a contact is with.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct CharacterContactKey {
    /// Body touched (invalid for a character).
    pub body_b: BodyId,
    /// Character touched (invalid for a body).
    pub character_id_b: CharacterId,
    pub sub_shape_id_b: SubShapeId,
}

/// Shape and placement of another character, kept with a contact against it.
#[derive(Clone, Debug)]
pub(crate) struct OtherCharacter {
    pub shape: ShapeRef,
    pub center_of_mass_position: RVec3,
    pub rotation: Quat,
    pub padding: f32,
}

/// A contact between a character and a body or another character.
#[derive(Clone, Debug)]
pub struct CharacterContact {
    pub body_b: BodyId,
    pub character_id_b: CharacterId,
    pub sub_shape_id_b: SubShapeId,
    /// Where the character touches.
    pub position: RVec3,
    /// Velocity of the contact point.
    pub linear_velocity: Vec3A,
    /// Contact normal, pointing towards the character.
    pub contact_normal: Vec3A,
    /// Surface normal: flipped for back facing contacts, and the contact normal when that
    /// points up more.
    pub surface_normal: Vec3A,
    /// Distance to the contact: <= 0 is touching, > 0 is predictive.
    pub distance: f32,
    /// Fraction along the path where the contact happens.
    pub fraction: f32,
    /// Motion type of B (another character counts as kinematic).
    pub motion_type_b: MotionType,
    pub is_sensor_b: bool,
    pub user_data: u64,
    pub material: MaterialRef,
    /// The character actually collided (a predictive contact may never become real).
    pub had_collision: bool,
    /// The validate callback discarded the contact, or B is a sensor.
    pub was_discarded: bool,
    /// The velocity of the contact point pushes the character.
    pub can_push_character: bool,
    /// The contact is with a back facing triangle or shape.
    pub is_back_facing_contact: bool,
    pub(crate) character_b: Option<OtherCharacter>,
}

impl Default for CharacterContact {
    fn default() -> Self {
        Self {
            body_b: BodyId::INVALID,
            character_id_b: CharacterId::INVALID,
            sub_shape_id_b: SubShapeId::EMPTY,
            position: RVec3::ZERO,
            linear_velocity: Vec3A::ZERO,
            contact_normal: Vec3A::ZERO,
            surface_normal: Vec3A::ZERO,
            distance: 0.0,
            fraction: 0.0,
            motion_type_b: MotionType::Static,
            is_sensor_b: false,
            user_data: 0,
            material: default_material().clone(),
            had_collision: false,
            was_discarded: false,
            can_push_character: true,
            is_back_facing_contact: false,
            character_b: None,
        }
    }
}

impl CharacterContact {
    pub fn key(&self) -> CharacterContactKey {
        CharacterContactKey {
            body_b: self.body_b,
            character_id_b: self.character_id_b,
            sub_shape_id_b: self.sub_shape_id_b,
        }
    }

    /// Same body or character (any sub shape).
    pub fn is_same_body(&self, other: &CharacterContact) -> bool {
        self.body_b == other.body_b && self.character_id_b == other.character_id_b
    }

    /// The contact is with another character rather than a body.
    pub fn is_with_character(&self) -> bool {
        self.character_id_b.is_valid()
    }
}

/// Receives the contacts of a [`CharacterVirtual`]. Its own contacts (also with sensors) go here,
/// not to the world's contact listener.
#[allow(unused_variables)]
pub trait CharacterContactListener: Send + Sync {
    /// Adjusts the velocity of a body as the character sees it (e.g. a conveyor belt).
    fn on_adjust_body_velocity(
        &self,
        character: &CharacterVirtual,
        body2: &Body,
        linear_velocity: &mut Vec3A,
        angular_velocity: &mut Vec3A,
    ) {
    }

    /// Whether the character may collide with this body.
    fn on_contact_validate(
        &self,
        character: &CharacterVirtual,
        contact: &CharacterContact,
    ) -> bool {
        true
    }

    /// The character touches a body for the first time.
    fn on_contact_added(
        &self,
        character: &CharacterVirtual,
        contact: &CharacterContact,
        settings: &mut CharacterContactSettings,
    ) {
    }

    /// The character still touches a body.
    fn on_contact_persisted(
        &self,
        character: &CharacterVirtual,
        contact: &CharacterContact,
        settings: &mut CharacterContactSettings,
    ) {
    }

    /// The character stopped touching a body (which may not exist anymore).
    fn on_contact_removed(
        &self,
        character: &CharacterVirtual,
        body_id2: BodyId,
        sub_shape_id2: SubShapeId,
    ) {
    }

    /// Whether the character may collide with another character.
    fn on_character_contact_validate(
        &self,
        character: &CharacterVirtual,
        contact: &CharacterContact,
    ) -> bool {
        true
    }

    fn on_character_contact_added(
        &self,
        character: &CharacterVirtual,
        contact: &CharacterContact,
        settings: &mut CharacterContactSettings,
    ) {
    }

    fn on_character_contact_persisted(
        &self,
        character: &CharacterVirtual,
        contact: &CharacterContact,
        settings: &mut CharacterContactSettings,
    ) {
    }

    /// The character stopped touching another character (which may have been deleted).
    fn on_character_contact_removed(
        &self,
        character: &CharacterVirtual,
        other_character_id: CharacterId,
        sub_shape_id2: SubShapeId,
    ) {
    }

    /// The solver slides the character along `contact`: `character_velocity` became
    /// `new_character_velocity`, which the listener may change (e.g. to stop sliding).
    fn on_contact_solve(
        &self,
        character: &CharacterVirtual,
        contact: &CharacterContact,
        character_velocity: Vec3A,
        new_character_velocity: &mut Vec3A,
    ) {
    }

    /// Same as `on_contact_solve` for a contact with another character.
    fn on_character_contact_solve(
        &self,
        character: &CharacterVirtual,
        contact: &CharacterContact,
        character_velocity: Vec3A,
        new_character_velocity: &mut Vec3A,
    ) {
    }
}

/// A collector that also accepts hits against other characters.
pub trait CharacterCollector<R: CollisionResult>: CollisionCollector<R> {
    /// A hit against `other` (the hit's body id is invalid).
    fn add_character_hit(&mut self, other: &CharacterVirtual, hit: &R);
}

/// Finds collisions between a character and other characters. Characters are not in the
/// broadphase, so the application decides which characters can meet.
pub trait CharacterVsCharacterCollision {
    /// Collides `character` (center of mass at `center_of_mass_position`) with other
    /// characters; hits are relative to `base_offset`.
    fn collide_character(
        &self,
        character: &CharacterVirtual,
        center_of_mass_position: RVec3,
        rotation: Quat,
        settings: &CollideShapeSettings,
        base_offset: RVec3,
        collector: &mut dyn CharacterCollector<CollideShapeResult>,
    );

    /// Sweeps `character` along `direction` against other characters; hits are relative to
    /// `base_offset`.
    #[allow(clippy::too_many_arguments)]
    fn cast_character(
        &self,
        character: &CharacterVirtual,
        center_of_mass_position: RVec3,
        rotation: Quat,
        direction: Vec3A,
        settings: &ShapeCastSettings,
        base_offset: RVec3,
        collector: &mut dyn CharacterCollector<ShapeCastResult>,
    );
}

/// Tests against every character in a list (brute force; a tree pays off for many characters).
#[derive(Default)]
pub struct CharacterVsCharacterCollisionSimple<'a> {
    pub characters: Vec<&'a CharacterVirtual>,
}

/// Forwards the hits of one other character to a [`CharacterCollector`].
struct HitsAgainst<'a, 'b, R: CollisionResult> {
    other: &'a CharacterVirtual,
    collector: &'b mut dyn CharacterCollector<R>,
}

impl<R: CollisionResult> CollisionCollector<R> for HitsAgainst<'_, '_, R> {
    fn add_hit(&mut self, hit: &R) {
        self.collector.add_character_hit(self.other, hit);
    }
    fn early_out_fraction(&self) -> f32 {
        self.collector.early_out_fraction()
    }
    fn reset_early_out_fraction(&mut self, fraction: f32) {
        self.collector.reset_early_out_fraction(fraction);
    }
}

fn relative_transform(position: RVec3, rotation: Quat, base_offset: RVec3) -> Affine3A {
    Affine3A::from_rotation_translation(rotation, to_vec3a(position - base_offset).into())
}

impl CharacterVsCharacterCollision for CharacterVsCharacterCollisionSimple<'_> {
    fn collide_character(
        &self,
        character: &CharacterVirtual,
        center_of_mass_position: RVec3,
        rotation: Quat,
        settings: &CollideShapeSettings,
        base_offset: RVec3,
        collector: &mut dyn CharacterCollector<CollideShapeResult>,
    ) {
        let transform1 = relative_transform(center_of_mass_position, rotation, base_offset);
        let shape1 = character.shape();
        let bounds1 = shape1.world_space_bounds(&transform1, Vec3A::ONE);
        for &other in &self.characters {
            if other.id() == character.id() || collector.should_early_out() {
                continue;
            }
            let transform2 = relative_transform(
                other.center_of_mass_position(),
                other.rotation(),
                base_offset,
            );
            // The other character's padding is part of its outer shell.
            let settings = CollideShapeSettings {
                max_separation_distance: settings.max_separation_distance
                    + other.character_padding(),
                ..*settings
            };
            let shape2 = other.shape();
            let mut bounds2 = shape2.world_space_bounds(&transform2, Vec3A::ONE);
            bounds2.expand_by(Vec3A::splat(settings.max_separation_distance));
            if !bounds1.overlaps(&bounds2) {
                continue;
            }
            let mut hits = HitsAgainst { other, collector };
            collide_shape_vs_shape(
                &**shape1,
                &**shape2,
                Vec3A::ONE,
                Vec3A::ONE,
                &transform1,
                &transform2,
                SubShapeIdCreator::new(),
                SubShapeIdCreator::new(),
                &settings,
                &mut hits,
                &DefaultShapeFilter,
            );
        }
    }

    fn cast_character(
        &self,
        character: &CharacterVirtual,
        center_of_mass_position: RVec3,
        rotation: Quat,
        direction: Vec3A,
        settings: &ShapeCastSettings,
        base_offset: RVec3,
        collector: &mut dyn CharacterCollector<ShapeCastResult>,
    ) {
        let transform1 = relative_transform(center_of_mass_position, rotation, base_offset);
        let shape_cast = ShapeCast::new(&**character.shape(), Vec3A::ONE, transform1, direction);
        let origin = shape_cast.shape_world_bounds.center();
        let extents =
            shape_cast.shape_world_bounds.extent() + Vec3A::splat(settings.extra_convex_radius);
        let inv_direction = RayInvDirection::new(direction);
        for &other in &self.characters {
            if other.id() == character.id() || collector.should_early_out() {
                continue;
            }
            let transform2 = relative_transform(
                other.center_of_mass_position(),
                other.rotation(),
                base_offset,
            );
            let cast_settings = ShapeCastSettings {
                extra_convex_radius: settings.extra_convex_radius + other.character_padding(),
                ..*settings
            };
            // Sweep the bounds of this character against the bounds of the other one.
            let shape2 = other.shape();
            let mut bounds2 = shape2.world_space_bounds(&transform2, Vec3A::ONE);
            bounds2.expand_by(extents + Vec3A::splat(other.character_padding()));
            if !ray_aabox_hits(origin, &inv_direction, bounds2.min, bounds2.max, 1.0) {
                continue;
            }
            let mut hits = HitsAgainst { other, collector };
            cast_shape_vs_shape_world_space(
                &shape_cast,
                &cast_settings,
                &**shape2,
                Vec3A::ONE,
                &DefaultShapeFilter,
                &transform2,
                SubShapeIdCreator::new(),
                SubShapeIdCreator::new(),
                &mut hits,
            );
        }
    }
}

impl crate::stream::StreamValue for CharacterId {
    fn write_to(&self, out: &mut dyn crate::stream::StreamOut) {
        out.write(&self.0);
    }
    fn read_from(&mut self, inp: &mut dyn crate::stream::StreamIn) {
        inp.read(&mut self.0);
    }
}

/// The state of a contact the character collided with (the other character, user data and
/// material are not saved: they come back empty and default).
impl crate::stream::StreamValue for CharacterContact {
    fn write_to(&self, out: &mut dyn crate::stream::StreamOut) {
        out.write(&self.body_b);
        out.write(&self.character_id_b);
        out.write(&self.sub_shape_id_b);
        out.write(&self.position);
        out.write(&self.linear_velocity);
        out.write(&self.contact_normal);
        out.write(&self.surface_normal);
        out.write(&self.distance);
        out.write(&self.fraction);
        out.write(&(self.motion_type_b as u8));
        out.write(&self.is_sensor_b);
        out.write(&self.had_collision);
        out.write(&self.was_discarded);
        out.write(&self.can_push_character);
        out.write(&self.is_back_facing_contact);
    }
    fn read_from(&mut self, inp: &mut dyn crate::stream::StreamIn) {
        inp.read(&mut self.body_b);
        inp.read(&mut self.character_id_b);
        inp.read(&mut self.sub_shape_id_b);
        inp.read(&mut self.position);
        inp.read(&mut self.linear_velocity);
        inp.read(&mut self.contact_normal);
        inp.read(&mut self.surface_normal);
        inp.read(&mut self.distance);
        inp.read(&mut self.fraction);
        let mut motion = self.motion_type_b as u8;
        inp.read(&mut motion);
        self.motion_type_b = match motion {
            0 => MotionType::Static,
            1 => MotionType::Kinematic,
            _ => MotionType::Dynamic,
        };
        inp.read(&mut self.is_sensor_b);
        inp.read(&mut self.had_collision);
        inp.read(&mut self.was_discarded);
        inp.read(&mut self.can_push_character);
        inp.read(&mut self.is_back_facing_contact);
        self.character_b = None;
        self.user_data = 0;
        self.material = default_material().clone();
    }
}
