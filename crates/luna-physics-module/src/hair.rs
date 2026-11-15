//! The `luna.physics_hair` module: grooms of GPU simulated strands (`luna-physics-hair`),
//! rooted on a sphere around an entity they follow and colliding with the bodies of
//! `luna.physics`. Each fixed step turns into data: the groom's buffers are `GpuBuffer`
//! entities, each update's uploads their data blobs and its dispatches `simulate` render passes
//! of the hair kernels, which the renderer runs before it draws the frame. The renderer draws
//! the strands from the render positions buffer through a `StrandSet` entity. Nothing comes
//! back from the GPU unless debug drawing (the whole state) or `physics_hair.get` (the render
//! positions, for a while) asks for it, through `GpuReadback` entities, frames later. Saving
//! the running state reads the buffers back and waits (native only); disabling the module keeps
//! the buffers, so enabling it continues.

use std::collections::BTreeMap;
use std::sync::Arc;

use glam::Mat4;
use luna_app::{Module, ModuleContext, ModuleError, ModuleManifest};
use luna_ecs::{
    BlobId, CORE, Entity, FixedTime, QueryState, Registry, Stage, SystemDesc, component,
};
use luna_physics::debug::DebugRenderer;
use luna_physics::math::{Quat, Vec3, to_rvec3, unit_sphere};
use luna_physics::shape::{ConvexHullShapeSettings, ShapeSettings};
use luna_physics_hair::{
    Gradient, Hair, HairBuffer, HairDrawSettings, HairSettings, HairStep, Kernel, Material,
    SStrand, SVertex, buffer_size,
};
use luna_platform::log;
use luna_renderer::{
    BINDINGS_BLOB, DATA_BLOB, GpuBuffer, GpuReadback, READBACK_BLOB, RENDERER, RenderPass, Slot,
    StrandSet, gpu_backend, read_gpu_buffer, spawn_shader,
};
use luna_rhi::BackendKind;
use luna_scene::Transform;
use serde_json::{Value, json};

use crate::args::Fields;
use crate::{LAYER_MOVING, MotionType, PHYSICS, RigidBody};

/// Linear color and width (meters) the renderer draws strands with.
const HAIR_COLOR: [f32; 3] = [0.16, 0.08, 0.035];
const HAIR_WIDTH: f32 = 0.003;

/// The module name.
pub const PHYSICS_HAIR: &str = "luna.physics_hair";
/// Label (and name) of the groom simulation system in the `Fixed` stage.
pub const STEP: &str = "luna.physics_hair.step";
/// Name of the system that turns the frame's steps into render passes, in `PostUpdate`.
pub const PASSES: &str = "luna.physics_hair.passes";

component! {
    /// A groom on its entity: `strands` strands of `segments` rods, `length` long, rooted on the
    /// upper part of a sphere of `radius` around the entity's origin and growing outward. The
    /// hair follows the entity's `Transform`; removing the component removes the hair.
    pub struct PhysicsHair {
        pub strands: u32,
        pub segments: u32,
        pub length: f32,
        pub radius: f32,
    }
}

/// How many frames a groom's render positions keep coming back after `physics_hair.get`.
const READ_FOR: u64 = 120;

/// Fixed steps that wait for the next frame's passes at most; a groom skips steps beyond them.
// shortcut: a frame of more steps (`physics.step` with many steps) leaves the hair behind;
// accumulate the time into the last step if that matters.
const MAX_QUEUED: usize = 16;

/// One groom: the hair's state on the CPU, its GPU data entities and its passes.
pub(crate) struct Groom {
    spec: PhysicsHair,
    hair: Hair,
    frames: u64,
    /// Steps not yet turned into passes.
    queue: Vec<HairStep>,
    /// `GpuBuffer` entities by step of the frame (0 for buffers every step shares) and buffer.
    buffers: BTreeMap<(u32, HairBuffer), Entity>,
    /// `RenderPass` entities in order; those past this frame's dispatches dispatch nothing.
    passes: Vec<Entity>,
    /// The `StrandSet` entity the renderer draws the groom by.
    strands: Option<Entity>,
    /// The `GpuBuffer` entity holding per render segment its first vertex.
    segments: Entity,
    /// `GpuReadback` entities by buffer.
    readbacks: BTreeMap<HairBuffer, Entity>,
    /// The frame `physics_hair.get` last asked for positions.
    asked: Option<u64>,
    /// The hair's whole state came back for debug drawing.
    drawable: bool,
    /// A saved state to continue from at the next step.
    restore: Option<Arc<SavedGroom>>,
}

