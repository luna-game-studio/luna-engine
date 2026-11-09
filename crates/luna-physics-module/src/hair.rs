//! The `luna.physics_hair` module: grooms of GPU simulated strands (`luna-physics-hair`) on the
//! renderer's device, rooted on a sphere around an entity they follow and colliding with the
//! convex hull bodies of `luna.physics`. The renderer draws the strands straight from the GPU
//! buffer the simulation writes: each groom has a `StrandSet` entity naming that buffer (shared
//! with the renderer under the set's own entity) and a `GpuBuffer` entity of its segments.
//! Strand positions also come back to the CPU
//! asynchronously (one or more frames late), for inspection and debug drawing. The running
//! state is saved when the module is disabled and by `physics.save_state`; it comes back from
//! the GPU asynchronously, and a groom waits (unsimulated) until it arrived.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use glam::Mat4;
use luna_app::{Module, ModuleContext, ModuleError, ModuleManifest};
use luna_ecs::{CORE, Entity, FixedTime, QueryState, Stage, SystemDesc, World, component};
use luna_physics::debug::DebugRenderer;
use luna_physics::math::{Quat, Vec3, to_rvec3, unit_sphere};
use luna_physics::shape::{ConvexHullShapeSettings, ShapeSettings};
use luna_physics_hair::{
    Gradient, Hair, HairDrawSettings, HairSettings, HairShaders, HairStateRead, Material, SStrand,
    SVertex,
};
use luna_renderer::{DATA_BLOB, GpuBuffer, RENDERER, Renderer, RendererHandle, StrandSet};
use luna_rhi::{BackendKind, BufferHandle, Device, PendingRead};
use luna_scene::Transform;
use serde_json::{Value, json};

use crate::args::Fields;
use crate::{LAYER_MOVING, MotionType, PHYSICS, Physics, PhysicsDebugDraw, RigidBody};

/// Linear color and width (meters) the renderer draws strands with.
const HAIR_COLOR: [f32; 3] = [0.16, 0.08, 0.035];
const HAIR_WIDTH: f32 = 0.003;

/// The module name.
pub const PHYSICS_HAIR: &str = "luna.physics_hair";
/// Label (and name) of the groom simulation system in the `Fixed` stage.
pub const STEP: &str = "luna.physics_hair.step";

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

/// A read back in flight, with the hair's transform when it was made.
enum Read {
    /// The render positions only.
    Render(PendingRead, Mat4),
    /// The whole state, for debug drawing.
    State(HairStateRead, Mat4),
}

/// One groom on the GPU.
struct Groom {
    spec: PhysicsHair,
    hair: Hair,
    read: Option<Read>,
    /// The latest render vertex positions read back, hair space.
    positions: Vec<Vec3>,
    /// The transform `positions` were simulated at.
    at: Mat4,
    /// The hair's whole state was read back since debug drawing began.
    drawable: bool,
    frames: u64,
    /// A saved state to continue from; the groom is not simulated until its bytes arrived.
    restore: Option<Arc<SavedGroom>>,
    /// The `StrandSet` entity the renderer draws the groom by; its render positions are shared
    /// under it.
    strands: Entity,
    /// The `GpuBuffer` entity holding per render segment its first vertex.
    segments: Entity,
}

/// A groom's state from the GPU: on its way, or arrived (or failed).
enum Saved {
    Reading(HairStateRead),
    Done(Result<Vec<u8>, String>),
}

/// A groom's running state, saved when the module is disabled or by `physics.save_state`.
pub struct SavedGroom {
    spec: PhysicsHair,
    frames: u64,
    state: Mutex<Saved>,
}

impl SavedGroom {
    fn new(g: &Groom, device: &mut Device) -> Result<Arc<Self>, String> {
        let read = g
            .hair
            .read_state_async(device, false)
            .map_err(|e| e.to_string())?;
        Ok(Arc::new(SavedGroom {
            spec: g.spec,
            frames: g.frames,
            state: Mutex::new(Saved::Reading(read)),
        }))
    }

