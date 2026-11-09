//! Soft bodies as entities: cloth, rope, pressurized sphere and cube presets (after Jolt's
//! samples) or explicit vertices and faces, with vertices pinned and unpinned at runtime.

use std::collections::BTreeSet;
use std::sync::Arc;

use luna_ecs::{Entity, World, component};
use luna_physics::body::{Activation, BodyId};
use luna_physics::math::{PI, Quat, Vec3, Vec3A, to_rvec3, to_vec3a, unit_spherical};
use luna_physics::soft_body::{
    BendType, DEFAULT_ANGLE_TOLERANCE, Face, LraType, RodBendTwist, RodStretchShear,
    SoftBodyCreationSettings, SoftBodySharedSettings, Vertex, VertexAttributes,
};
use luna_renderer::DynamicVertex;
use luna_scene::Transform;
use serde_json::{Value, json};

use crate::args::Fields;
use crate::{LAYER_MOVING, Physics, PhysicsBody, Velocity};

/// The presets, in the order of `SoftBody::preset`.
pub const SOFT_PRESETS: [&str; 5] = ["cloth", "rope", "sphere", "cube", "mesh"];

component! {
    /// A soft body of `luna.physics`: `preset` indexes [`SOFT_PRESETS`]. The entity's
    /// `Transform` follows the body (the center of its vertices); vertices are relative to it.
    /// Despawning the entity removes the soft body.
    pub struct SoftBody {
        pub preset: u32,
        pub vertices: u32,
        pub faces: u32,
        pub pinned: u32,
    }
}

