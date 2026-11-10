//! Soft bodies as entities: a `SoftBody` component naming an entity that holds the shared
//! settings (vertices, faces, constraints) as a blob, pins as a blob on the soft body, vertex
//! positions written back as a blob. `physics.soft.create` builds the settings from cloth, rope,
//! pressurized sphere and cube presets (after Jolt's samples) or explicit vertices and faces.

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use luna_ecs::{ChangeCursor, Disabled, Entity, Prefab, Registry, component};
use luna_physics::body::{Activation, BodyId, MotionType};
use luna_physics::math::{PI, Quat, Vec3, Vec3A, to_rvec3, to_vec3a, unit_spherical};
use luna_physics::soft_body::{
    BendType, DEFAULT_ANGLE_TOLERANCE, Face, LraType, RodBendTwist, RodStretchShear,
    SoftBodyCreationSettings, SoftBodySharedSettings, Vertex, VertexAttributes,
};
use luna_platform::log;
use luna_renderer::DynamicVertex;
use luna_scene::Transform;
use serde_json::{Value, json};

use crate::args::Fields;
use crate::{LAYER_MOVING, Physics, PhysicsBody, Velocity};

/// The presets of `physics.soft.create`.
pub const SOFT_PRESETS: [&str; 5] = ["cloth", "rope", "sphere", "cube", "mesh"];

/// Blob of a soft body settings entity: `SoftBodySharedSettings::save_binary_state` (vertices,
/// faces, constraints and update groups; settings that were not optimized are optimized when
/// read).
pub const SOFT_SETTINGS_BLOB: &str = "luna-physics-module::soft_settings";
/// Blob of a soft body: the vertices pinned in place, as little endian u32 indices. When present
/// it lists every pinned vertex; the others move with their settings' inverse mass (1 for a
/// vertex the settings pin). Without it the settings decide.
pub const SOFT_PINS_BLOB: &str = "luna-physics-module::soft_pins";
/// Blob the module writes on a soft body: every vertex position relative to the entity's
/// `Transform`, three little endian f32 each.
pub const VERTICES_BLOB: &str = "luna-physics-module::vertices";

component! {
    /// A soft body of `luna.physics`, made at the next sync-in at the entity's `Transform` from
    /// `settings`, an entity holding [`SOFT_SETTINGS_BLOB`] (any number of soft bodies may share
    /// one). `layer` is an object layer that takes moving bodies; `iterations` the solver
    /// iterations per step, `pressure` n R T (Pa m³), `vertex_radius` how far vertices keep from
    /// what they touch (m); the rest are Jolt's soft body settings of the same names.
    ///
    /// The entity's `Transform` follows the body (the center of its vertices, rotation
    /// identity); [`VERTICES_BLOB`] holds the vertices relative to it. Editing this component or
    /// the settings blob makes the body again from its settings at the entity's `Transform`;
    /// removing it or despawning the entity removes the body.
    pub struct SoftBody {
        pub settings: Option<Entity>,
        pub layer: u32,
        pub iterations: u32,
        pub pressure: f32,
        pub friction: f32,
        pub restitution: f32,
        pub linear_damping: f32,
        pub gravity_factor: f32,
        pub vertex_radius: f32,
        pub allow_sleeping: bool,
        pub faces_double_sided: bool,
    }
}

impl Default for SoftBody {
    fn default() -> Self {
        SoftBody {
            settings: None,
            layer: LAYER_MOVING,
            iterations: 5,
            pressure: 0.0,
            friction: 0.2,
            restitution: 0.0,
            linear_damping: 0.1,
            gravity_factor: 1.0,
            vertex_radius: 0.0,
            allow_sleeping: true,
            faces_double_sided: false,
        }
    }
}

component! {
    /// What became of a `SoftBody`: `status` [`SoftBodyState::LIVE`], or
    /// [`SoftBodyState::INVALID`] when it cannot be made (the reason is logged).
    pub struct SoftBodyState {
        pub status: u32,
    }
    flags: OUTPUT
}

impl SoftBodyState {
    pub const LIVE: u32 = 1;
    pub const INVALID: u32 = 3;
}

pub(crate) struct SoftObject {
    pub id: BodyId,
    /// Inverse mass of every vertex now (0 pinned).
    inv_masses: Vec<f32>,
    /// Inverse mass of every vertex in the settings.
    created: Vec<f32>,
    /// Vertex pairs to draw: the edges of the faces, or the rods of a rope.
    edges: Vec<[u32; 2]>,
    /// Whether the body was awake at the last sync-out (or is new).
    awake: bool,
}