    /// The state's bytes once they arrived: natively it waits for the GPU, on wasm32 it is
    /// `None` until a browser task delivered them.
    fn bytes(&self, device: &mut Device) -> Option<Result<Vec<u8>, String>> {
        let mut state = self.state.lock().unwrap();
        if let Saved::Reading(read) = &mut *state {
            device.poll();
            let mut got = read.poll();
            if got.is_none() && cfg!(not(target_arch = "wasm32")) {
                let _ = device.wait_idle();
                device.poll();
                got = read.poll();
            }
            *state = Saved::Done(got?.map_err(|e| e.to_string()));
        }
        match &*state {
            Saved::Done(result) => Some(result.clone()),
            Saved::Reading(_) => None,
        }
    }
}

/// Grooms saved when `luna.physics_hair` was disabled, by entity; enabling it continues them.
pub struct PhysicsHairSnapshot(BTreeMap<Entity, Arc<SavedGroom>>);

/// Hair states saved with `physics.save_state`, by state name and entity. World data: it
/// survives the module being disabled.
#[derive(Default)]
pub struct PhysicsHairSavedStates(BTreeMap<String, BTreeMap<Entity, Arc<SavedGroom>>>);

/// The hair module's state, a World resource while `luna.physics_hair` is enabled.
#[derive(Default)]
pub struct PhysicsHairs {
    shaders: Option<HairShaders>,
    grooms: BTreeMap<Entity, Groom>,
    /// Saved states for grooms not created yet.
    restoring: BTreeMap<Entity, Arc<SavedGroom>>,
    /// Why nothing is simulated, when nothing is.
    error: Option<String>,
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
    world: &mut World,
    position: [f32; 3],
    spec: PhysicsHair,
) -> Result<Entity, String> {
    let hull =
        ConvexHullShapeSettings::new(unit_sphere().iter().map(|&v| v * spec.radius).collect())
            .create()
            .map_err(|e| e.0)?;
    if world.resource::<Physics>().is_none() {
        return Err("luna.physics is not running".into());
    }
    let head = world.spawn((Transform::from_translation(position), spec));
    let shape = crate::spawn_owned_shape(world, &hull, head);
    world.insert(head, (RigidBody::new(shape, MotionType::Kinematic),));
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

/// `physics.hair.create`: a groom on `entity`, or on a new sphere head at `position`.
pub fn create_hair(world: &mut World, args: &Value) -> Result<Entity, String> {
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
                .filter(|&e| world.get::<Transform>(e).is_some())
                .ok_or("`entity` must be an entity with a Transform")?;
            world.insert(e, (spec,));
            Ok(e)
        }
        None => {
            let p = match position {
                None => [0.0, 1.5, 0.0],
                Some(v) => crate::args::floats::<3>(&v).ok_or("`position` must be [x, y, z]")?,
            };
            spawn_head(world, p, spec)
        }
    }
}

fn transform_of(world: &World, e: Entity) -> (Vec3, Quat) {
    let t = world
        .get::<Transform>(e)
        .copied()
        .unwrap_or(Transform::IDENTITY);
    (
        Vec3::from_array(t.translation),
        Quat::from_array(t.rotation).normalize(),
    )
}