impl Groom {
    /// The `GpuBuffer` entity of `b` for step `k` of the frame, spawned zeroed when missing and
    /// grown to hold `len` bytes.
    fn buffer(&mut self, registry: &mut Registry, k: u32, b: HairBuffer, len: u64) -> Entity {
        let k = if b.per_step() { k } else { 0 };
        let size = self.hair.buffer_size(b).max(buffer_size(len)) as u32;
        let usage = if b.is_uniform() {
            GpuBuffer::UNIFORM
        } else {
            GpuBuffer::STORAGE
        };
        let e = *self
            .buffers
            .entry((k, b))
            .or_insert_with(|| registry.spawn((GpuBuffer { size, usage },)));
        // Read first: a write makes the renderer upload the data blob again.
        if registry.get::<GpuBuffer>(e).is_some_and(|g| g.size < size) {
            registry.insert(e, (GpuBuffer { size, usage },));
        }
        e
    }

    /// Despawns every entity of the groom.
    fn despawn(self, registry: &mut Registry) {
        let entities = self
            .buffers
            .into_values()
            .chain(self.passes)
            .chain(self.strands)
            .chain(self.readbacks.into_values())
            .chain([self.segments]);
        for e in entities {
            registry.despawn(e);
        }
    }
}

/// Sets blob `id` of `e` to `data` unless it holds that already.
fn set_blob(registry: &mut Registry, e: Entity, id: BlobId, data: &[u8]) {
    if registry.blob(e, id) != Some(data) {
        registry.set_blob(e, id, data.to_vec());
    }
}

/// A groom's saved running state.
pub struct SavedGroom {
    spec: PhysicsHair,
    frames: u64,
    state: Vec<u8>,
}

/// Grooms of `luna.physics_hair` while it is disabled, by entity: their GPU data entities stay,
/// so enabling the module continues them.
pub struct PhysicsHairSnapshot {
    grooms: BTreeMap<Entity, Groom>,
    restoring: BTreeMap<Entity, Arc<SavedGroom>>,
}

/// The blob of a named physics state (a `PhysicsSavedState` entity) holding the hair states
/// saved with it, as [`save_hair_bytes`] gives them.
pub const HAIR_STATE_BLOB: &str = "luna-physics-module::hair_state";

/// The hair module's cache while `luna.physics_hair` is enabled ([`hairs_of`]).
#[derive(Default)]
pub struct PhysicsHairs {
    /// The shader entity of each kernel.
    shaders: Vec<Entity>,
    grooms: BTreeMap<Entity, Groom>,
    /// Saved states for grooms not created yet.
    restoring: BTreeMap<Entity, Arc<SavedGroom>>,
    /// Why nothing is simulated, when nothing is.
    error: Option<String>,
    /// Frames the passes system ran.
    frame: u64,
}

impl PhysicsHairs {
    /// Draws every groom whose state was read back for debug drawing: its simulated rods and
    /// render strands, and with `grid` its grid's density and velocity.
    pub(crate) fn draw(&self, r: &mut dyn DebugRenderer, grid: bool) {
        let settings = HairDrawSettings {
            draw_render_strands: true,
            draw_grid_density: grid,
            draw_grid_velocity: grid,
            draw_initial_gravity: false,
            ..HairDrawSettings::default()
        };
        for g in self.grooms.values().filter(|g| g.drawable) {
            g.hair.draw(&settings, r);
        }
    }
}