/// Where sync-in stopped reading the change logs of `SoftBody` and the settings and pins blobs,
/// and the settings read from settings entities.
#[derive(Default)]
pub(crate) struct SoftSync {
    cursors: Option<[ChangeCursor; 3]>,
    settings: HashMap<Entity, Arc<SoftBodySharedSettings>>,
}

/// A cloth in the XZ plane, faces up, centered on the origin.
fn cloth(nx: u32, nz: u32, spacing: f32) -> SoftBodySharedSettings {
    let mut s = SoftBodySharedSettings::new();
    let offset = Vec3::new(
        -0.5 * spacing * (nx - 1) as f32,
        0.0,
        -0.5 * spacing * (nz - 1) as f32,
    );
    for z in 0..nz {
        for x in 0..nx {
            let p = offset + spacing * Vec3::new(x as f32, 0.0, z as f32);
            s.vertices.push(Vertex::new(p, 1.0));
        }
    }
    let index = |x: u32, z: u32| x + z * nx;
    for z in 0..nz - 1 {
        for x in 0..nx - 1 {
            s.add_face(Face::new(index(x, z), index(x, z + 1), index(x + 1, z)));
            s.add_face(Face::new(
                index(x + 1, z),
                index(x, z + 1),
                index(x + 1, z + 1),
            ));
        }
    }
    s
}

/// A hollow sphere from polar coordinates.
fn sphere(radius: f32, num_theta: u32, num_phi: u32) -> SoftBodySharedSettings {
    let mut s = SoftBodySharedSettings::new();
    let point = |theta: f32, phi: f32| Vec3::from(radius * unit_spherical(theta, phi));
    s.vertices.push(Vertex::new(point(0.0, 0.0), 1.0));
    s.vertices.push(Vertex::new(point(PI, 0.0), 1.0));
    for theta in 1..num_theta - 1 {
        for phi in 0..num_phi {
            let p = point(
                PI * theta as f32 / (num_theta - 1) as f32,
                2.0 * PI * phi as f32 / num_phi as f32,
            );
            s.vertices.push(Vertex::new(p, 1.0));
        }
    }
    let index = |theta: u32, phi: u32| match theta {
        0 => 0,
        t if t == num_theta - 1 => 1,
        t => 2 + (t - 1) * num_phi + phi % num_phi,
    };
    for phi in 0..num_phi {
        for theta in 0..num_theta - 2 {
            let (a, b) = (index(theta, phi), index(theta + 1, phi + 1));
            s.add_face(Face::new(a, index(theta + 1, phi), b));
            if theta > 0 {
                s.add_face(Face::new(a, b, index(theta, phi + 1)));
            }
        }
        s.add_face(Face::new(
            index(num_theta - 2, phi + 1),
            index(num_theta - 2, phi),
            index(num_theta - 1, 0),
        ));
    }
    s
}

/// A chain of Cosserat rods along +X.
fn rope(segments: u32, segment_length: f32, bend_compliance: f32) -> SoftBodySharedSettings {
    let mut s = SoftBodySharedSettings::new();
    for i in 0..=segments {
        s.vertices.push(Vertex::new(
            Vec3::new(i as f32 * segment_length, 0.0, 0.0),
            1.0,
        ));
    }
    s.rod_stretch_shear_constraints = (0..segments)
        .map(|i| RodStretchShear::new(i, i + 1, 0.0))
        .collect();
    s.rod_bend_twist_constraints = (0..segments.saturating_sub(1))
        .map(|i| RodBendTwist::new(i, i + 1, bend_compliance))
        .collect();
    s
}

fn pin_list(f: &Fields, n: usize) -> Result<Option<Vec<u32>>, String> {
    let Some(v) = f.get("pinned") else {
        return Ok(None);
    };
    let list: Option<Vec<u32>> = v.as_array().and_then(|a| {
        a.iter()
            .map(|i| i.as_u64().and_then(|i| u32::try_from(i).ok()))
            .collect()
    });
    match list {
        Some(l) if l.iter().all(|&i| (i as usize) < n) => Ok(Some(l)),
        _ => Err(format!("`pinned` must list vertex indices below {n}")),
    }
}