/// `physics.hair.get`: counts, whether it runs, and where its strands are.
pub fn hair_info(world: &World, e: Entity, positions: bool) -> Result<Value, String> {
    let spec = world
        .get::<PhysicsHair>(e)
        .copied()
        .ok_or_else(|| format!("entity {} has no hair", e.to_bits()))?;
    let hairs = world
        .resource::<PhysicsHairs>()
        .ok_or("luna.physics_hair is not running")?;
    let mut out = json!({
        "entity": e.to_bits(),
        "strands": spec.strands,
        "vertices": spec.strands * (spec.segments + 1),
        "simulated": false,
        "frames": 0,
    });
    let Some(g) = hairs.grooms.get(&e) else {
        out["reason"] = json!(
            hairs
                .error
                .clone()
                .unwrap_or_else(|| "starts next frame".into())
        );
        return Ok(out);
    };
    out["simulated"] = json!(true);
    out["frames"] = json!(g.frames);
    if g.positions.is_empty() {
        return Ok(out);
    }
    let world_positions: Vec<Vec3> = g
        .positions
        .iter()
        .map(|&p| g.at.transform_point3(p))
        .collect();
    let (lo, hi) = world_positions.iter().fold(
        (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)),
        |(lo, hi), &p| (lo.min(p), hi.max(p)),
    );
    out["bounds_min"] = json!(lo.to_array());
    out["bounds_max"] = json!(hi.to_array());
    let tips: Vec<Vec3> = g
        .hair
        .settings()
        .render_strands
        .iter()
        .map(|s| world_positions[s.end_vtx as usize - 1])
        .collect();
    out["lowest_tip"] = json!(tips.iter().map(|p| p.y).fold(f32::MAX, f32::min));
    if positions {
        out["positions"] = json!(
            world_positions
                .iter()
                .map(|p| p.to_array())
                .collect::<Vec<_>>()
        );
    }
    Ok(out)
}

/// A new groom with its renderer entities; returns its render positions buffer to share under
/// its `StrandSet` entity, with its size.
fn new_groom(
    world: &mut World,
    device: &mut Device,
    spec: PhysicsHair,
    at: (Vec3, Quat),
) -> Result<(Groom, Option<(BufferHandle, u64)>), String> {
    let mut settings = groom_settings(&spec);
    settings.init_compute(device).map_err(|e| e.to_string())?;
    let mut hair = Hair::new(
        Arc::new(settings),
        to_rvec3(at.0.into()),
        at.1,
        LAYER_MOVING as _,
    );
    hair.init(device).map_err(|e| e.to_string())?;
    let first: Vec<u8> = hair
        .settings()
        .render_strands
        .iter()
        .flat_map(|s| s.start_vtx..s.end_vtx.saturating_sub(1))
        .flat_map(|v| v.to_le_bytes())
        .collect();
    let size = first.len() as u32;
    let segments = world.spawn((GpuBuffer {
        size,
        usage: GpuBuffer::STORAGE,
    },));
    let data = world.register_blob(DATA_BLOB);
    world.set_blob(segments, data, first);
    let at = Mat4::from_rotation_translation(at.1, at.0);
    let strands = world.spawn_empty();
    let set = StrandSet {
        positions: Some(strands),
        segments: Some(segments),
        world_from_local: at.to_cols_array(),
        color: HAIR_COLOR,
        width: HAIR_WIDTH,
    };
    world.insert(strands, (set,));
    let vertices = hair.settings().render_vertices.len() as u64;
    let shared = hair.render_positions_buffer().map(|b| (b, 12 * vertices));
    let groom = Groom {
        spec,
        hair,
        read: None,
        positions: Vec::new(),
        at,
        drawable: false,
        frames: 0,
        restore: None,
        strands,
        segments,
    };
    Ok((groom, shared))
}

/// Despawns the groom's renderer entities.
fn despawn_strands(world: &mut World, g: &Groom) {
    world.despawn(g.strands);
    world.despawn(g.segments);
}

fn destroy(groom: Groom, device: &mut Device) {
    let mut settings = (**groom.hair.settings()).clone();
    let _ = groom.hair.destroy(device);
    let _ = settings.destroy_compute(device);
}

/// Runs `f` on the renderer's device while `luna.renderer` is enabled and has one.
fn with_device<R>(world: &World, f: impl FnOnce(&mut Device) -> R) -> Option<R> {
    let handle = world.resource::<RendererHandle>()?;
    handle.with(|r| r.device().map(f)).flatten()
}

/// The groom's saved state if it still waits for one, else its running state.
fn save(g: &Groom, device: &mut Device) -> Option<Arc<SavedGroom>> {
    g.restore
        .clone()
        .or_else(|| SavedGroom::new(g, device).ok())
}

