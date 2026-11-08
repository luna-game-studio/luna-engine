//! Characters as entities: Jolt's `CharacterVirtual` (collide and slide, not a body) and the
//! rigid body `Character`, steered through a `CharacterInput` component and reporting a
//! `CharacterState`. The entity's `Transform` is the character's position (the shape's center).

use luna_ecs::{Entity, World, component};
use luna_physics::body::{Activation, BodyId};
use luna_physics::character::{
    Character as RigidCharacter, CharacterSettings, CharacterVirtual, CharacterVirtualSettings,
    CharacterVsCharacterCollisionSimple, CollideWith, ExtendedUpdateSettings, GroundState,
};
use luna_physics::collision::AllHitCollector;
use luna_physics::geometry::Plane;
use luna_physics::layers::{NoFilter, ObjectLayer};
use luna_physics::math::{Affine3A, Quat, Vec3A, to_rvec3, to_vec3a};
use luna_physics::world::PhysicsWorld;
use luna_physics::shape::ShapeRef;
use luna_physics::state::StateRecorder;
use luna_physics::stream::StreamIn;
use luna_scene::Transform;
use serde_json::{Value, json};

use crate::args::Fields;
use crate::{LAYER_MOVING, Physics, PhysicsBody, ShapeDesc, Velocity, spawn_owned_shape};

/// `Character::kind` of a `CharacterVirtual`.
pub const CHARACTER_VIRTUAL: u32 = 0;
/// `Character::kind` of a rigid body character.
pub const CHARACTER_RIGID: u32 = 1;

component! {
    /// A character of `luna.physics`: `kind` is [`CHARACTER_VIRTUAL`] or [`CHARACTER_RIGID`],
    /// `shape` its shape entity (a child of the character's), `layer` the object layer it
    /// collides as. The
    /// entity's `Transform` follows the character; moving the `Transform` teleports it.
    /// Despawning the entity removes the character.
    pub struct Character {
        pub kind: u32,
        pub shape: Option<Entity>,
        pub layer: u32,
    }
}