/// Creates a soft body from JSON (see `physics.soft.create`) and spawns its entity.
pub fn create_soft_body(registry: &mut Registry, args: &Value) -> Result<Entity, String> {
    if crate::physics_of(registry).is_none() {
        return Err("luna.physics is not running".into());
    }
    let f = Fields::new(Some(args), "")?;
    let preset = f
        .str("preset")?
        .ok_or_else(|| format!("`preset` must be one of {}", SOFT_PRESETS.join(", ")))?;
    let position = f.vec3("position", Vec3A::ZERO)?;
    let rotation = f.quat("rotation", Quat::IDENTITY)?;
    let compliance = f.f32_in("compliance", 1.0e-4, 0.0, 1.0)?;
    let bend = f.choice(
        "bend",
        BendType::None,
        &[
            ("none", BendType::None),
            ("distance", BendType::Distance),
            ("dihedral", BendType::Dihedral),
        ],
    )?;
    let rope_preset = f.str("preset")? == Some("rope");
    // A rope bends freely; cloth bend constraints are stiffer.
    let bend_compliance = f.f32_in(
        "bend_compliance",
        if rope_preset { 1.0 } else { 1.0e-3 },
        0.0,
        1.0e3,
    )?;
    let lra = f.choice(
        "lra",
        LraType::None,
        &[
            ("none", LraType::None),
            ("euclidean", LraType::EuclideanDistance),
            ("geodesic", LraType::GeodesicDistance),
        ],
    )?;
    let (mut shared, default_pins, default_pressure) = match preset {
        "cloth" => {
            let nx = f.u32("size_x", 16)?.clamp(2, 128);
            let nz = f.u32("size_z", nx)?.clamp(2, 128);
            let spacing = f.f32_in("spacing", 0.1, 0.001, 10.0)?;
            let corners = [0, nx - 1, nx * (nz - 1), nx * nz - 1];
            let pins: Vec<u32> = match f.str("pin")?.unwrap_or("corners") {
                "corners" => corners.to_vec(),
                "edge" => (0..nx).collect(),
                "none" => Vec::new(),
                p => return Err(format!("`pin` must be corners, edge or none, not {p}")),
            };
            (cloth(nx, nz, spacing), pins, 0.0)
        }
        "rope" => {
            let segments = f.u32("segments", 20)?.clamp(1, 1000);
            let length = f.f32_in("length", 4.0, 0.01, 1000.0)?;
            (
                rope(segments, length / segments as f32, bend_compliance),
                vec![0],
                0.0,
            )
        }
        "sphere" => {
            let radius = f.f32_in("radius", 0.5, 0.01, 100.0)?;
            (sphere(radius, 10, 20), Vec::new(), 2000.0)
        }
        "cube" => {
            let grid = f.u32("grid", 5)?.clamp(2, 32);
            let spacing = f.f32_in("spacing", 0.2, 0.001, 10.0)?;
            // Built with its constraints and update groups.
            let s = SoftBodySharedSettings::create_cube(grid, spacing);
            (s, Vec::new(), 0.0)
        }
        "mesh" => {
            let mut s = SoftBodySharedSettings::new();
            let verts = f
                .get("vertices")
                .and_then(Value::as_array)
                .filter(|v| v.len() >= 2)
                .ok_or("`vertices` must list at least 2 [x, y, z]")?;
            for v in verts {
                let p = crate::args::floats::<3>(v).ok_or("`vertices` must list [x, y, z]")?;
                s.vertices.push(Vertex::new(Vec3::from_array(p), 1.0));
            }
            let n = s.vertices.len() as u32;
            for face in f
                .get("faces")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                let ix: Option<Vec<u32>> = face.as_array().filter(|a| a.len() == 3).and_then(|a| {
                    a.iter()
                        .map(|i| {
                            i.as_u64()
                                .and_then(|i| u32::try_from(i).ok())
                                .filter(|&i| i < n)
                        })
                        .collect()
                });
                let ix = ix.ok_or(format!(
                    "`faces` must list [a, b, c] vertex indices below {n}"
                ))?;
                s.add_face(Face::new(ix[0], ix[1], ix[2]));
            }
            if s.faces.is_empty() {
                return Err("`faces` must list at least one triangle".into());
            }
            (s, Vec::new(), 0.0)
        }
        p => {
            return Err(format!(
                "unknown preset `{p}`; one of {}",
                SOFT_PRESETS.join(", ")
            ));
        }
    };
    let pins = pin_list(&f, shared.vertices.len())?.unwrap_or(default_pins);
    for &i in &pins {
        shared.vertices[i as usize].inv_mass = 0.0;
    }
    if preset == "rope" {
        shared.calculate_rod_properties();
        shared.optimize();
    } else if preset != "cube" {
        let attributes = VertexAttributes {
            lra_max_distance_multiplier: 1.0,
            ..VertexAttributes::new(compliance, compliance, bend_compliance, lra)
        };
        shared.create_constraints(&[attributes], bend, DEFAULT_ANGLE_TOLERANCE);
        shared.optimize();
    }
    let s = f.object("settings")?;
    let d = SoftBody::default();
    let body = SoftBody {
        settings: None,
        layer: f.u32("layer", LAYER_MOVING)?,
        iterations: s.u32("iterations", d.iterations)?.clamp(1, 100),
        pressure: s.f32_in("pressure", default_pressure, 0.0, 1.0e7)?,
        friction: s.f32_in("friction", d.friction, 0.0, 10.0)?,
        restitution: s.f32_in("restitution", d.restitution, 0.0, 1.0)?,
        linear_damping: s.f32_in("linear_damping", d.linear_damping, 0.0, 100.0)?,
        gravity_factor: s.f32("gravity_factor", d.gravity_factor)?,
        vertex_radius: s.f32_in("vertex_radius", d.vertex_radius, 0.0, 10.0)?,
        allow_sleeping: s.bool("allow_sleeping", d.allow_sleeping)?,
        faces_double_sided: s.bool("faces_double_sided", preset == "cloth")?,
    };
    s.finish()?;
    f.get("entity");
    f.finish()?;
    let allowed = crate::physics_of(registry)
        .unwrap()
        .layers()
        .allows(body.layer, MotionType::Dynamic);
    if !allowed {
        return Err("`layer` must be an object layer that allows moving bodies".into());
    }
    let e = registry.spawn((Transform {
        translation: position.to_array(),
        rotation: rotation.to_array(),
        scale: [1.0; 3],
    },));
    let settings = registry.spawn_empty();
    let blob = registry.register_blob(SOFT_SETTINGS_BLOB);
    registry.set_blob(settings, blob, shared.save_binary_state());
    registry
        .attach(settings, e, None)
        .expect("a new entity attaches under a live one");
    registry.insert(
        e,
        (SoftBody {
            settings: Some(settings),
            ..body
        },),
    );
    crate::sync_in(registry);
    if registry.get::<SoftBodyState>(e).map(|s| s.status) != Some(SoftBodyState::LIVE) {
        registry.despawn(e);
        crate::sync_in(registry);
        return Err("the physics world is full".into());
    }
    Ok(e)
}