/// The strands of a groom: Fibonacci points on the sphere above 20% below its equator, each
/// strand straight outward, its root fixed.
pub fn groom_settings(spec: &PhysicsHair) -> HairSettings {
    let (mut vertices, mut strands) = (Vec::new(), Vec::new());
    let n = spec.strands.max(1);
    let segments = spec.segments.max(1);
    for i in 0..n {
        let y = 1.0 - 1.2 * (i as f32 + 0.5) / n as f32;
        let r = (1.0 - y * y).max(0.0).sqrt();
        let phi = i as f32 * 2.399_963;
        let normal = Vec3::new(r * phi.cos(), y, r * phi.sin());
        let start = vertices.len() as u32;
        for k in 0..=segments {
            let p = normal * (spec.radius + spec.length * k as f32 / segments as f32);
            vertices.push(SVertex::new(p, if k == 0 { 0.0 } else { 1.0 }));
        }
        strands.push(SStrand::new(start, start + segments + 1, 0));
    }
    let material = Material {
        simulation_strands_fraction: 1.0,
        global_pose: Gradient::constant(0.0),
        gravity_factor: Gradient::constant(1.0),
        bend_compliance: 1.0e-4,
        ..Material::default()
    };
    let mut settings = HairSettings {
        materials: vec![material],
        // Hanging strands reach below the outward pose's bounds.
        simulation_bounds_padding: Vec3::splat(spec.length + 0.1),
        ..HairSettings::default()
    };
    settings.init_render_and_simulation_strands(&vertices, &strands);
    settings.init();
    settings
}

/// Spawns a kinematic sphere head (a convex hull, which hair collides with) at `position`
/// with a groom on it.
pub fn spawn_head(
    registry: &mut Registry,
    position: [f32; 3],
    spec: PhysicsHair,
) -> Result<Entity, String> {
    let hull =
        ConvexHullShapeSettings::new(unit_sphere().iter().map(|&v| v * spec.radius).collect())
            .create()
            .map_err(|e| e.0)?;
    if crate::physics_of(registry).is_none() {
        return Err("luna.physics is not running".into());
    }
    let head = registry.spawn((Transform::from_translation(position), spec));
    let shape = crate::spawn_owned_shape(registry, &hull, head);
    registry.insert(head, (RigidBody::new(shape, MotionType::Kinematic),));
    Ok(head)
}

fn spec_from(args: &Value) -> Result<PhysicsHair, String> {
    let f = Fields::new(Some(args), "")?;
    let spec = PhysicsHair {
        strands: f.u32("strands", 64)?,
        segments: f.u32("segments", 12)?,
        length: f.f32("length", 0.3)?,
        radius: f.f32("radius", 0.12)?,
    };
    f.finish()?;
    if !(1..=4096).contains(&spec.strands) || !(1..=64).contains(&spec.segments) {
        return Err("`strands` must be 1..=4096 and `segments` 1..=64".into());
    }
    if !(spec.length > 0.0 && spec.radius > 0.0) {
        return Err("`length` and `radius` must be positive".into());
    }
    Ok(spec)
}

/// A groom from JSON (`strands`, `segments`, `length`, `radius`) on `entity`, or on a new
/// sphere head at `position`.
pub fn create_hair(registry: &mut Registry, args: &Value) -> Result<Entity, String> {
    let mut rest = args.clone();
    let obj = rest.as_object_mut().ok_or("arguments must be an object")?;
    let entity = obj.remove("entity");
    let position = obj.remove("position");
    let spec = spec_from(&rest)?;
    match entity {
        Some(e) => {
            let e = e
                .as_u64()
                .and_then(Entity::from_bits)
                .filter(|&e| registry.get::<Transform>(e).is_some())
                .ok_or("`entity` must be an entity with a Transform")?;
            registry.insert(e, (spec,));
            Ok(e)
        }
        None => {
            let p = match position {
                None => [0.0, 1.5, 0.0],
                Some(v) => crate::args::floats::<3>(&v).ok_or("`position` must be [x, y, z]")?,
            };
            spawn_head(registry, p, spec)
        }
    }
}

fn transform_of(registry: &Registry, e: Entity) -> (Vec3, Quat) {
    let t = registry
        .get::<Transform>(e)
        .copied()
        .unwrap_or(Transform::IDENTITY);
    (
        Vec3::from_array(t.translation),
        Quat::from_array(t.rotation).normalize(),
    )
}