component! {
    /// What the character should do: `velocity` is the desired horizontal velocity (m/s, the
    /// component along up is ignored), `jump` a jump speed (m/s) used up at the next step the
    /// character stands on the ground.
    pub struct CharacterInput {
        pub velocity: [f32; 3],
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
    /// The character after the last fixed step, written by the module. `ground_state` 0 on
    /// ground, 1 on steep ground, 2 touching something that does not support it, 3 in the air;
    /// `ground_entity` the entity it stands on (0 none); `contacts` its active contacts
    /// (virtual characters).
    pub struct CharacterState {
        pub ground_state: u32,
        pub ground_entity: u64,
        pub ground_normal: [f32; 3],
        pub ground_velocity: [f32; 3],
        pub velocity: [f32; 3],
        pub contacts: u32,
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

/// Creates a character from JSON (see `physics.character.create`) and spawns its entity.
pub fn create_character(world: &mut World, args: &Value) -> Result<Entity, String> {
    if world.resource::<Physics>().is_none() {
        return Err("luna.physics is not running".into());
    }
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
    let layer = f.u32("layer", LAYER_MOVING)?;
    let max_slope = f.f32_in("max_slope_angle", 50f32.to_radians(), 0.0, 1.57)?;
    let mass = f.f32_in(
        "mass",
        if kind == CHARACTER_RIGID { 80.0 } else { 70.0 },
        0.0,
        1.0e6,
    )?;
    let max_strength = f.f32_in("max_strength", 100.0, 0.0, 1.0e9)?;
    let friction = f.f32_in("friction", 0.2, 0.0, 10.0)?;
    let inner_body = f.bool("inner_body", true)?;
    let mut update = ExtendedUpdateSettings::default();
    if !f.bool("stick_to_floor", true)? {
        update.stick_to_floor_step_down = Vec3A::ZERO;
    }
    let step_up = f.f32_in("step_up", 0.4, 0.0, 10.0)?;
    update.walk_stairs_step_up = Vec3A::new(0.0, step_up, 0.0);
    f.get("entity");
    f.finish()?;
    let physics = world.resource::<Physics>().unwrap();
    let max_layer = physics.layers().count;
    if !physics
        .layers()
        .allows(layer, luna_physics::body::MotionType::Dynamic)
    {
        return Err(format!(
            "`layer` must be one of the {max_layer} object layers that allow moving bodies"
        ));
    }
    let shape = shape_desc.create()?;
    let e = world.spawn((
        Transform {
            translation: position.to_array(),
            rotation: rotation.to_array(),
            scale: [1.0; 3],
        },
        CharacterInput::default(),
        CharacterState {
            ground_state: 3,
            ground_entity: 0,
            ground_normal: [0.0; 3],
            ground_velocity: [0.0; 3],
            velocity: [0.0; 3],
            contacts: 0,
        },
    ));
    let shape_entity = spawn_owned_shape(world, &shape, e);
    world.insert(
        e,
        (Character {
            kind,
            shape: Some(shape_entity),
            layer,
        },),
    );
    let mut physics = world.remove_resource::<Physics>().unwrap();
    let w = &mut physics.world;
    let support = supporting_volume(&shape);
    let made = if kind == CHARACTER_VIRTUAL {
        let mut s = CharacterVirtualSettings::new(shape.clone());
        s.base.max_slope_angle = max_slope;
        s.base.supporting_volume = support;
        s.mass = mass;
        s.max_strength = max_strength;
        if inner_body {
            s.inner_body_shape = Some(shape);
            s.inner_body_layer = layer as ObjectLayer;
        }
        let c = CharacterVirtual::new(&s, to_rvec3(position), rotation, e.to_bits(), w);
        Kind::Virtual(Box::new(c))
    } else {
        let mut s = CharacterSettings::new(shape);
        s.base.max_slope_angle = max_slope;
        s.base.supporting_volume = support;
        s.layer = layer as ObjectLayer;
        s.mass = mass;
        s.friction = friction;
        let c = RigidCharacter::new(&s, to_rvec3(position), rotation, e.to_bits(), w);
        if !c.body_id().is_valid() {
            world.insert_resource(physics);
            world.despawn(e);
            return Err("the physics world is full".into());
        }
        c.add_to_physics_system(w, Activation::Activate);
        world.insert(
            e,
            (
                PhysicsBody {
                    id: c.body_id().to_bits(),
                },
                Velocity::default(),
            ),
        );
        Kind::Rigid(c)
    };
    physics.objects.characters.insert(
        e,
        CharacterObject {
            kind: made,
            layer: layer as ObjectLayer,
            input: CharacterInput::default(),
            update,
            written: position.to_array(),
        },
    );
    world.insert_resource(physics);
    Ok(e)
}

fn destroy(physics: &mut Physics, c: CharacterObject) {
    let body = match &c.kind {
        Kind::Virtual(v) => v.inner_body_id(),
        Kind::Rigid(r) => r.body_id(),
    };
    if body.is_valid() {
        crate::objects::destroy_bodies(physics, &[body]);
    }
}

pub(crate) fn sync_in(world: &mut World, physics: &mut Physics) {
    let gone: Vec<Entity> = physics
        .objects
        .characters
        .keys()
        .filter(|&&e| world.get::<Character>(e).is_none())
        .copied()
        .collect();
    for e in gone {
        let c = physics.objects.characters.remove(&e).unwrap();
        destroy(physics, c);
    }
    let w = &mut physics.world;
    for (&e, c) in &mut physics.objects.characters {
        if let Some(input) = world.get::<CharacterInput>(e) {
            c.input = *input;
        }
        let Some(t) = world.get::<Transform>(e) else {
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
        let jump = me.input.jump;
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
                        me.input.jump = 0.0;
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
                    me.input.jump = 0.0;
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

pub(crate) fn sync_out(world: &mut World, physics: &mut Physics) {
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
        if let Some(t) = world.get_mut::<Transform>(e) {
            t.translation = position.to_array();
            c.written = t.translation;
        }
        if world.get::<CharacterInput>(e).map(|i| i.jump) != Some(c.input.jump)
            && let Some(i) = world.get_mut::<CharacterInput>(e)
        {
            i.jump = c.input.jump;
        }
        if let Some(s) = world.get_mut::<CharacterState>(e) {
            *s = CharacterState {
                ground_state: GROUND_STATES.iter().position(|g| *g == state).unwrap() as u32,
                ground_entity,
                ground_normal: normal.to_array(),
                ground_velocity: ground_velocity.to_array(),
                velocity: velocity.to_array(),
                contacts,
            };
        }
    }
}

/// Appends every character's state, in entity order, after the world state.
pub(crate) fn save_states(physics: &Physics, recorder: &mut StateRecorder) {
    for c in physics.objects.characters.values() {
        match &c.kind {
            Kind::Virtual(v) => v.save_state(recorder),
            Kind::Rigid(r) => r.save_state(recorder),
        }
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
    }
    !recorder.is_failed()
}

/// Sets a character's input (see `CharacterInput`).
pub fn move_character(
    world: &mut World,
    entity: Entity,
    velocity: [f32; 3],
    jump: f32,
) -> Result<(), String> {
    let input = world
        .get_mut::<CharacterInput>(entity)
        .ok_or_else(|| format!("entity {} is not a character", entity.to_bits()))?;
    *input = CharacterInput { velocity, jump };
    Ok(())
}

/// What `physics.character.get` reports.
pub fn character_info(world: &World, entity: Entity) -> Result<Value, String> {
    let physics = world
        .resource::<Physics>()
        .ok_or("luna.physics is not running")?;
    let c = physics
        .objects
        .characters
        .get(&entity)
        .ok_or_else(|| format!("entity {} is not a character", entity.to_bits()))?;
    let s = world.get::<CharacterState>(entity).unwrap();
    let t = world.get::<Transform>(entity).unwrap();
    let ch = world.get::<Character>(entity).unwrap();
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