fn tagged(registry: &Registry, e: Entity) -> bool {
    registry.get::<Prefab>(e).is_some() || registry.get::<Disabled>(e).is_some()
}

/// The settings entity `settings` holds, read once and kept until its blob changes.
fn shared_settings(
    registry: &Registry,
    cache: &mut HashMap<Entity, Arc<SoftBodySharedSettings>>,
    settings: Option<Entity>,
) -> Result<Arc<SoftBodySharedSettings>, String> {
    let e = settings.ok_or("`settings` names no entity")?;
    if let Some(s) = cache.get(&e) {
        return Ok(s.clone());
    }
    let bytes = registry
        .blob_id(SOFT_SETTINGS_BLOB)
        .and_then(|b| registry.blob(e, b))
        .ok_or("`settings` names no entity holding soft body settings")?;
    let mut s = SoftBodySharedSettings::restore_binary_state(bytes)
        .ok_or("the soft body settings are cut off or invalid")?;
    if s.vertices.is_empty() {
        return Err("the soft body settings have no vertices".into());
    }
    if !s.is_optimized() {
        s.optimize();
    }
    let s = Arc::new(s);
    cache.insert(e, s.clone());
    Ok(s)
}

/// The inverse mass of every vertex of soft body `e`: `created` (the settings') with the pins of
/// its [`SOFT_PINS_BLOB`], if it has one.
fn vertex_masses(registry: &Registry, e: Entity, created: &[f32]) -> Vec<f32> {
    let Some(pins) = registry
        .blob_id(SOFT_PINS_BLOB)
        .and_then(|b| registry.blob(e, b))
    else {
        return created.to_vec();
    };
    let mut masses: Vec<f32> = created
        .iter()
        .map(|&m| if m > 0.0 { m } else { 1.0 })
        .collect();
    for word in pins.chunks(4) {
        match word.try_into().map(u32::from_le_bytes) {
            Ok(i) if (i as usize) < masses.len() => masses[i as usize] = 0.0,
            _ => log::warn!("luna.physics: soft body {e:?} pins a vertex it does not have"),
        }
    }
    masses
}