/// `physics_hair.get`: counts, whether it runs, and where its strands are. Asks for the
/// groom's render positions, which come back from the GPU frames later; until then and while
/// they keep coming, it reports the latest that arrived.
pub fn hair_info(registry: &mut Registry, e: Entity, positions: bool) -> Result<Value, String> {
    let spec = registry
        .get::<PhysicsHair>(e)
        .copied()
        .ok_or_else(|| format!("entity {} has no hair", e.to_bits()))?;
    let readback = registry.register_blob(READBACK_BLOB);
    let mut hairs = hairs_of_mut(registry).ok_or("luna.physics_hair is not running")?;
    let mut out = json!({
        "entity": e.to_bits(),
        "strands": spec.strands,
        "vertices": spec.strands * (spec.segments + 1),
        "simulated": false,
        "frames": 0,
    });
    let frame = hairs.frame;
    let Some(g) = hairs.grooms.get_mut(&e) else {
        out["reason"] = json!(
            hairs
                .error
                .clone()
                .unwrap_or_else(|| "starts next frame".into())
        );
        return Ok(out);
    };
    g.asked = Some(frame);
    out["simulated"] = json!(true);
    out["frames"] = json!(g.frames);
    let settings = g.hair.settings().clone();
    let at = g.hair.world_transform();
    let read = g.readbacks.get(&HairBuffer::RenderPositions).copied();
    let n = settings.render_vertices.len();
    let tips = settings
        .render_strands
        .iter()
        .map(|s| s.end_vtx as usize - 1);
    let world_positions: Vec<Vec3> =
        vec3s(read.and_then(|r| registry.blob(r, readback)).unwrap_or(&[]))
            .into_iter()
            .map(|p| at.transform_point3(p))
            .collect();
    if world_positions.len() != n {
        return Ok(out);
    }
    let (lo, hi) = world_positions.iter().fold(
        (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)),
        |(lo, hi), &p| (lo.min(p), hi.max(p)),
    );
    out["bounds_min"] = json!(lo.to_array());
    out["bounds_max"] = json!(hi.to_array());
    let lowest = tips.map(|t| world_positions[t].y);
    out["lowest_tip"] = json!(lowest.fold(f32::MAX, f32::min));
    if positions {
        let all: Vec<[f32; 3]> = world_positions.iter().map(|p| p.to_array()).collect();
        out["positions"] = json!(all);
    }
    Ok(out)
}

/// A new groom: its hair and the GPU data entities that start with data, and the entities the
/// renderer draws its strands by.
fn new_groom(registry: &mut Registry, spec: PhysicsHair, at: (Vec3, Quat)) -> Groom {
    let settings = Arc::new(groom_settings(&spec));
    let hair = Hair::new(settings, to_rvec3(at.0.into()), at.1, LAYER_MOVING as _);
    let first: Vec<u8> = hair
        .settings()
        .render_strands
        .iter()
        .flat_map(|s| s.start_vtx..s.end_vtx.saturating_sub(1))
        .flat_map(|v| v.to_le_bytes())
        .collect();
    let data = registry.register_blob(DATA_BLOB);
    let segments = registry.spawn((GpuBuffer {
        size: first.len() as u32,
        usage: GpuBuffer::STORAGE,
    },));
    registry.set_blob(segments, data, first);
    let mut g = Groom {
        spec,
        hair,
        frames: 0,
        queue: Vec::new(),
        buffers: BTreeMap::new(),
        passes: Vec::new(),
        strands: None,
        segments,
        readbacks: BTreeMap::new(),
        asked: None,
        drawable: false,
        restore: None,
    };
    for (b, bytes) in g.hair.initial_data() {
        let e = g.buffer(registry, 0, b, bytes.len() as u64);
        registry.set_blob(e, data, bytes);
    }
    g
}

/// The groom's running state as saved: what its buffers hold after the frames rendered so far.
/// Native only (blocking readback).
fn groom_state(registry: &Registry, g: &Groom) -> Result<Vec<u8>, String> {
    if !g.queue.is_empty() {
        return Err("the hair has steps waiting for the next frame".into());
    }
    let mut parts = Vec::new();
    for part in g.hair.state_buffers(false) {
        let Some((b, size)) = part else {
            parts.push(Vec::new());
            continue;
        };
        let e = g.buffers.get(&(0, b)).ok_or("a hair buffer is missing")?;
        let mut bytes = read_gpu_buffer(registry, *e)?;
        bytes.truncate(size as usize);
        parts.push(bytes);
    }
    Ok(Hair::state_bytes(
        g.hair.state_header(),
        parts.iter().map(Vec::as_slice),
    ))
}