/// The running simulation state of `entity`'s groom as bytes (what saving it stores), read back
/// from the GPU and waited for; native only.
#[cfg(not(target_arch = "wasm32"))]
pub fn hair_state(world: &mut World, entity: Entity) -> Result<Vec<u8>, String> {
    let hairs = world
        .remove_resource::<PhysicsHairs>()
        .ok_or("luna.physics_hair is not running")?;
    let result = with_device(world, |device| {
        let g = hairs.grooms.get(&entity)?;
        Some(SavedGroom::new(g, device).and_then(|s| {
            s.bytes(device)
                .unwrap_or_else(|| Err("the read never finished".into()))
        }))
    })
    .flatten()
    .unwrap_or_else(|| Err(format!("entity {} has no simulated hair", entity.to_bits())));
    world.insert_resource(hairs);
    result
}

/// `physics.save_state`: starts reading every groom's state back under `name` (states saved
/// without the module running hold no hair).
pub(crate) fn save_states(world: &mut World, name: &str) {
    let mut saved = BTreeMap::new();
    if let Some(hairs) = world.remove_resource::<PhysicsHairs>() {
        with_device(world, |device| {
            for (&e, g) in &hairs.grooms {
                saved.extend(save(g, device).map(|s| (e, s)));
            }
        });
        world.insert_resource(hairs);
    }
    if let Some(states) = world.resource_mut::<PhysicsHairSavedStates>() {
        states.0.insert(name.to_owned(), saved);
    }
}

/// `physics.restore_state`: grooms saved under `name` continue from their saved state (once it
/// arrived); others keep running.
pub(crate) fn restore_states(world: &mut World, name: &str) {
    let Some(saved) = world
        .resource::<PhysicsHairSavedStates>()
        .and_then(|s| s.0.get(name))
        .cloned()
    else {
        return;
    };
    restore_saved(world, saved);
}

/// Every groom's running state as bytes for [`restore_hair_bytes`]: what `physics.save_state`
/// keeps under a name, read back from the GPU and waited for (natively; on wasm32 it fails
/// while a state is still on its way). Empty of grooms while `luna.physics_hair` is not running.
pub fn save_hair_bytes(world: &mut World) -> Result<Vec<u8>, String> {
    let mut grooms = Vec::new();
    if let Some(hairs) = world.remove_resource::<PhysicsHairs>() {
        with_device(world, |device| {
            grooms = hairs
                .grooms
                .iter()
                .filter_map(|(&e, g)| save(g, device).map(|s| (e, s)))
                .collect();
            for (_, s) in &grooms {
                s.bytes(device);
            }
        });
        world.insert_resource(hairs);
    }
    let mut out = (grooms.len() as u32).to_le_bytes().to_vec();
    for (e, s) in grooms {
        let bytes = match &*s.state.lock().unwrap() {
            Saved::Done(result) => result.clone()?,
            Saved::Reading(_) => return Err("a hair state is still on its way from the GPU".into()),
        };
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
        out.extend((bytes.len() as u64).to_le_bytes());
        out.extend(bytes);
    }
    Ok(out)
}

/// Hands each groom in `bytes` (from [`save_hair_bytes`]) its saved state, like
/// `physics.restore_state`: the groom of the same entity and `PhysicsHair` continues from it,
/// a groom that no longer exists does once its entity has the same hair again, others keep
/// running. Fails, changing nothing, on cut off or trailing bytes.
pub fn restore_hair_bytes(world: &mut World, bytes: &[u8]) -> Result<(), String> {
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
                state: Mutex::new(Saved::Done(Ok(state))),
            }),
        );
    }
    if !rest.is_empty() {
        return Err("the hair state has trailing bytes".into());
    }
    restore_saved(world, saved);
    Ok(())
}