/// Makes the soft body `sb` describes for entity `e`, or says why it cannot.
fn make(
    registry: &mut Registry,
    physics: &mut Physics,
    e: Entity,
    sb: &SoftBody,
) -> Result<SoftObject, String> {
    let shared = shared_settings(
        registry,
        &mut physics.objects.soft_sync.settings,
        sb.settings,
    )?;
    if !physics.layers().allows(sb.layer, MotionType::Dynamic) {
        return Err(format!("layer {} takes no moving bodies", sb.layer));
    }
    let numbers = [
        sb.pressure,
        sb.friction,
        sb.restitution,
        sb.linear_damping,
        sb.vertex_radius,
    ];
    if !numbers.iter().all(|x| x.is_finite() && *x >= 0.0)
        || !sb.gravity_factor.is_finite()
        || sb.iterations == 0
    {
        return Err("the settings must be numbers of 0 or more and 1 iteration or more".into());
    }
    let t = registry.get::<Transform>(e).copied().unwrap_or_default();
    let mut c = SoftBodyCreationSettings::new(
        shared.clone(),
        to_rvec3(Vec3A::from_array(t.translation)),
        Quat::from_array(t.rotation).normalize(),
        sb.layer as _,
    );
    c.num_iterations = sb.iterations;
    c.pressure = sb.pressure;
    c.friction = sb.friction;
    c.restitution = sb.restitution;
    c.linear_damping = sb.linear_damping;
    c.gravity_factor = sb.gravity_factor;
    c.vertex_radius = sb.vertex_radius;
    c.allow_sleeping = sb.allow_sleeping;
    c.faces_double_sided = sb.faces_double_sided;
    crate::state::plan(physics, e);
    let id = physics
        .world
        .create_soft_body(&c)
        .ok_or("the physics world is full")?;
    physics.world.add_body(id, Activation::Activate);
    physics
        .world
        .body_mut(id)
        .unwrap()
        .set_user_data(e.to_bits());
    let created: Vec<f32> = shared.vertices.iter().map(|v| v.inv_mass).collect();
    let inv_masses = vertex_masses(registry, e, &created);
    if inv_masses != created {
        apply_masses(physics, id, &inv_masses);
    }
    let mut edges: BTreeSet<[u32; 2]> = BTreeSet::new();
    for face in &shared.faces {
        for k in 0..3 {
            let (a, b) = (face.vertex[k], face.vertex[(k + 1) % 3]);
            edges.insert([a.min(b), a.max(b)]);
        }
    }
    edges.extend(
        shared
            .rod_stretch_shear_constraints
            .iter()
            .map(|r| r.vertex),
    );
    registry.insert(e, (PhysicsBody { id: id.to_bits() },));
    if registry.get::<Velocity>(e).is_none() {
        registry.insert(e, (Velocity::default(),));
    }
    Ok(SoftObject {
        id,
        inv_masses,
        created,
        edges: edges.into_iter().collect(),
        awake: true,
    })
}

/// Brings the soft body of `e` in line with its `SoftBody` component.
fn sync_soft(registry: &mut Registry, physics: &mut Physics, e: Entity) {
    let old = physics.objects.soft_bodies.remove(&e);
    if let Some(o) = &old {
        crate::objects::destroy_bodies(physics, &[o.id]);
    }
    let Some(sb) = registry
        .get::<SoftBody>(e)
        .copied()
        .filter(|_| !tagged(registry, e))
    else {
        if !registry.contains(e) {
            return;
        }
        if registry.get::<SoftBodyState>(e).is_some() {
            registry.remove::<SoftBodyState>(e);
        }
        if let Some(o) = &old
            && registry.get::<PhysicsBody>(e).map(|b| b.id) == Some(o.id.to_bits())
        {
            registry.remove::<PhysicsBody>(e);
        }
        return;
    };
    let status = match make(registry, physics, e, &sb) {
        Ok(made) => {
            physics.objects.soft_bodies.insert(e, made);
            SoftBodyState::LIVE
        }
        Err(error) => {
            if registry.get::<SoftBodyState>(e).map(|s| s.status) != Some(SoftBodyState::INVALID) {
                log::warn!("luna.physics: soft body {e:?} cannot be made: {error}");
            }
            if let Some(o) = &old
                && registry.get::<PhysicsBody>(e).map(|b| b.id) == Some(o.id.to_bits())
            {
                registry.remove::<PhysicsBody>(e);
            }
            SoftBodyState::INVALID
        }
    };
    match registry.get_mut::<SoftBodyState>(e) {
        Some(s) if s.status == status => {}
        Some(s) => s.status = status,
        None => {
            registry.insert(e, (SoftBodyState { status },));
        }
    }
}