/// The running simulation state of `entity`'s groom as bytes (what saving it stores), read back
/// from the GPU and waited for; native only.
pub fn hair_state(registry: &mut Registry, entity: Entity) -> Result<Vec<u8>, String> {
    let hairs = hairs_of(registry).ok_or("luna.physics_hair is not running")?;
    let g = hairs
        .grooms
        .get(&entity)
        .ok_or_else(|| format!("entity {} has no simulated hair", entity.to_bits()))?;
    groom_state(registry, g)
}

/// Every groom's saved state: its running state, or the state it waits to continue from.
fn save_all(registry: &Registry) -> Result<Vec<(Entity, Arc<SavedGroom>)>, String> {
    let Some(hairs) = hairs_of(registry) else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    for (&e, g) in &hairs.grooms {
        let saved = match &g.restore {
            Some(s) => s.clone(),
            None => Arc::new(SavedGroom {
                spec: g.spec,
                frames: g.frames,
                state: groom_state(registry, g)?,
            }),
        };
        out.push((e, saved));
    }
    Ok(out)
}

/// `physics.state.save`: saves every groom's state into the named state `slot` (states saved
/// without the module running hold no hair). Native only: elsewhere the state holds no hair.
pub(crate) fn save_states(registry: &mut Registry, slot: Entity) {
    let blob = registry.register_blob(HAIR_STATE_BLOB);
    match save_hair_bytes(registry) {
        Ok(bytes) => {
            registry.set_blob(slot, blob, bytes);
        }
        Err(e) => {
            log::warn!("the hair state is not saved: {e}");
            registry.remove_blob(slot, blob);
        }
    }
}

/// `physics.state.restore`: grooms saved in the named state `slot` continue from their saved
/// state at their next step; others keep running.
pub(crate) fn restore_states(registry: &mut Registry, slot: Entity) {
    let Some(bytes) = registry
        .blob_id(HAIR_STATE_BLOB)
        .and_then(|b| registry.blob(slot, b))
        .map(<[u8]>::to_vec)
    else {
        return;
    };
    if let Err(e) = restore_hair_bytes(registry, &bytes) {
        log::warn!("the hair state is not restored: {e}");
    }
}

/// Every groom's running state as bytes for [`restore_hair_bytes`]: what `physics.state.save`
/// keeps under a name, read back from the GPU and waited for (native only). Empty of grooms
/// while `luna.physics_hair` is not running.
pub fn save_hair_bytes(registry: &mut Registry) -> Result<Vec<u8>, String> {
    let grooms = save_all(registry)?;
    let mut out = (grooms.len() as u32).to_le_bytes().to_vec();
    for (e, s) in grooms {
        let p = s.spec;
        out.extend(e.to_bits().to_le_bytes());
        for word in [
            p.strands,
            p.segments,
            p.length.to_bits(),
            p.radius.to_bits(),
        ] {
            out.extend(word.to_le_bytes());
        }
        out.extend(s.frames.to_le_bytes());
        out.extend((s.state.len() as u64).to_le_bytes());
        out.extend(&s.state);
    }
    Ok(out)
}

