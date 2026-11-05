//! Character tests: a test character like the reference character tests use (a capsule
//! steered by an extended update, logging its contact callbacks), and the scenarios.

mod rigid;
mod scenarios;
mod virtual_character;

use std::sync::{Arc, Mutex};

use crate::body::BodyId;
use crate::character::{
    CharacterContact, CharacterContactListener, CharacterContactSettings, CharacterId,
    CharacterVirtual, CharacterVirtualSettings, CharacterVsCharacterCollision,
    CharacterVsCharacterCollisionSimple, CollideWith, ExtendedUpdateSettings, GroundState,
};
use crate::geometry::Plane;
use crate::layers::tests::layers;
use crate::math::{RVec3, Vec3A, is_near_zero, to_rvec3, to_vec3a};
use crate::shape::{CapsuleShape, RotatedTranslatedShape, ShapeRef, SphereShape, SubShapeId};
use crate::step::tests::Ctx;

/// Which callback a log entry records.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EventType {
    ValidateBody,
    ValidateCharacter,
    AddBody,
    PersistBody,
    RemoveBody,
    AddCharacter,
    PersistCharacter,
    RemoveCharacter,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct LogEntry {
    pub kind: EventType,
    pub character: CharacterId,
    pub body2: BodyId,
    pub character2: CharacterId,
    pub sub_shape_id2: SubShapeId,
}

/// Logs the contact callbacks; a character that does not want to move does not slide.
#[derive(Default)]
pub(crate) struct TestListener {
    pub log: Mutex<Vec<LogEntry>>,
    pub horizontal_speed: Mutex<Vec3A>,
}

impl TestListener {
    fn push(
        &self,
        kind: EventType,
        character: &CharacterVirtual,
        body2: BodyId,
        character2: CharacterId,
        sub_shape_id2: SubShapeId,
    ) {
        self.log.lock().unwrap().push(LogEntry {
            kind,
            character: character.id(),
            body2,
            character2,
            sub_shape_id2,
        });
    }

    fn body_event(
        &self,
        kind: EventType,
        character: &CharacterVirtual,
        contact: &CharacterContact,
    ) {
        self.push(
            kind,
            character,
            contact.body_b,
            CharacterId::INVALID,
            contact.sub_shape_id_b,
        );
    }

    fn character_event(
        &self,
        kind: EventType,
        character: &CharacterVirtual,
        contact: &CharacterContact,
    ) {
        self.push(
            kind,
            character,
            BodyId::INVALID,
            contact.character_id_b,
            contact.sub_shape_id_b,
        );
    }

    pub fn entry_count(&self) -> usize {
        self.log.lock().unwrap().len()
    }

    pub fn clear(&self) {
        self.log.lock().unwrap().clear();
    }

    /// An event of `kind` between `character` and `body`.
    pub fn contains(&self, kind: EventType, character: CharacterId, body: BodyId) -> bool {
        self.log.lock().unwrap().iter().any(|e| {
            e.kind == kind
                && e.character == character
                && e.body2 == body
                && !e.character2.is_valid()
        })
    }
}

impl CharacterContactListener for TestListener {
    fn on_contact_validate(
        &self,
        character: &CharacterVirtual,
        contact: &CharacterContact,
    ) -> bool {
        self.body_event(EventType::ValidateBody, character, contact);
        true
    }

    fn on_character_contact_validate(
        &self,
        character: &CharacterVirtual,
        contact: &CharacterContact,
    ) -> bool {
        self.character_event(EventType::ValidateCharacter, character, contact);
        true
    }

    fn on_contact_added(
        &self,
        character: &CharacterVirtual,
        contact: &CharacterContact,
        _settings: &mut CharacterContactSettings,
    ) {
        self.body_event(EventType::AddBody, character, contact);
    }

    fn on_contact_persisted(
        &self,
        character: &CharacterVirtual,
        contact: &CharacterContact,
        _settings: &mut CharacterContactSettings,
    ) {
        self.body_event(EventType::PersistBody, character, contact);
    }

    fn on_contact_removed(&self, character: &CharacterVirtual, body: BodyId, sub: SubShapeId) {
        self.push(
            EventType::RemoveBody,
            character,
            body,
            CharacterId::INVALID,
            sub,
        );
    }

    fn on_character_contact_added(
        &self,
        character: &CharacterVirtual,
        contact: &CharacterContact,
        _settings: &mut CharacterContactSettings,
    ) {
        self.character_event(EventType::AddCharacter, character, contact);
    }

    fn on_character_contact_persisted(
        &self,
        character: &CharacterVirtual,
        contact: &CharacterContact,
        _settings: &mut CharacterContactSettings,
    ) {
        self.character_event(EventType::PersistCharacter, character, contact);
    }

    fn on_character_contact_removed(
        &self,
        character: &CharacterVirtual,
        other: CharacterId,
        sub: SubShapeId,
    ) {
        self.push(
            EventType::RemoveCharacter,
            character,
            BodyId::INVALID,
            other,
            sub,
        );
    }