fn sorted(mut v: Vec<Entity>) -> Vec<Entity> {
    v.sort_unstable();
    v.dedup();
    v
}

/// Makes, remakes and removes the soft bodies whose `SoftBody` or settings blob changed since
/// the last sync-in, in entity order, then applies the pins blobs written since.
pub(crate) fn sync_in(registry: &mut Registry, physics: &mut Physics) {
    let sync = &mut physics.objects.soft_sync;
    let logged = match &mut sync.cursors {
        Some(cursors) => {
            let mut logs = Vec::with_capacity(3);
            for c in cursors.iter_mut() {
                logs.extend(registry.read_changes(c).map(<[Entity]>::to_vec));
            }
            <[Vec<Entity>; 3]>::try_from(logs).ok()
        }
        None => {
            let ids = (
                registry.register::<SoftBody>(),
                registry.register_blob(SOFT_SETTINGS_BLOB),
                registry.register_blob(SOFT_PINS_BLOB),
            );
            sync.cursors = Some([
                registry.track_changes(ids.0),
                registry.track_blob_changes(ids.1),
                registry.track_blob_changes(ids.2),
            ]);
            None
        }
    };
    let (dirty, pinned) = match logged {
        Some([mut dirty, settings, pins]) => {
            for s in &settings {
                sync.settings.remove(s);
            }
            if !settings.is_empty() {
                registry
                    .query::<(Entity, &SoftBody)>()
                    .for_each(registry, |(e, sb)| {
                        if sb.settings.is_some_and(|s| settings.contains(&s)) {
                            dirty.push(e);
                        }
                    });
            }
            (sorted(dirty), sorted(pins))
        }
        None => {
            sync.settings.clear();
            let mut all: Vec<Entity> = physics.objects.soft_bodies.keys().copied().collect();
            registry
                .query::<(Entity, &SoftBody)>()
                .for_each(registry, |(e, _)| all.push(e));
            (sorted(all), Vec::new())
        }
    };
    for &e in &dirty {
        sync_soft(registry, physics, e);
    }
    for e in pinned {
        let Some(s) = physics.objects.soft_bodies.get_mut(&e) else {
            continue;
        };
        if dirty.binary_search(&e).is_ok() {
            continue;
        }
        let masses = vertex_masses(registry, e, &s.created);
        if masses != s.inv_masses {
            s.inv_masses = masses;
            s.awake = true;
            let (id, masses) = (s.id, s.inv_masses.clone());
            apply_masses(physics, id, &masses);
            physics.world.activate_body(id);
        }
    }
}

/// Writes the `Transform`, `Velocity` and [`VERTICES_BLOB`] of the soft bodies awake now or at
/// the last sync-out (soft bodies are not in the rigid active list).
pub(crate) fn sync_out(registry: &mut Registry, physics: &mut Physics) {
    let mut written = Vec::new();
    for (&e, s) in &mut physics.objects.soft_bodies {
        let active = physics.world.body(s.id).is_some_and(|b| b.is_active());
        if active || s.awake {
            written.push((e, s.id));
        }
        s.awake = active;
    }
    if written.is_empty() {
        return;
    }
    let blob = registry.register_blob(VERTICES_BLOB);
    for (e, id) in written {
        physics.write_back(registry, e);
        let Some(soft) = physics.world.body(id).and_then(|b| b.soft_body()) else {
            continue;
        };
        let bytes: Vec<u8> = soft
            .vertices()
            .iter()
            .flat_map(|v| v.position.to_array())
            .flat_map(f32::to_le_bytes)
            .collect();
        registry.set_blob(e, blob, bytes);
    }
}

