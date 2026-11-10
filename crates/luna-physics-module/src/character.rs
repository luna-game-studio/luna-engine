//! Characters as entities: Jolt's `CharacterVirtual` (collide and slide, not a body) and the
//! rigid body `Character`, described by a `Character` component, steered through a
//! `CharacterInput` component and reporting a `CharacterState`. The entity's `Transform` is the
//! character's position (the shape's center).

use luna_ecs::{ChangeCursor, Disabled, Entity, Prefab, Registry, component};
use luna_physics::body::{Activation, BodyId, MotionType};
use luna_physics::character::{
    Character as RigidCharacter, CharacterSettings, CharacterVirtual, CharacterVirtualSettings,
    CharacterVsCharacterCollisionSimple, CollideWith, ExtendedUpdateSettings, GroundState,
};
use luna_physics::collision::AllHitCollector;
use luna_physics::geometry::Plane;
use luna_physics::layers::{NoFilter, ObjectLayer};
use luna_physics::math::{Affine3A, Quat, Vec3A, to_rvec3, to_vec3a};
use luna_physics::shape::ShapeRef;
use luna_physics::state::StateRecorder;
use luna_physics::stream::{StreamIn, StreamOut};
use luna_physics::world::PhysicsWorld;
use luna_platform::log;
use luna_scene::Transform;
use serde_json::{Value, json};

use crate::args::Fields;
use crate::{LAYER_MOVING, Physics, PhysicsBody, ShapeDesc, Velocity, spawn_owned_shape};

/// `Character::kind` of a `CharacterVirtual`.
pub const CHARACTER_VIRTUAL: u32 = 0;
/// `Character::kind` of a rigid body character.
pub const CHARACTER_RIGID: u32 = 1;

component! {
    /// A character of `luna.physics`, made at the next sync-in at the entity's `Transform`.
    /// `kind` is [`CHARACTER_VIRTUAL`] or [`CHARACTER_RIGID`], `shape` a shape entity, `layer` an
    /// object layer that takes moving bodies, `max_slope_angle` the steepest walkable slope
    /// (rad), `mass` in kg. Virtual characters only: `max_strength` is the most force they push
    /// bodies with (N), `inner_body` gives them a kinematic body that follows them so ray casts
    /// and sensors see them, `step_up` is the highest stair step they walk up and
    /// `stick_to_floor` how far they step down to keep to the floor (m; 0 turns either off).
    /// Rigid characters only: `friction`. The entity's `Transform` follows the character; moving
    /// the `Transform` teleports it. Editing this component makes the character again where it
    /// stands; removing it or despawning the entity removes the character.
    pub struct Character {
        #[values(virtual = CHARACTER_VIRTUAL, rigid = CHARACTER_RIGID)]
        pub kind: u32,
        pub shape: Option<Entity>,
        pub layer: u32,
        #[unit(rad)]
        pub max_slope_angle: f32,
        #[unit(kg)]
        pub mass: f32,
        pub max_strength: f32,
        pub friction: f32,
        pub inner_body: bool,
        #[unit(m)]
        pub step_up: f32,
        #[unit(m)]
        pub stick_to_floor: f32,
    }
}

impl Default for Character {
    fn default() -> Self {
        Character {
            kind: CHARACTER_VIRTUAL,
            shape: None,
            layer: LAYER_MOVING,
            max_slope_angle: 50f32.to_radians(),
            mass: 70.0,
            max_strength: 100.0,
            friction: 0.2,
            inner_body: true,
            step_up: 0.4,
            stick_to_floor: 0.5,
        }
    }
}

component! {
    /// What the character should do: `velocity` is the desired horizontal velocity (m/s, the
    /// component along up is ignored), `jump` a jump speed (m/s). Each write of this component
    /// with a `jump` makes the character jump once, at the first step it stands on the ground.
    pub struct CharacterInput {
        #[unit(m/s)]
        pub velocity: [f32; 3],
        #[unit(m/s)]
        pub jump: f32,
    }
}