pub(crate) struct SoftObject {
    pub id: BodyId,
    /// Inverse mass of every vertex now (0 pinned).
    inv_masses: Vec<f32>,
    /// Inverse mass of every vertex as created, for unpinning.
    created: Vec<f32>,
    /// Vertex pairs to draw: the edges of the faces, or the rods of a rope.
    edges: Vec<[u32; 2]>,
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
pub fn create_soft_body(world: &mut World, args: &Value) -> Result<Entity, String> {
    if world.resource::<Physics>().is_none() {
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
    let mut c = SoftBodyCreationSettings::new(
        Arc::new(shared.clone()),
        to_rvec3(position),
        rotation,
        f.u32("layer", LAYER_MOVING)? as _,
    );
    c.num_iterations = s.u32("iterations", c.num_iterations)?.clamp(1, 100);
    c.pressure = s.f32_in("pressure", default_pressure, 0.0, 1.0e7)?;
    c.friction = s.f32_in("friction", c.friction, 0.0, 10.0)?;
    c.restitution = s.f32_in("restitution", c.restitution, 0.0, 1.0)?;
    c.linear_damping = s.f32_in("linear_damping", c.linear_damping, 0.0, 100.0)?;
    c.gravity_factor = s.f32("gravity_factor", c.gravity_factor)?;
    c.vertex_radius = s.f32_in("vertex_radius", c.vertex_radius, 0.0, 10.0)?;
    c.allow_sleeping = s.bool("allow_sleeping", c.allow_sleeping)?;
    c.faces_double_sided = s.bool("faces_double_sided", preset == "cloth")?;
    // A rope fixed at one end should not drag its body along.
    s.finish()?;
    f.get("entity");
    f.finish()?;
    let physics = world.resource::<Physics>().unwrap();
    if !physics.layers().allows(
        c.object_layer as u32,
        luna_physics::body::MotionType::Dynamic,
    ) {
        return Err("`layer` must be an object layer that allows moving bodies".into());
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
    let created: Vec<f32> = shared.vertices.iter().map(|v| v.inv_mass).collect();
    let mut physics = world.remove_resource::<Physics>().unwrap();
    let Some(id) = physics.world.create_soft_body(&c) else {
        world.insert_resource(physics);
        return Err("the physics world is full".into());
    };
    physics.world.add_body(id, Activation::Activate);
    let b = physics.world.body(id).unwrap();
    let (p, r) = (to_vec3a(b.position()), b.rotation());
    let e = world.spawn((
        Transform {
            translation: p.to_array(),
            rotation: r.to_array(),
            scale: [1.0; 3],
        },
        PhysicsBody { id: id.to_bits() },
        Velocity::default(),
        SoftBody {
            preset: SOFT_PRESETS.iter().position(|p| *p == preset).unwrap() as u32,
            vertices: created.len() as u32,
            faces: shared.faces.len() as u32,
            pinned: pins.len() as u32,
        },
    ));
    physics
        .world
        .body_mut(id)
        .unwrap()
        .set_user_data(e.to_bits());
    physics.objects.soft_bodies.insert(
        e,
        SoftObject {
            id,
            inv_masses: created.clone(),
            created,
            edges: edges.into_iter().collect(),
        },
    );
    world.insert_resource(physics);
    Ok(e)
}

pub(crate) fn sync_in(world: &mut World, physics: &mut Physics) {
    let gone: Vec<Entity> = physics
        .objects
        .soft_bodies
        .keys()
        .filter(|&&e| world.get::<SoftBody>(e).is_none())
        .copied()
        .collect();
    for e in gone {
        let s = physics.objects.soft_bodies.remove(&e).unwrap();
        crate::objects::destroy_bodies(physics, &[s.id]);
    }
}

/// Soft bodies are not in the rigid active list, so their entities' poses are written here.
pub(crate) fn sync_out(world: &mut World, physics: &mut Physics) {
    let entities: Vec<Entity> = physics.objects.soft_bodies.keys().copied().collect();
    for e in entities {
        physics.write_back(world, e);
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

/// Pins (makes kinematic) or unpins (gives back their created mass) vertices of a soft body and
/// wakes it. Unpinning a vertex created pinned gives it unit inverse mass.
pub fn pin_soft_body_vertices(
    world: &mut World,
    entity: Entity,
    vertices: &[u32],
    pinned: bool,
) -> Result<u32, String> {
    let mut physics = world
        .remove_resource::<Physics>()
        .ok_or("luna.physics is not running")?;
    let result = (|| {
        let s = physics
            .objects
            .soft_bodies
            .get_mut(&entity)
            .ok_or_else(|| format!("entity {} is not a soft body", entity.to_bits()))?;
        let n = s.inv_masses.len();
        if let Some(bad) = vertices.iter().find(|&&i| i as usize >= n) {
            return Err(format!("vertex {bad} does not exist (the body has {n})"));
        }
        for &i in vertices {
            let created = s.created[i as usize];
            s.inv_masses[i as usize] = match (pinned, created) {
                (true, _) => 0.0,
                (false, m) if m > 0.0 => m,
                (false, _) => 1.0,
            };
        }
        let (id, masses) = (s.id, s.inv_masses.clone());
        apply_masses(&mut physics, id, &masses);
        physics.world.activate_body(id);
        Ok(masses.iter().filter(|&&m| m == 0.0).count() as u32)
    })();
    if let Ok(count) = result
        && let Some(sb) = world.get_mut::<SoftBody>(entity)
    {
        sb.pinned = count;
    }
    world.insert_resource(physics);
    result
}

/// Vertex positions of a soft body in world space.
pub fn soft_body_vertices(world: &World, entity: Entity) -> Result<Vec<[f32; 3]>, String> {
    let physics = world
        .resource::<Physics>()
        .ok_or("luna.physics is not running")?;
    let s = object(physics, entity)?;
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
    world: &World,
    entity: Entity,
    rope_radius: f32,
) -> Result<SoftBodyMesh, String> {
    let points: Vec<Vec3> = soft_body_vertices(world, entity)?
        .into_iter()
        .map(Vec3::from_array)
        .collect();
    let physics = world.resource::<Physics>().unwrap();
    let body = physics.world.body(object(physics, entity)?.id).unwrap();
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
pub fn soft_body_edges(world: &World, entity: Entity) -> Result<Vec<[u32; 2]>, String> {
    let physics = world
        .resource::<Physics>()
        .ok_or("luna.physics is not running")?;
    Ok(object(physics, entity)?.edges.clone())
}

/// What `physics.soft.get` reports.
pub fn soft_body_info(world: &World, entity: Entity, vertices: bool) -> Result<Value, String> {
    let physics = world
        .resource::<Physics>()
        .ok_or("luna.physics is not running")?;
    let s = object(physics, entity)?;
    let body = physics.world.body(s.id).ok_or("the soft body is gone")?;
    let soft = body.soft_body().unwrap();
    let points = soft_body_vertices(world, entity)?;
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
    let preset = world.get::<SoftBody>(entity).map_or(0, |b| b.preset);
    let mut out = json!({
        "entity": entity.to_bits(),
        "preset": SOFT_PRESETS[preset as usize],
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