/// Makes the next sync-out write every soft body.
pub(crate) fn rewrite(physics: &mut Physics) {
    for s in physics.objects.soft_bodies.values_mut() {
        s.awake = true;
    }
}

fn apply_masses(physics: &mut Physics, id: BodyId, inv_masses: &[f32]) {
    let Some(body) = physics.world.body_mut(id) else {
        return;
    };
    let mp = body.motion_properties_mut().unwrap();
    let soft = mp.soft_body_mut().unwrap();
    for (v, &m) in soft.vertices_mut().iter_mut().zip(inv_masses) {
        v.inv_mass = m;
    }
    mp.calculate_soft_body_mass_and_inertia();
}

/// Puts pins made at runtime back after the world was rebuilt from its creation settings.
pub(crate) fn reapply_vertex_masses(physics: &mut Physics) {
    let all: Vec<(BodyId, Vec<f32>)> = physics
        .objects
        .soft_bodies
        .values()
        .filter(|s| s.inv_masses != s.created)
        .map(|s| (s.id, s.inv_masses.clone()))
        .collect();
    for (id, m) in all {
        apply_masses(physics, id, &m);
    }
}

fn object(physics: &Physics, entity: Entity) -> Result<&SoftObject, String> {
    physics
        .objects
        .soft_bodies
        .get(&entity)
        .ok_or_else(|| format!("entity {} is not a soft body", entity.to_bits()))
}

/// Pins (makes kinematic) or unpins (gives back their settings' mass) vertices of a soft body
/// by writing its [`SOFT_PINS_BLOB`], and wakes it. Returns how many vertices are pinned now.
pub fn pin_soft_body_vertices(
    registry: &mut Registry,
    entity: Entity,
    vertices: &[u32],
    pinned: bool,
) -> Result<u32, String> {
    let physics = crate::physics_of(registry).ok_or("luna.physics is not running")?;
    let s = object(&physics, entity)?;
    let n = s.inv_masses.len();
    if let Some(bad) = vertices.iter().find(|&&i| i as usize >= n) {
        return Err(format!("vertex {bad} does not exist (the body has {n})"));
    }
    let mut pins: BTreeSet<u32> = (0..n as u32)
        .filter(|&i| s.inv_masses[i as usize] == 0.0)
        .collect();
    for &i in vertices {
        if pinned {
            pins.insert(i);
        } else {
            pins.remove(&i);
        }
    }
    let bytes: Vec<u8> = pins.iter().flat_map(|i| i.to_le_bytes()).collect();
    drop(physics);
    let blob = registry.register_blob(SOFT_PINS_BLOB);
    registry.set_blob(entity, blob, bytes);
    crate::sync_in(registry);
    Ok(pins.len() as u32)
}

/// Vertex positions of a soft body in world space.
pub fn soft_body_vertices(registry: &Registry, entity: Entity) -> Result<Vec<[f32; 3]>, String> {
    let physics = crate::physics_of(registry).ok_or("luna.physics is not running")?;
    let s = object(&physics, entity)?;
    let body = physics.world.body(s.id).ok_or("the soft body is gone")?;
    let m = body.center_of_mass_transform();
    Ok(body
        .soft_body()
        .unwrap()
        .vertices()
        .iter()
        .map(|v| m.transform_point3a(v.position).to_array())
        .collect())
}

/// Sides of the tube a rope is drawn as.
const TUBE_SIDES: u32 = 8;

/// A soft body's surface in world space, the vertices and indices of a renderer
/// `DynamicMesh`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SoftBodyMesh {
    pub vertices: Vec<DynamicVertex>,
    /// Three per triangle.
    pub indices: Vec<u32>,
}