impl Default for CharacterInput {
    fn default() -> Self {
        CharacterInput {
            velocity: [0.0; 3],
            jump: 0.0,
        }
    }
}

component! {
    /// The character after the last fixed step, written by the module when it changes.
    /// `ground_state` 0 on ground, 1 on steep ground, 2 touching something that does not support
    /// it, 3 in the air; `ground_entity` the entity it stands on (0 none); `contacts` its active
    /// contacts (virtual characters); `status` [`CharacterState::LIVE`], or
    /// [`CharacterState::INVALID`] when the `Character` component cannot make a character (the
    /// reason is logged).
    pub struct CharacterState {
        pub ground_state: u32,
        pub ground_entity: u64,
        pub ground_normal: [f32; 3],
        pub ground_velocity: [f32; 3],
        pub velocity: [f32; 3],
        pub contacts: u32,
        pub status: u32,
    }
    flags: OUTPUT
}

impl CharacterState {
    pub const LIVE: u32 = 1;
    pub const INVALID: u32 = 3;
}

impl Default for CharacterState {
    fn default() -> Self {
        CharacterState {
            ground_state: 3,
            ground_entity: 0,
            ground_normal: [0.0; 3],
            ground_velocity: [0.0; 3],
            velocity: [0.0; 3],
            contacts: 0,
            status: 0,
        }
    }
}

pub(crate) enum Kind {
    Virtual(Box<CharacterVirtual>),
    Rigid(RigidCharacter),
}

pub(crate) struct CharacterObject {
    pub kind: Kind,
    layer: ObjectLayer,
    input: CharacterInput,
    /// The jump speed of the last input write, until a step on the ground uses it.
    jump: f32,
    update: ExtendedUpdateSettings,
    /// The translation last written to the entity, to see teleports.
    written: [f32; 3],
}

impl CharacterObject {
    fn ground(&self) -> (GroundState, BodyId, Vec3A, Vec3A) {
        match &self.kind {
            Kind::Virtual(c) => (
                c.ground_state(),
                c.ground_body_id(),
                c.ground_normal(),
                c.ground_velocity(),
            ),
            Kind::Rigid(c) => (
                c.ground_state(),
                c.ground_body_id(),
                c.ground_normal(),
                c.ground_velocity(),
            ),
        }
    }

    pub(crate) fn body(&self) -> BodyId {
        match &self.kind {
            Kind::Virtual(v) => v.inner_body_id(),
            Kind::Rigid(r) => r.body_id(),
        }
    }
}

const GROUND_STATES: [GroundState; 4] = [
    GroundState::OnGround,
    GroundState::OnSteepGround,
    GroundState::NotSupported,
    GroundState::InAir,
];

const GROUND_NAMES: [&str; 4] = ["on_ground", "on_steep_ground", "not_supported", "in_air"];

/// Contacts below the lower third of the shape can support the character.
fn supporting_volume(shape: &ShapeRef) -> Plane {
    let b = shape.local_bounds();
    let h = b.max.y - b.min.y;
    Plane::new(Vec3A::Y, -(b.min.y + h / 3.0))
}