/// Hands each groom in `bytes` (from [`save_hair_bytes`]) its saved state, like
/// `physics.state.restore`: the groom of the same entity and `PhysicsHair` continues from it,
/// a groom that no longer exists does once its entity has the same hair again, others keep
/// running. Fails, changing nothing, on cut off or trailing bytes.
pub fn restore_hair_bytes(registry: &mut Registry, bytes: &[u8]) -> Result<(), String> {
    let cut = || "the hair state is cut off".to_string();
    let mut rest = bytes;
    let mut take = |n: usize| -> Result<&[u8], String> {
        let (head, tail) = rest.split_at_checked(n).ok_or_else(cut)?;
        rest = tail;
        Ok(head)
    };
    let u32_at = |b: &[u8]| u32::from_le_bytes(b.try_into().unwrap());
    let u64_at = |b: &[u8]| u64::from_le_bytes(b.try_into().unwrap());
    let count = u32_at(take(4)?);
    let mut saved = BTreeMap::new();
    for _ in 0..count {
        let e = Entity::from_bits(u64_at(take(8)?)).ok_or("the hair state names no entity")?;
        let w: Vec<u32> = (0..4)
            .map(|_| take(4).map(u32_at))
            .collect::<Result<_, _>>()?;
        let spec = PhysicsHair {
            strands: w[0],
            segments: w[1],
            length: f32::from_bits(w[2]),
            radius: f32::from_bits(w[3]),
        };
        let frames = u64_at(take(8)?);
        let len = usize::try_from(u64_at(take(8)?)).map_err(|_| cut())?;
        let state = take(len)?.to_vec();
        saved.insert(
            e,
            Arc::new(SavedGroom {
                spec,
                frames,
                state,
            }),
        );
    }
    if !rest.is_empty() {
        return Err("the hair state has trailing bytes".into());
    }
    restore_saved(registry, saved);
    Ok(())
}

fn restore_saved(registry: &mut Registry, saved: BTreeMap<Entity, Arc<SavedGroom>>) {
    let Some(mut hairs) = hairs_of_mut(registry) else {
        return;
    };
    for (e, s) in saved {
        match hairs.grooms.get_mut(&e) {
            Some(g) if g.spec == s.spec => g.restore = Some(s),
            _ => {
                hairs.restoring.insert(e, s);
            }
        }
    }
}

/// Steps every groom once per fixed step after physics' sync-out: its next update as buffer
/// data and dispatches, turned into render passes by [`passes`] before the frame renders.
fn update(registry: &mut Registry, hair_entities: &mut QueryState<(Entity, &PhysicsHair)>) {
    let Some(mut hairs) = take_hairs(registry) else {
        return;
    };
    step(registry, hair_entities, &mut hairs);
    put_hairs(registry, hairs);
}

fn step(
    registry: &mut Registry,
    hair_entities: &mut QueryState<(Entity, &PhysicsHair)>,
    hairs: &mut PhysicsHairs,
) {
    match gpu_backend(registry) {
        None => {
            hairs.error = Some("waiting for luna.renderer's GPU device".into());
            return;
        }
        Some(BackendKind::Null) => {
            hairs.error = Some("the renderer has no GPU (null backend)".into());
            return;
        }
        Some(_) => {}
    }
    if crate::physics_of(registry).is_none() {
        hairs.error = Some("luna.physics is not running".into());
        return;
    }
    let mut wanted = Vec::new();
    hair_entities.for_each(registry, |(e, h)| wanted.push((e, *h)));
    let gone: Vec<Entity> = hairs
        .grooms
        .iter()
        .filter(|(e, g)| !wanted.iter().any(|(w, s)| w == *e && *s == g.spec))
        .map(|(e, _)| *e)
        .collect();
    for e in gone {
        hairs.grooms.remove(&e).unwrap().despawn(registry);
    }
    let data = registry.register_blob(DATA_BLOB);
    for (e, spec) in wanted {
        if hairs.grooms.contains_key(&e) {
            continue;
        }
        let mut g = new_groom(registry, spec, transform_of(registry, e));
        g.restore = hairs.restoring.remove(&e).filter(|s| s.spec == spec);
        hairs.grooms.insert(e, g);
    }
    let dt = registry
        .find_singleton(CORE)
        .and_then(|c| registry.get::<FixedTime>(c))
        .map_or(FixedTime::default().dt, |f| f.dt) as f32;
    let physics = crate::take_physics(registry).unwrap();
    hairs.error = None;
    for (&e, g) in &mut hairs.grooms {
        if let Some(saved) = g.restore.take() {
            match g.hair.restore_state_data(&saved.state) {
                Ok(writes) => {
                    // The restored state replaces what steps not yet run would have done.
                    g.queue.clear();
                    for (b, bytes) in writes {
                        let at = g.buffer(registry, 0, b, bytes.len() as u64);
                        registry.set_blob(at, data, bytes);
                    }
                    g.frames = saved.frames;
                    g.drawable = false;
                }
                Err(err) => hairs.error = Some(format!("restoring hair failed: {err}")),
            }
        }
        if g.queue.len() >= MAX_QUEUED {
            continue;
        }
        let (position, rotation) = transform_of(registry, e);
        g.hair.set_position(to_rvec3(position.into()));
        g.hair.set_rotation(rotation);
        let step = if g.frames == 0 { 0.0 } else { dt };
        let s = g.hair.step(step, &Mat4::IDENTITY, None, &physics.world);
        g.queue.push(s);
        g.frames += 1;
        let at = Mat4::from(g.hair.world_transform()).to_cols_array();
        let strands = *g.strands.get_or_insert_with(|| registry.spawn_empty());
        let positions = g.buffer(registry, 0, HairBuffer::RenderPositions, 0);
        registry.insert(
            strands,
            (StrandSet {
                positions: Some(positions),
                segments: Some(g.segments),
                world_from_local: at,
                color: HAIR_COLOR,
                width: HAIR_WIDTH,
            },),
        );
    }
    crate::put_physics(registry, physics);
}