/// A soft body's surface in world space: its faces with area weighted vertex normals, or for a
/// body without faces (a rope, whose vertices form a chain in index order) a tube of
/// `rope_radius` around its vertices.
pub fn soft_body_mesh(
    registry: &Registry,
    entity: Entity,
    rope_radius: f32,
) -> Result<SoftBodyMesh, String> {
    let points: Vec<Vec3> = soft_body_vertices(registry, entity)?
        .into_iter()
        .map(Vec3::from_array)
        .collect();
    let physics = crate::physics_of(registry).unwrap();
    let body = physics.world.body(object(&physics, entity)?.id).unwrap();
    let faces = body.soft_body().unwrap().faces();
    if faces.is_empty() {
        return Ok(tube(&points, rope_radius));
    }
    let mut normals = vec![Vec3::ZERO; points.len()];
    for face in faces {
        let [a, b, c] = face.vertex.map(|i| i as usize);
        let n = (points[b] - points[a]).cross(points[c] - points[a]);
        for i in [a, b, c] {
            normals[i] += n;
        }
    }
    Ok(SoftBodyMesh {
        vertices: points
            .iter()
            .zip(normals)
            .map(|(p, n)| DynamicVertex {
                position: p.to_array(),
                normal: n.try_normalize().unwrap_or(Vec3::Y).to_array(),
            })
            .collect(),
        indices: faces.iter().flat_map(|f| f.vertex).collect(),
    })
}

/// A tube of `radius` along the chain `points`: a ring of [`TUBE_SIDES`] vertices around each
/// point, oriented by parallel transport so the rings do not twist, joined by quads.
fn tube(points: &[Vec3], radius: f32) -> SoftBodyMesh {
    let n = points.len();
    let mut vertices = Vec::with_capacity(n * TUBE_SIDES as usize);
    let mut side = Vec3::ZERO;
    for i in 0..n {
        let along = points[(i + 1).min(n - 1)] - points[i.saturating_sub(1)];
        let tangent = along.try_normalize().unwrap_or(Vec3::X);
        // Keep the last ring's side, turned perpendicular to this tangent.
        side = (side - tangent * side.dot(tangent))
            .try_normalize()
            .unwrap_or_else(|| tangent.any_orthonormal_vector());
        let up = tangent.cross(side);
        for k in 0..TUBE_SIDES {
            let a = 2.0 * PI * k as f32 / TUBE_SIDES as f32;
            let normal = a.cos() * side + a.sin() * up;
            vertices.push(DynamicVertex {
                position: (points[i] + radius * normal).to_array(),
                normal: normal.to_array(),
            });
        }
    }
    let ring = |i: usize, k: u32| i as u32 * TUBE_SIDES + k % TUBE_SIDES;
    let indices = (1..n)
        .flat_map(|i| {
            (0..TUBE_SIDES).flat_map(move |k| {
                let (a, b) = (ring(i - 1, k), ring(i - 1, k + 1));
                let (c, d) = (ring(i, k), ring(i, k + 1));
                [a, b, c, b, d, c]
            })
        })
        .collect();
    SoftBodyMesh { vertices, indices }
}

/// The vertex pairs drawn for a soft body (face edges, or the rods of a rope).
pub fn soft_body_edges(registry: &Registry, entity: Entity) -> Result<Vec<[u32; 2]>, String> {
    let physics = crate::physics_of(registry).ok_or("luna.physics is not running")?;
    Ok(object(&physics, entity)?.edges.clone())
}

/// A soft body as JSON: counts, bounds, lowest point, volume and pinned vertices (every vertex
/// with `vertices`).
pub fn soft_body_info(
    registry: &Registry,
    entity: Entity,
    vertices: bool,
) -> Result<Value, String> {
    let physics = crate::physics_of(registry).ok_or("luna.physics is not running")?;
    let s = object(&physics, entity)?;
    let body = physics.world.body(s.id).ok_or("the soft body is gone")?;
    let soft = body.soft_body().unwrap();
    let points = soft_body_vertices(registry, entity)?;
    let n = points.len().max(1) as f32;
    let mut center = [0.0f32; 3];
    let mut lowest = f32::MAX;
    for p in &points {
        for k in 0..3 {
            center[k] += p[k] / n;
        }
        lowest = lowest.min(p[1]);
    }
    let bounds = body.world_space_bounds();
    let settings = registry.get::<SoftBody>(entity).and_then(|b| b.settings);
    let mut out = json!({
        "entity": entity.to_bits(),
        "settings": settings.map(Entity::to_bits),
        "vertices": points.len(),
        "faces": soft.faces().len(),
        "edges": s.edges.len(),
        "pinned": s.inv_masses.iter().filter(|&&m| m == 0.0).count(),
        "position": to_vec3a(body.position()).to_array(),
        "center": center,
        "lowest": lowest,
        "volume": soft.volume(),
        "active": body.is_active(),
        "bounds_min": bounds.min.to_array(),
        "bounds_max": bounds.max.to_array(),
    });
    if vertices {
        out["positions"] = json!(points);
    }
    Ok(out)
}