/// Spawns a character from JSON (`kind` virtual or rigid, `shape`, `position`, `rotation`,
/// `layer`, `max_slope_angle`, `mass`, `max_strength`, `friction`, `inner_body`,
/// `stick_to_floor`, `step_up`) and makes it at once.
pub fn create_character(registry: &mut Registry, args: &Value) -> Result<Entity, String> {
    let Some(physics) = crate::physics_of(registry) else {
        return Err("luna.physics is not running".into());
    };
    let f = Fields::new(Some(args), "")?;
    let kind = f.choice(
        "kind",
        CHARACTER_VIRTUAL,
        &[("virtual", CHARACTER_VIRTUAL), ("rigid", CHARACTER_RIGID)],
    )?;
    let shape_desc = match f.get("shape") {
        None => ShapeDesc::Capsule {
            half_height: 0.5,
            radius: 0.3,
        },
        Some(s) => crate::caps::shape_arg(Some(s)).map_err(|e| e.to_string())?,
    };
    let position = f.vec3("position", Vec3A::ZERO)?;
    let rotation = f.quat("rotation", Quat::IDENTITY)?;
    let d = Character::default();
    let mut c = Character {
        kind,
        layer: f.u32("layer", LAYER_MOVING)?,
        max_slope_angle: f.f32_in("max_slope_angle", d.max_slope_angle, 0.0, 1.57)?,
        mass: f.f32_in(
            "mass",
            if kind == CHARACTER_RIGID {
                80.0
            } else {
                d.mass
            },
            0.0,
            1.0e6,
        )?,
        max_strength: f.f32_in("max_strength", d.max_strength, 0.0, 1.0e9)?,
        friction: f.f32_in("friction", d.friction, 0.0, 10.0)?,
        inner_body: f.bool("inner_body", true)?,
        ..d
    };
    if !f.bool("stick_to_floor", true)? {
        c.stick_to_floor = 0.0;
    }
    c.step_up = f.f32_in("step_up", d.step_up, 0.0, 10.0)?;
    f.get("entity");
    f.finish()?;
    let max_layer = physics.layers().count;
    if !physics.layers().allows(c.layer, MotionType::Dynamic) {
        return Err(format!(
            "`layer` must be one of the {max_layer} object layers that allow moving bodies"
        ));
    }
    drop(physics);
    let shape = shape_desc.create()?;
    let e = registry.spawn((
        Transform {
            translation: position.to_array(),
            rotation: rotation.to_array(),
            scale: [1.0; 3],
        },
        CharacterInput::default(),
        CharacterState::default(),
    ));
    c.shape = Some(spawn_owned_shape(registry, &shape, e));
    registry.insert(e, (c,));
    crate::sync_in(registry);
    if registry.get::<CharacterState>(e).map(|s| s.status) != Some(CharacterState::LIVE) {
        registry.despawn(e);
        crate::sync_in(registry);
        return Err("the physics world is full".into());
    }
    Ok(e)
}

/// Makes the character `c` describes for entity `e`, or says why it cannot.
fn make(
    registry: &mut Registry,
    physics: &mut Physics,
    e: Entity,
    c: &Character,
) -> Result<CharacterObject, String> {
    if c.kind > CHARACTER_RIGID {
        return Err(format!(
            "`kind` {} is neither virtual (0) nor rigid (1)",
            c.kind
        ));
    }
    let numbers = [
        c.max_slope_angle,
        c.mass,
        c.max_strength,
        c.friction,
        c.step_up,
        c.stick_to_floor,
    ];
    if !numbers.iter().all(|x| x.is_finite() && *x >= 0.0) {
        return Err("the settings must be numbers of 0 or more".into());
    }
    if !physics.layers().allows(c.layer, MotionType::Dynamic) {
        return Err(format!("layer {} takes no moving bodies", c.layer));
    }
    let shape = physics
        .shape(registry, c.shape)
        .ok_or("`shape` names no entity holding a valid shape")?;
    let t = registry.get::<Transform>(e).copied().unwrap_or_default();
    let (position, rotation) = (
        Vec3A::from_array(t.translation),
        Quat::from_array(t.rotation),
    );
    let mut update = ExtendedUpdateSettings {
        stick_to_floor_step_down: Vec3A::new(0.0, -c.stick_to_floor, 0.0),
        walk_stairs_step_up: Vec3A::new(0.0, c.step_up, 0.0),
        ..Default::default()
    };
    if c.step_up == 0.0 {
        update.walk_stairs_step_up = Vec3A::ZERO;
    }
    let layer = c.layer as ObjectLayer;
    crate::state::plan(physics, e);
    let w = &mut physics.world;
    let support = supporting_volume(&shape);
    let kind = if c.kind == CHARACTER_VIRTUAL {
        let mut s = CharacterVirtualSettings::new(shape.clone());
        s.base.max_slope_angle = c.max_slope_angle;
        s.base.supporting_volume = support;
        s.mass = c.mass;
        s.max_strength = c.max_strength;
        if c.inner_body {
            s.inner_body_shape = Some(shape);
            s.inner_body_layer = layer;
        }
        let v = CharacterVirtual::new(&s, to_rvec3(position), rotation, e.to_bits(), w);
        Kind::Virtual(Box::new(v))
    } else {
        let mut s = CharacterSettings::new(shape);
        s.base.max_slope_angle = c.max_slope_angle;
        s.base.supporting_volume = support;
        s.layer = layer;
        s.mass = c.mass;
        s.friction = c.friction;
        let r = RigidCharacter::new(&s, to_rvec3(position), rotation, e.to_bits(), w);
        if !r.body_id().is_valid() {
            return Err("the physics world is full".into());
        }
        r.add_to_physics_system(w, Activation::Activate);
        registry.insert(
            e,
            (PhysicsBody {
                id: r.body_id().to_bits(),
            },),
        );
        if registry.get::<Velocity>(e).is_none() {
            registry.insert(e, (Velocity::default(),));
        }
        Kind::Rigid(r)
    };
    Ok(CharacterObject {
        kind,
        layer,
        input: CharacterInput::default(),
        jump: 0.0,
        update,
        written: t.translation,
    })
}