    fn on_contact_solve(
        &self,
        character: &CharacterVirtual,
        contact: &CharacterContact,
        _character_velocity: Vec3A,
        new_character_velocity: &mut Vec3A,
    ) {
        // No sliding when the character does not want to move.
        if is_near_zero(*self.horizontal_speed.lock().unwrap(), 1.0e-12)
            && is_near_zero(contact.linear_velocity, 1.0e-12)
            && !character.is_slope_too_steep(contact.contact_normal)
        {
            *new_character_velocity = Vec3A::ZERO;
        }
    }
}

/// A standing capsule character steered like a player: ground velocity when on the ground,
/// gravity, horizontal input and an optional jump, moved by an extended update.
pub(crate) struct TestCharacter {
    pub initial_position: RVec3,
    pub height_standing: f32,
    pub radius_standing: f32,
    pub settings: CharacterVirtualSettings,
    pub update_settings: ExtendedUpdateSettings,
    pub horizontal_speed: Vec3A,
    /// Jumps on the next step when not zero (then resets).
    pub jump_speed: f32,
    pub character: Option<CharacterVirtual>,
    pub effective_velocity: Vec3A,
    pub listener: Arc<TestListener>,
}

impl TestCharacter {
    pub fn new() -> Self {
        Self {
            initial_position: RVec3::ZERO,
            height_standing: 1.35,
            radius_standing: 0.3,
            // The shape is made in `create`.
            settings: CharacterVirtualSettings::new(Arc::new(SphereShape::new(1.0))),
            update_settings: ExtendedUpdateSettings::default(),
            horizontal_speed: Vec3A::ZERO,
            jump_speed: 0.0,
            character: None,
            effective_velocity: Vec3A::ZERO,
            listener: Arc::new(TestListener::default()),
        }
    }

    pub fn create(&mut self, ctx: &mut Ctx) {
        let capsule: ShapeRef = Arc::new(CapsuleShape::new(
            0.5 * self.height_standing,
            self.radius_standing,
        ));
        self.settings.base.shape = Arc::new(RotatedTranslatedShape::new(
            Vec3A::new(0.0, 0.5 * self.height_standing + self.radius_standing, 0.0),
            crate::math::Quat::IDENTITY,
            capsule,
        ));
        // Contacts touching the lower sphere of the capsule support.
        self.settings.base.supporting_volume = Plane::new(Vec3A::Y, -self.height_standing);
        let mut character = CharacterVirtual::new(
            &self.settings,
            self.initial_position,
            crate::math::Quat::IDENTITY,
            0,
            &mut ctx.w,
        );
        character.set_listener(Some(self.listener.clone()));
        self.character = Some(character);
    }

    pub fn ch(&self) -> &CharacterVirtual {
        self.character.as_ref().unwrap()
    }

    pub fn ch_mut(&mut self) -> &mut CharacterVirtual {
        self.character.as_mut().unwrap()
    }

    pub fn position(&self) -> Vec3A {
        to_vec3a(self.ch().position())
    }

    pub fn ground_state(&self) -> GroundState {
        self.ch().ground_state()
    }

    pub fn num_contacts(&self) -> usize {
        self.ch().active_contacts().len()
    }

    pub fn set_position(&mut self, ctx: &mut Ctx, position: Vec3A) {
        self.character
            .as_mut()
            .unwrap()
            .set_position(to_rvec3(position), &mut ctx.w);
    }

    /// Steps the world, then the character (colliding with `others`).
    pub fn step_with(&mut self, ctx: &mut Ctx, others: &[&CharacterVirtual]) {
        ctx.simulate_single_step();
        *self.listener.horizontal_speed.lock().unwrap() = self.horizontal_speed;
        let gravity = ctx.w.gravity();
        let dt = ctx.dt;
        let character = self.character.as_mut().unwrap();

        let current_vertical_velocity = Vec3A::new(0.0, character.linear_velocity().y, 0.0);
        let ground_velocity = character.ground_velocity();
        let mut new_velocity = if character.ground_state() == GroundState::OnGround
            && current_vertical_velocity.y - ground_velocity.y < 0.1
        {
            // On the ground and not moving away from it: move with it, maybe jump.
            let v = ground_velocity + Vec3A::new(0.0, self.jump_speed, 0.0);
            self.jump_speed = 0.0;
            v
        } else {
            current_vertical_velocity
        };
        new_velocity += gravity * dt;
        new_velocity += self.horizontal_speed;
        character.set_linear_velocity(new_velocity);

        let start = character.position();
        let others = CharacterVsCharacterCollisionSimple {
            characters: others.to_vec(),
        };
        let with = CollideWith::layer(layers::MOVING)
            .with_characters(&others as &dyn CharacterVsCharacterCollision);
        character.extended_update(dt, gravity, &self.update_settings, &mut ctx.w, &with);
        self.effective_velocity = to_vec3a(character.position() - start) / dt;
    }

    pub fn step(&mut self, ctx: &mut Ctx) {
        self.step_with(ctx, &[]);
    }

    pub fn simulate(&mut self, ctx: &mut Ctx, time: f32) {
        for _ in 0..(time / ctx.dt).round() as u32 {
            self.step(ctx);
        }
    }
}