/// Once per frame before it renders: turns the steps of every groom into `simulate` passes
/// (one per dispatch, in order) and keeps the read backs debug drawing and `physics_hair.get`
/// asked for.
fn passes(registry: &mut Registry) {
    let Some(mut hairs) = take_hairs(registry) else {
        return;
    };
    hairs.frame += 1;
    if hairs.shaders.is_empty() && !hairs.grooms.is_empty() {
        hairs.shaders = Kernel::ALL
            .iter()
            .map(|k| spawn_shader(registry, &k.source()))
            .collect();
    }
    let debug = (registry.find_singleton(crate::PHYSICS))
        .and_then(|p| registry.get::<crate::PhysicsDebugSettings>(p).copied())
        .filter(|s| s.enabled && s.hair);
    let blobs = [DATA_BLOB, BINDINGS_BLOB, READBACK_BLOB].map(|b| registry.register_blob(b));
    let simulate = Slot::Simulate.symbol(registry);
    for g in hairs.grooms.values_mut() {
        let mut n = 0;
        for (k, step) in std::mem::take(&mut g.queue).into_iter().enumerate() {
            let k = k as u32;
            for (b, bytes) in &step.uploads {
                let e = g.buffer(registry, k, *b, bytes.len() as u64);
                set_blob(registry, e, blobs[0], bytes);
            }
            for d in &step.dispatches {
                let bindings: Vec<u8> = d
                    .bindings
                    .iter()
                    .flat_map(|&b| g.buffer(registry, k, b, 0).to_bits().to_le_bytes())
                    .collect();
                if g.passes.len() == n {
                    g.passes.push(registry.spawn_empty());
                }
                let pass = RenderPass {
                    shader: Some(hairs.shaders[d.kernel as usize]),
                    slot: simulate,
                    order: n as i32,
                    groups: [d.groups, 1, 1],
                    ..RenderPass::default()
                };
                write_pass(registry, g.passes[n], pass);
                set_blob(registry, g.passes[n], blobs[1], &bindings);
                n += 1;
            }
        }
        for &idle in &g.passes[n..] {
            if let Some(&p) = registry.get::<RenderPass>(idle) {
                write_pass(
                    registry,
                    idle,
                    RenderPass {
                        groups: [0; 3],
                        ..p
                    },
                );
            }
        }

        // Read backs
        let asked = g.asked.is_some_and(|a| hairs.frame - a <= READ_FOR);
        let wanted: Vec<(HairBuffer, u64)> = match debug {
            Some(s) => g
                .hair
                .state_buffers(s.hair_grid)
                .into_iter()
                .flatten()
                .collect(),
            // The render positions
            None if asked => g.hair.state_buffers(false)[3].into_iter().collect(),
            None => vec![],
        };
        for &(b, size) in &wanted {
            let read = GpuReadback {
                source: Some(g.buffer(registry, 0, b, 0)),
                offset: 0,
                size: size as u32,
            };
            let e = *g
                .readbacks
                .entry(b)
                .or_insert_with(|| registry.spawn((read,)));
            if registry.get::<GpuReadback>(e) != Some(&read) {
                registry.insert(e, (read,));
            }
        }
        g.readbacks.retain(|b, e| {
            let keep = wanted.iter().any(|(w, _)| w == b);
            if !keep {
                registry.despawn(*e);
            }
            keep
        });
        g.drawable = false;
        if let Some(s) = debug {
            let parts: Vec<&[u8]> = g
                .hair
                .state_buffers(s.hair_grid)
                .into_iter()
                .map(|part| {
                    part.and_then(|(b, _)| registry.blob(g.readbacks[&b], blobs[2]))
                        .unwrap_or(&[])
                })
                .collect();
            let state = Hair::state_bytes(g.hair.state_header(), parts);
            g.drawable = g.hair.set_read_back(&state).is_ok();
        }
    }
    put_hairs(registry, hairs);
}