fn destroy(physics: &mut Physics, c: &CharacterObject) {
    let body = c.body();
    if body.is_valid() {
        crate::objects::destroy_bodies(physics, &[body]);
    }
}

/// Where sync-in stopped reading the change logs of `Character` and `CharacterInput`.
#[derive(Default)]
pub(crate) struct CharacterSync {
    cursors: Option<[ChangeCursor; 2]>,
}

fn tagged(registry: &Registry, e: Entity) -> bool {
    registry.get::<Prefab>(e).is_some() || registry.get::<Disabled>(e).is_some()
}

/// Makes, remakes and removes characters from the `Character` components that changed since the
/// last sync-in and those whose shape entity is in `edited` (sorted), in entity order; then takes
/// the inputs written since and the teleports. Runs after the bodies were synced.
pub(crate) fn sync_in(registry: &mut Registry, physics: &mut Physics, edited: &[Entity]) {
    let logged = match &mut physics.objects.character_sync.cursors {
        Some([made, input]) => registry
            .read_changes(made)
            .map(<[Entity]>::to_vec)
            .zip(registry.read_changes(input).map(<[Entity]>::to_vec)),
        None => {
            let ids = [
                registry.register::<Character>(),
                registry.register::<CharacterInput>(),
            ];
            physics.objects.character_sync.cursors = Some(ids.map(|id| registry.track_changes(id)));
            None
        }
    };
    let (mut dirty, mut inputs) = logged.unwrap_or_else(|| {
        // Every character again; jumps written before are taken as written now.
        let mut all: Vec<Entity> = physics.objects.characters.keys().copied().collect();
        registry
            .query::<(Entity, &Character)>()
            .for_each(registry, |(e, _)| all.push(e));
        (all.clone(), all)
    });
    dirty.extend(
        physics
            .objects
            .characters
            .iter()
            .filter(|(e, _)| {
                registry
                    .get::<Character>(**e)
                    .and_then(|c| c.shape)
                    .is_some_and(|s| crate::listed(edited, s))
            })
            .map(|(e, _)| *e),
    );
    for e in sorted(dirty) {
        sync_character(registry, physics, e);
    }
    for e in sorted(std::mem::take(&mut inputs)) {
        if let (Some(c), Some(i)) = (
            physics.objects.characters.get_mut(&e),
            registry.get::<CharacterInput>(e),
        ) {
            c.input = *i;
            c.jump = i.jump;
        }
    }
    let w = &mut physics.world;
    for (&e, c) in &mut physics.objects.characters {
        let Some(t) = registry.get::<Transform>(e) else {
            continue;
        };
        if t.translation != c.written {
            let p = to_rvec3(Vec3A::from_array(t.translation));
            match &mut c.kind {
                Kind::Virtual(v) => v.set_position(p, w),
                Kind::Rigid(r) => r.set_position(p, Activation::Activate, w),
            }
            c.written = t.translation;
        }
    }
}