fn restore_saved(world: &mut World, saved: BTreeMap<Entity, Arc<SavedGroom>>) {
    let Some(hairs) = world.resource_mut::<PhysicsHairs>() else {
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

/// Steps every groom on the renderer's device after physics' sync-out, once per fixed step,
/// and collects read backs.
fn update(world: &mut World, hair_entities: &mut QueryState<(Entity, &PhysicsHair)>) {
    let Some(mut hairs) = world.remove_resource::<PhysicsHairs>() else {
        return;
    };
    let Some(handle) = world.resource::<RendererHandle>().cloned() else {
        hairs.error = Some("luna.renderer is not running".into());
        world.insert_resource(hairs);
        return;
    };
    handle.with(|renderer| run(world, hair_entities, &mut hairs, renderer));
    world.insert_resource(hairs);
}

fn run(
    world: &mut World,
    hair_entities: &mut QueryState<(Entity, &PhysicsHair)>,
    hairs: &mut PhysicsHairs,
    renderer: &mut Renderer,
) {
    if renderer.backend() == Some(BackendKind::Null) {
        hairs.error = Some("the renderer has no GPU (null backend)".into());
        return;
    }
    let Some(device) = renderer.device() else {
        hairs.error = Some("waiting for the renderer's GPU device".into());
        return;
    };
    if hairs.shaders.is_none() {
        match HairShaders::new(device) {
            Ok(s) => hairs.shaders = Some(s),
            Err(e) => {
                hairs.error = Some(format!("hair shaders failed: {e}"));
                return;
            }
        }
    }
    let mut wanted = Vec::new();
    hair_entities.for_each(world, |(e, h)| wanted.push((e, *h)));
    let gone: Vec<Entity> = hairs
        .grooms
        .iter()
        .filter(|(e, g)| !wanted.iter().any(|(w, s)| w == *e && *s == g.spec))
        .map(|(e, _)| *e)
        .collect();
    let mut shares = vec![];
    for &e in &gone {
        let g = hairs.grooms.remove(&e).unwrap();
        despawn_strands(world, &g);
        shares.push((g.strands, None));
        destroy(g, device);
    }
    for (e, spec) in wanted {
        if hairs.grooms.contains_key(&e) {
            continue;
        }
        let at = transform_of(world, e);
        match new_groom(world, device, spec, at) {
            Ok((mut g, shared)) => {
                g.restore = hairs.restoring.remove(&e).filter(|s| s.spec == spec);
                shares.push((g.strands, shared));
                hairs.grooms.insert(e, g);
            }
            Err(err) => hairs.error = Some(format!("hair of entity {}: {err}", e.to_bits())),
        }
    }
    for (e, shared) in shares {
        renderer.share_buffer(e, shared);
    }
    // The device was there above.
    let device = renderer.device().unwrap();
    let debug = world
        .resource::<PhysicsDebugDraw>()
        .map(|d| d.settings)
        .filter(|s| s.enabled && s.hair);
    let mut poses = Vec::new();
    let Some(physics) = world.resource::<Physics>() else {
        hairs.error = Some("luna.physics is not running".into());
        return;
    };
    let dt = world
        .find_singleton(CORE)
        .and_then(|c| world.get::<FixedTime>(c))
        .map_or(FixedTime::default().dt, |f| f.dt) as f32;
    let shaders = hairs.shaders.as_ref().unwrap();
    device.poll();
    for (&e, g) in &mut hairs.grooms {
        if let Some(saved) = &g.restore {
            // Not simulated until the saved state is back from the GPU.
            let Some(bytes) = saved.bytes(device) else {
                continue;
            };
            match bytes.and_then(|b| g.hair.restore_state(device, &b).map_err(|e| e.to_string())) {
                Ok(()) => {
                    g.frames = saved.frames;
                    g.read = None;
                    g.drawable = false;
                    g.positions = g.hair.render_positions().to_vec();
                    g.at = Mat4::from(g.hair.world_transform());
                }
                Err(err) => hairs.error = Some(format!("restoring hair failed: {err}")),
            }
            g.restore = None;
        }
        let (position, rotation) = transform_of(world, e);
        g.hair.set_position(to_rvec3(position.into()));
        g.hair.set_rotation(rotation);
        let step = if g.frames == 0 { 0.0 } else { dt };
        if let Err(err) =
            g.hair
                .update(step, &Mat4::IDENTITY, None, &physics.world, shaders, device)
        {
            hairs.error = Some(format!("hair update failed: {err}"));
            continue;
        }
        g.frames += 1;
        let at = Mat4::from(g.hair.world_transform());
        poses.push((g.strands, at));
        let landed = match &mut g.read {
            Some(Read::Render(read, at)) => read.take().map(|r| r.map(|b| (vec3s(&b), *at, false))),
            Some(Read::State(read, at)) => read.poll().map(|r| {
                r.and_then(|b| g.hair.set_read_back(&b))
                    .map(|()| (g.hair.render_positions().to_vec(), *at, true))
            }),
            None => None,
        };
        match landed {
            Some(Ok((positions, at, whole))) => {
                (g.positions, g.at, g.drawable) = (positions, at, whole);
                g.read = None;
            }
            Some(Err(err)) => {
                hairs.error = Some(format!("hair read back failed: {err}"));
                g.read = None;
            }
            None => {}
        }
        if debug.is_none() {
            g.drawable = false;
        }
        if g.read.is_none() {
            g.read = match debug {
                Some(s) => g
                    .hair
                    .read_state_async(device, s.hair_grid)
                    .ok()
                    .map(|r| Read::State(r, at)),
                None => g.hair.render_positions_buffer().and_then(|buffer| {
                    let n = g.hair.settings().render_vertices.len() as u64 * 12;
                    let read = device.read_buffer_async(buffer, 0, n).ok()?;
                    Some(Read::Render(read, at))
                }),
            };
        }
    }
    hairs.error = None;
    for (e, at) in poses {
        if let Some(set) = world.get_mut::<StrandSet>(e) {
            set.world_from_local = at.to_cols_array();
        }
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
pub struct PhysicsHairModule;

impl Module for PhysicsHairModule {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new(PHYSICS_HAIR, env!("CARGO_PKG_VERSION"))
            .docs_dir("crates/luna-physics-module/docs")
            .requires(PHYSICS, "*")
            .requires(RENDERER, "*")
            .provides_label(STEP)
    }

    fn docs(&self) -> Vec<luna_app::DocFile> {
        vec![(
            "crates/luna-physics-module/docs/hair.toml",
            include_str!("../docs/hair.toml"),
        )]
    }

    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        let world = ctx.world();
        world.register::<PhysicsHair>();
        if world.resource::<PhysicsHairSavedStates>().is_none() {
            world.insert_resource(PhysicsHairSavedStates::default());
        }
        let restoring = world
            .remove_resource::<PhysicsHairSnapshot>()
            .map_or_else(BTreeMap::new, |s| s.0);
        world.insert_resource(PhysicsHairs {
            restoring,
            ..PhysicsHairs::default()
        });
        let desc = SystemDesc {
            exclusive: true,
            labels: vec![STEP.into()],
            after: vec!["luna.physics.sync_out".into()],
            ..SystemDesc::new(STEP, Stage::Fixed)
        };
        ctx.system(desc, update)?;
        crate::hair_caps::register(ctx)
    }

    /// Saves every groom's running state (read back asynchronously) for the next enable.
    fn unload(&mut self, world: &mut World) {
        let Some(hairs) = world.remove_resource::<PhysicsHairs>() else {
            return;
        };
        let mut saved = hairs.restoring;
        for g in hairs.grooms.values() {
            despawn_strands(world, g);
        }
        if let Some(handle) = world.resource::<RendererHandle>() {
            handle.with(|r| {
                for g in hairs.grooms.values() {
                    r.share_buffer(g.strands, None);
                }
            });
        }
        with_device(world, |device| {
            for (e, g) in hairs.grooms {
                saved.extend(save(&g, device).map(|s| (e, s)));
                destroy(g, device);
            }
        });
        world.insert_resource(PhysicsHairSnapshot(saved));
    }
}
