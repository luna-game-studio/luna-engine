//! The `luna.physics_hair` module: grooms of GPU simulated strands (`luna-physics-hair`) on the
//! renderer's device, rooted on a sphere around an entity they follow and colliding with the
//! convex hull bodies of `luna.physics`. Strand positions come back to the CPU asynchronously
//! (one or more frames late), for drawing and inspection.

use std::collections::BTreeMap;
use std::sync::Arc;

use glam::Mat4;
use luna_app::{Module, ModuleContext, ModuleError, ModuleManifest};
use luna_ecs::{Entity, Stage, World, component};
use luna_physics::math::{Quat, Vec3, to_rvec3, unit_sphere};
use luna_physics::shape::{ConvexHullShapeSettings, ShapeSettings};
use luna_physics_hair::{Gradient, Hair, HairSettings, HairShaders, Material, SStrand, SVertex};
use luna_platform::Time;
use luna_renderer::{RENDERER, Renderer, Transform};
use luna_rhi::{BackendKind, Device, PendingRead};
use serde_json::{Value, json};

use crate::args::Fields;
use crate::{LAYER_MOVING, MotionType, PHYSICS, Physics, PhysicsShapes, RigidBody};

/// The module name.
pub const PHYSICS_HAIR: &str = "luna.physics_hair";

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

/// One groom on the GPU.
struct Groom {
    spec: PhysicsHair,
    hair: Hair,
    read: Option<PendingRead>,
    /// The latest render vertex positions read back, hair space.
    positions: Vec<Vec3>,
    /// The transform `positions` were simulated at.
    at: Mat4,
    frames: u64,
}

/// The hair module's state, a World resource while `luna.physics_hair` is enabled.
#[derive(Default)]
pub struct PhysicsHairs {
    shaders: Option<HairShaders>,
    grooms: BTreeMap<Entity, Groom>,
    /// Why nothing is simulated, when nothing is.
    error: Option<String>,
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
    let shape = world
        .resource_mut::<PhysicsShapes>()
        .ok_or("luna.physics is not running")?
        .add(hull);
    Ok(world.spawn((
        Transform::from_translation(position),
        RigidBody::new(shape, MotionType::Kinematic),
        spec,
    )))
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

/// The world space segments of every groom's last read back strands, for drawing.
pub fn hair_segments(world: &World) -> Vec<[[f32; 3]; 2]> {
    let Some(hairs) = world.resource::<PhysicsHairs>() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for g in hairs.grooms.values().filter(|g| !g.positions.is_empty()) {
        for s in &g.hair.settings().render_strands {
            for v in s.start_vtx + 1..s.end_vtx {
                let a = g.at.transform_point3(g.positions[v as usize - 1]);
                let b = g.at.transform_point3(g.positions[v as usize]);
                out.push([a.to_array(), b.to_array()]);
            }
        }
    }
    out
}

fn new_groom(device: &mut Device, spec: PhysicsHair, at: (Vec3, Quat)) -> Result<Groom, String> {
    let mut settings = groom_settings(&spec);
    settings.init_compute(device).map_err(|e| e.to_string())?;
    let mut hair = Hair::new(
        Arc::new(settings),
        to_rvec3(at.0.into()),
        at.1,
        LAYER_MOVING as _,
    );
    hair.init(device).map_err(|e| e.to_string())?;
    Ok(Groom {
        spec,
        hair,
        read: None,
        positions: Vec::new(),
        at: Mat4::from_rotation_translation(at.1, at.0),
        frames: 0,
    })
}

fn destroy(groom: Groom, device: &mut Device) {
    let mut settings = (**groom.hair.settings()).clone();
    let _ = groom.hair.destroy(device);
    let _ = settings.destroy_compute(device);
}

/// Steps every groom on the renderer's device after the physics step and collects read backs.
fn update(world: &mut World) {
    let Some(mut hairs) = world.remove_resource::<PhysicsHairs>() else {
        return;
    };
    let Some(mut renderer) = world.remove_resource::<Renderer>() else {
        hairs.error = Some("luna.renderer is not running".into());
        world.insert_resource(hairs);
        return;
    };
    run(world, &mut hairs, &mut renderer);
    world.insert_resource(renderer);
    world.insert_resource(hairs);
}

fn run(world: &mut World, hairs: &mut PhysicsHairs, renderer: &mut Renderer) {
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
    world
        .query::<(Entity, &PhysicsHair)>()
        .for_each(world, |(e, h)| wanted.push((e, *h)));
    let gone: Vec<Entity> = hairs
        .grooms
        .iter()
        .filter(|(e, g)| !wanted.iter().any(|(w, s)| w == *e && *s == g.spec))
        .map(|(e, _)| *e)
        .collect();
    for e in gone {
        destroy(hairs.grooms.remove(&e).unwrap(), device);
    }
    for (e, spec) in wanted {
        if hairs.grooms.contains_key(&e) {
            continue;
        }
        match new_groom(device, spec, transform_of(world, e)) {
            Ok(g) => {
                hairs.grooms.insert(e, g);
            }
            Err(err) => hairs.error = Some(format!("hair of entity {}: {err}", e.to_bits())),
        }
    }
    let Some(physics) = world.resource::<Physics>() else {
        hairs.error = Some("luna.physics is not running".into());
        return;
    };
    let dt = world
        .resource::<Time>()
        .map_or(1.0 / 60.0, |t| t.delta_secs().min(0.1));
    let shaders = hairs.shaders.as_ref().unwrap();
    device.poll();
    for (&e, g) in &mut hairs.grooms {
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
        if let Some(bytes) = g.read.as_ref().and_then(PendingRead::take) {
            g.read = None;
            match bytes {
                Ok(b) => {
                    g.positions = vec3s(&b);
                    g.at = Mat4::from_rotation_translation(rotation, position);
                }
                Err(err) => hairs.error = Some(format!("hair read back failed: {err}")),
            }
        }
        if g.read.is_none() {
            let n = g.hair.settings().render_vertices.len() as u64 * 12;
            if let Some(buffer) = g.hair.render_positions_buffer() {
                g.read = device.read_buffer_async(buffer, 0, n).ok();
            }
        }
    }
    hairs.error = None;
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
        ModuleManifest::new(
            PHYSICS_HAIR,
            env!("CARGO_PKG_VERSION"),
            &[PHYSICS, RENDERER],
        )
    }

    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        let world = ctx.world();
        world.register::<PhysicsHair>();
        world.insert_resource(PhysicsHairs::default());
        ctx.add_system(Stage::Update, "luna.physics_hair.update", update);
        crate::hair_caps::register(ctx)
    }

    fn unload(&mut self, world: &mut World) {
        let Some(mut hairs) = world.remove_resource::<PhysicsHairs>() else {
            return;
        };
        if let Some(device) = world.resource_mut::<Renderer>().and_then(|r| r.device()) {
            for (_, g) in std::mem::take(&mut hairs.grooms) {
                destroy(g, device);
            }
        }
    }
}