fn sorted(mut v: Vec<Entity>) -> Vec<Entity> {
    v.sort_unstable();
    v.dedup();
    v
}

/// Brings the character of `e` in line with its `Character` component.
fn sync_character(registry: &mut Registry, physics: &mut Physics, e: Entity) {
    let old = physics.objects.characters.remove(&e);
    if let Some(o) = &old {
        destroy(physics, o);
    }
    let Some(c) = registry
        .get::<Character>(e)
        .copied()
        .filter(|_| !tagged(registry, e))
    else {
        if !registry.contains(e) {
            return;
        }
        if registry.get::<CharacterState>(e).is_some() {
            registry.remove::<CharacterState>(e);
        }
        let rigid = old.as_ref().filter(|o| matches!(o.kind, Kind::Rigid(_)));
        if let Some(o) = rigid
            && registry.get::<PhysicsBody>(e).map(|b| b.id) == Some(o.body().to_bits())
        {
            registry.remove::<PhysicsBody>(e);
        }
        return;
    };
    let status = match make(registry, physics, e, &c) {
        Ok(mut made) => {
            // A character made again keeps its input and unused jump.
            if let Some(o) = &old {
                (made.input, made.jump) = (o.input, o.jump);
            } else if let Some(i) = registry.get::<CharacterInput>(e) {
                made.input = *i;
            }
            physics.objects.characters.insert(e, made);
            CharacterState::LIVE
        }
        Err(error) => {
            if registry.get::<CharacterState>(e).map(|s| s.status) != Some(CharacterState::INVALID)
            {
                log::warn!("luna.physics: character {e:?} cannot be made: {error}");
            }
            CharacterState::INVALID
        }
    };
    match registry.get::<CharacterState>(e).map(|s| s.status) {
        Some(s) if s == status => {}
        Some(_) => registry.get_mut::<CharacterState>(e).unwrap().status = status,
        None => {
            registry.insert(
                e,
                (CharacterState {
                    status,
                    ..Default::default()
                },),
            );
        }
    }
}

/// Reach beyond a character's motion and stair and floor steps within which other characters'
/// bounds are looked at: covers both characters' predictive contact distance and padding.
const NEAR: f32 = 0.5;

/// The indices in `chars` (entity order) of the virtual characters that `chars[i]` may touch this
/// step: those whose inner body the broadphase finds within the bounds it can reach, and every
/// virtual character without an inner body (`loose`).
fn near_characters(
    w: &PhysicsWorld,
    entities: &[Entity],
    chars: &[&mut CharacterObject],
    loose: &[usize],
    i: usize,
    dt: f32,
) -> Vec<usize> {
    let Kind::Virtual(c) = &chars[i].kind else {
        return Vec::new();
    };
    let u = &chars[i].update;
    let transform = Affine3A::from_rotation_translation(
        c.rotation(),
        to_vec3a(c.center_of_mass_position()).into(),
    );
    let mut bounds = c.shape().world_space_bounds(&transform, Vec3A::ONE);
    let reach = c.linear_velocity().length() * dt
        + u.walk_stairs_step_up.length()
        + u.stick_to_floor_step_down.length()
        + u.walk_stairs_min_step_forward
        + u.walk_stairs_step_forward_test
        + NEAR;
    bounds.expand_by(Vec3A::splat(reach));
    let mut hits = AllHitCollector::<BodyId>::default();
    w.broad_phase_query()
        .collide_aabox(&bounds, &mut hits, &NoFilter, &NoFilter);
    let mut near: Vec<usize> = hits
        .hits
        .iter()
        .filter_map(|&id| {
            let e = Entity::from_bits(w.body(id)?.user_data())?;
            let j = entities.binary_search(&e).ok()?;
            match &chars[j].kind {
                Kind::Virtual(o) if j != i && o.inner_body_id() == id => Some(j),
                _ => None,
            }
        })
        .chain(loose.iter().copied().filter(|&j| j != i))
        .collect();
    // In entity order, so contacts are found in the same order whatever the broadphase layout.
    near.sort_unstable();
    near.dedup();
    near
}