/// Writes `pass` on `e` unless it holds that already.
fn write_pass(registry: &mut Registry, e: Entity, pass: RenderPass) {
    if registry.get::<RenderPass>(e) != Some(&pass) {
        registry.insert(e, (pass,));
    }
}

/// Packed little endian `f32` xyz triples.
fn vec3s(b: &[u8]) -> Vec<Vec3> {
    b.as_chunks::<12>()
        .0
        .iter()
        .map(|c| {
            let f = |i: usize| f32::from_le_bytes(c[i..i + 4].try_into().unwrap());
            Vec3::new(f(0), f(4), f(8))
        })
        .collect()
}

/// The `luna.physics_hair` static module. Needs `luna.physics` and `luna.renderer`; without a
/// GPU device (the null backend) grooms exist but are not simulated.
#[derive(Default)]
pub struct PhysicsHairModule {
    hairs: luna_app::SlotOwner<PhysicsHairs>,
    /// The grooms kept while the module is disabled.
    snapshot: Option<PhysicsHairSnapshot>,
}

crate::slot!(HAIRS: PhysicsHairs, pub hairs_of, hairs_of_mut, take_hairs, put_hairs);

#[cfg(feature = "module")]
impl Module for PhysicsHairModule {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new(PHYSICS_HAIR, env!("CARGO_PKG_VERSION"))
            .docs_dir("crates/luna-physics-module/docs/hair")
            .requires(PHYSICS, "*")
            .requires(RENDERER, "*")
            .provides_label(STEP)
    }

    fn docs(&self) -> Vec<luna_app::DocFile> {
        let mut files = luna_app::doc_files!("crates/luna-physics-module/docs/hair");
        files.push((
            "crates/luna-physics-module/docs/hair/hair.luna",
            include_str!("../docs/hair/hair.luna"),
        ));
        files
    }

    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        let registry = ctx.registry();
        registry.register::<PhysicsHair>();
        let snapshot = self.snapshot.take();
        HAIRS.set(registry, &self.hairs);
        let (grooms, restoring) =
            snapshot.map_or_else(Default::default, |s| (s.grooms, s.restoring));
        put_hairs(
            registry,
            PhysicsHairs {
                grooms,
                restoring,
                ..PhysicsHairs::default()
            },
        );
        let desc = SystemDesc {
            exclusive: true,
            labels: vec![STEP.into()],
            after: vec!["luna.physics.sync_out".into()],
            ..SystemDesc::new(STEP, Stage::Fixed)
        };
        ctx.system(desc, update)?;
        ctx.add_system(Stage::PostUpdate, PASSES, passes);
        crate::hair_caps::register(ctx)
    }

    /// Keeps every groom's GPU data for the next enable; its passes, read backs and strands go.
    fn unload(&mut self, registry: &mut Registry) {
        let Some(hairs) = take_hairs(registry) else {
            return;
        };
        let mut grooms = hairs.grooms;
        for g in grooms.values_mut() {
            let entities = std::mem::take(&mut g.passes)
                .into_iter()
                .chain(g.strands.take())
                .chain(std::mem::take(&mut g.readbacks).into_values());
            for e in entities {
                registry.despawn(e);
            }
            g.drawable = false;
        }
        for e in hairs.shaders {
            registry.despawn(e);
        }
        self.snapshot = Some(PhysicsHairSnapshot {
            grooms,
            restoring: hairs.restoring,
        });
    }
}