/// Jolt's character samples: on the ground the character moves with the ground plus the input
/// (and jumps); in the air it keeps its vertical speed; gravity applies throughout. Each virtual
/// character collides with the characters the broadphase finds near it.
pub(crate) fn pre_step(physics: &mut Physics, dt: f32) {
    let gravity = physics.world.gravity();
    let w = &mut physics.world;
    let entities: Vec<Entity> = physics.objects.characters.keys().copied().collect();
    let mut chars: Vec<&mut CharacterObject> = physics.objects.characters.values_mut().collect();
    let loose: Vec<usize> = (0..chars.len())
        .filter(|&j| matches!(&chars[j].kind, Kind::Virtual(v) if !v.inner_body_id().is_valid()))
        .collect();
    for i in 0..chars.len() {
        let near = near_characters(w, &entities, &chars, &loose, i, dt);
        let (before, rest) = chars.split_at_mut(i);
        let (me, after) = rest.split_first_mut().unwrap();
        let input = Vec3A::from_array(me.input.velocity);
        let jump = me.jump;
        match &mut me.kind {
            Kind::Virtual(c) => {
                let up = c.up();
                let horizontal = input - input.dot(up) * up;
                let vertical = c.linear_velocity().dot(up) * up;
                let ground = c.ground_velocity();
                let towards_ground = (vertical - ground).dot(up) < 0.1;
                let mut v = if c.ground_state() == GroundState::OnGround && towards_ground {
                    let mut v = ground;
                    if jump > 0.0 {
                        v += jump * up;
                        me.jump = 0.0;
                    }
                    v
                } else {
                    vertical
                };
                v += gravity * dt + horizontal;
                c.set_linear_velocity(v);
                let others: Vec<&CharacterVirtual> = near
                    .iter()
                    .filter_map(|&j| {
                        let o = if j < i { &before[j] } else { &after[j - i - 1] };
                        match &o.kind {
                            Kind::Virtual(v) => Some(&**v),
                            Kind::Rigid(_) => None,
                        }
                    })
                    .collect();
                let others = CharacterVsCharacterCollisionSimple { characters: others };
                let with = CollideWith::layer(me.layer).with_characters(&others);
                c.extended_update(dt, gravity, &me.update, w, &with);
            }
            Kind::Rigid(c) => {
                let current = c.linear_velocity(w);
                let mut desired = input;
                if desired.length_squared() > 1.0e-12 || current.y < 0.0 || !c.is_supported() {
                    desired.y = current.y;
                }
                let mut v = 0.75 * current + 0.25 * desired;
                if jump > 0.0 && c.ground_state() == GroundState::OnGround {
                    v.y += jump;
                    me.jump = 0.0;
                }
                if v != current {
                    c.set_linear_velocity(v, w);
                    c.activate(w);
                }
            }
        }
    }
}

pub(crate) fn post_step(physics: &mut Physics) {
    for c in physics.objects.characters.values_mut() {
        if let Kind::Rigid(r) = &mut c.kind {
            r.post_simulation(0.05, &physics.world);
        }
    }
}

/// Writes each character's `Transform` translation and `CharacterState` where they changed, so a
/// character standing still is not written.
pub(crate) fn sync_out(registry: &mut Registry, physics: &mut Physics) {
    for (&e, c) in &mut physics.objects.characters {
        let (state, body, normal, ground_velocity) = c.ground();
        let ground_entity = physics.world.body(body).map_or(0, |b| b.user_data());
        let (position, velocity, contacts) = match &c.kind {
            Kind::Virtual(v) => (
                to_vec3a(v.position()),
                v.linear_velocity(),
                v.active_contacts().len() as u32,
            ),
            Kind::Rigid(r) => (
                to_vec3a(r.position(&physics.world)),
                r.linear_velocity(&physics.world),
                0,
            ),
        };
        let position = position.to_array();
        if registry
            .get::<Transform>(e)
            .is_some_and(|t| t.translation != position)
        {
            registry.get_mut::<Transform>(e).unwrap().translation = position;
        }
        c.written = position;
        let s = CharacterState {
            ground_state: GROUND_STATES.iter().position(|g| *g == state).unwrap() as u32,
            ground_entity,
            ground_normal: normal.to_array(),
            ground_velocity: ground_velocity.to_array(),
            velocity: velocity.to_array(),
            contacts,
            status: CharacterState::LIVE,
        };
        if registry
            .get::<CharacterState>(e)
            .is_some_and(|old| *old != s)
        {
            *registry.get_mut::<CharacterState>(e).unwrap() = s;
        }
    }
}

/// Appends every character's state and unused jump, in entity order, after the world state.
pub(crate) fn save_states(physics: &Physics, recorder: &mut StateRecorder) {
    for c in physics.objects.characters.values() {
        match &c.kind {
            Kind::Virtual(v) => v.save_state(recorder),
            Kind::Rigid(r) => r.save_state(recorder),
        }
        (&mut *recorder as &mut dyn StreamOut).write(&c.jump);
    }
}

pub(crate) fn restore_states(physics: &mut Physics, recorder: &mut StateRecorder) -> bool {
    for c in physics.objects.characters.values_mut() {
        match &mut c.kind {
            Kind::Virtual(v) => {
                v.restore_state(recorder);
                if recorder.is_failed() {
                    return false;
                }
                v.update_inner_body_transform(&mut physics.world);
            }
            Kind::Rigid(r) => r.restore_state(recorder),
        }
        (&mut *recorder as &mut dyn StreamIn).read(&mut c.jump);
    }
    !recorder.is_failed()
}

/// Sets a character's input (see `CharacterInput`).
pub fn move_character(
    registry: &mut Registry,
    entity: Entity,
    velocity: [f32; 3],
    jump: f32,
) -> Result<(), String> {
    let input = registry
        .get_mut::<CharacterInput>(entity)
        .ok_or_else(|| format!("entity {} is not a character", entity.to_bits()))?;
    *input = CharacterInput { velocity, jump };
    Ok(())
}

/// A character as JSON: its `CharacterState`.
pub fn character_info(registry: &Registry, entity: Entity) -> Result<Value, String> {
    let physics = crate::physics_of(registry).ok_or("luna.physics is not running")?;
    let c = physics
        .objects
        .characters
        .get(&entity)
        .ok_or_else(|| format!("entity {} is not a character", entity.to_bits()))?;
    let s = registry.get::<CharacterState>(entity).unwrap();
    let t = registry.get::<Transform>(entity).unwrap();
    let ch = registry.get::<Character>(entity).unwrap();
    let contacts: Vec<Value> = match &c.kind {
        Kind::Virtual(v) => v
            .active_contacts()
            .iter()
            .filter(|k| k.had_collision)
            .map(|k| {
                json!({
                    "entity": physics.entity(k.body_b).map_or(0, |e| e.to_bits()),
                    "position": to_vec3a(k.position).to_array(),
                    "normal": k.contact_normal.to_array(),
                    "distance": k.distance,
                })
            })
            .collect(),
        Kind::Rigid(_) => Vec::new(),
    };
    Ok(json!({
        "entity": entity.to_bits(),
        "kind": if ch.kind == CHARACTER_VIRTUAL { "virtual" } else { "rigid" },
        "position": t.translation,
        "velocity": s.velocity,
        "ground_state": GROUND_NAMES[s.ground_state as usize],
        "ground_entity": s.ground_entity,
        "ground_normal": s.ground_normal,
        "ground_velocity": s.ground_velocity,
        "contacts": contacts,
        "input": {"velocity": c.input.velocity, "jump": c.input.jump},
    }))
}
