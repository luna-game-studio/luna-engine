//! `demo.bodies`: draws the physics objects that come without a mesh of their own (bodies
//! spawned from their components, characters, ragdoll parts, vehicle wheels, soft
//! bodies), found through change logs rather than by looking at every body each frame.

use luna::luna_ecs::ChangeKind;
use luna::luna_renderer::{DynamicMesh, MeshInstance, set_dynamic_mesh};
use luna::luna_scene::{PROPAGATE, Transform};
use luna::{
    Component, Entity, Module, ModuleContext, ModuleError, ModuleManifest, QueryState, Registry,
    Stage, SystemDesc, component,
};
use luna_physics_module::character::Character;
use luna_physics_module::luna_physics::shape::{ShapeRef, ShapeSubType};
use luna_physics_module::ragdoll::RagdollPart;
use luna_physics_module::soft::{SoftBody, VERTICES_BLOB, soft_body_mesh};
use luna_physics_module::vehicle::VehicleWheel;
use luna_physics_module::{RigidBody, ShapeDesc, entity_body, shape_of};

/// Radius of the tube a rope is drawn as.
const ROPE_RADIUS: f32 = 0.03;
/// Materials bodies without a mesh take turns with.
const MATERIALS: usize = 5;

component! {
    /// What `demo.bodies` draws physics objects without a mesh of their own with: rigid
    /// bodies, characters and ragdoll parts as `sphere` or `cube` scaled to their shape in one
    /// of `materials`, vehicle wheels as flattened spheres in `tire`, soft bodies as dynamic
    /// meshes in `cloth`. The demo scene's root holds it.
    #[derive(Default)]
    pub struct Looks {
        pub sphere: Option<Entity>,
        pub cube: Option<Entity>,
        pub materials: [Option<Entity>; MATERIALS],
        pub cloth: Option<Entity>,
        pub tire: Option<Entity>,
    }
}

/// The `demo.bodies` module.
pub struct BodiesModule;

impl Module for BodiesModule {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new("demo.bodies", env!("CARGO_PKG_VERSION"))
            .docs_dir("crates/luna-demo/docs")
            .requires("luna.scene", "*")
            .requires("luna.renderer", "*")
            .requires("luna.physics", "*")
            .contract_components(&[Looks::NAME])
    }

    fn docs(&self) -> Vec<luna::luna_app::DocFile> {
        vec![(
            "crates/luna-demo/docs/bodies.luna",
            include_str!("../docs/bodies.luna"),
        )]
    }

    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        let registry = ctx.registry();
        registry.register::<Looks>();
        let drawn = [
            registry.component_id::<RigidBody>(),
            registry.component_id::<Character>(),
            registry.component_id::<RagdollPart>(),
            registry.component_id::<VehicleWheel>(),
        ]
        .map(|id| registry.track_changes(id.expect("luna.physics registers it")));
        registry.register_blob(VERTICES_BLOB);
        let mut logs = Logs {
            drawn,
            vertices: luna::luna_ecs::ChangeFeed::default(),
            looks: registry.query::<&Looks>(),
            soft_bodies: registry.query::<(Entity, &SoftBody)>(),
            waiting: Vec::new(),
        };
        // After physics writes this frame's poses and soft-body vertices, so the meshes it
        // adds are propagated in the same frame.
        let draw = SystemDesc {
            exclusive: true,
            before: vec![PROPAGATE.into()],
            ..SystemDesc::new("demo.bodies.draw", Stage::PostUpdate)
        };
        ctx.system(draw, move |w, _: &mut QueryState<()>| {
            draw_bodies(w, &mut logs)
        })?;
        Ok(())
    }
}

/// What `demo.bodies.draw` keeps between frames: its change log cursors and queries.
struct Logs {
    /// Inserts of `RigidBody`, `Character`, `RagdollPart` and `VehicleWheel`.
    drawn: [luna::luna_ecs::ChangeCursor; 4],
    /// Writes of soft-body vertices.
    vertices: luna::luna_ecs::ChangeFeed,
    looks: QueryState<&'static Looks>,
    soft_bodies: QueryState<(Entity, &'static SoftBody)>,
    /// Ragdoll parts whose body did not exist yet.
    waiting: Vec<Entity>,
}

/// Gives each new physics object without a `MeshInstance` a child entity with a mesh scaled to
/// its shape (a child, so a vehicle's wheels do not inherit its chassis' scale), and rewrites
/// the dynamic mesh of each soft body whose vertices moved.
fn draw_bodies(registry: &mut Registry, logs: &mut Logs) {
    let mut new = std::mem::take(&mut logs.waiting);
    for cursor in &mut logs.drawn {
        // shortcut: a log that dropped entries leaves those objects undrawn; it keeps four
        // entries per live entity and is read every frame, so inserts never overflow it.
        if let Some(changes) = registry.read_change_kinds(cursor) {
            new.extend(changes.filter(|c| c.1 == ChangeKind::Inserted).map(|c| c.0));
        }
    }
    let mut soft = match logs.vertices.poll(registry, |w| {
        vec![luna::luna_ecs::ChangeLogKey::Blob(
            w.register_blob(VERTICES_BLOB),
        )]
    }) {
        luna::luna_ecs::Poll::Changed(moved) => moved,
        luna::luna_ecs::Poll::Nothing => Vec::new(),
        luna::luna_ecs::Poll::Missed => {
            let mut all = Vec::new();
            logs.soft_bodies.for_each(registry, |(e, _)| all.push(e));
            all
        }
    };
    if new.is_empty() && soft.is_empty() {
        return;
    }
    let mut found = None;
    logs.looks
        .for_each(registry, |l| found = found.or(Some(*l)));
    let Some(looks) = found else {
        return;
    };

    new.sort_unstable_by_key(|e| e.to_bits());
    new.dedup();
    for e in new {
        if !registry.contains(e) || registry.get::<MeshInstance>(e).is_some() {
            continue;
        }
        let Some((mesh, material, scale)) = look_of(registry, &looks, e) else {
            if registry.get::<RagdollPart>(e).is_some() {
                logs.waiting.push(e);
            }
            continue;
        };
        let look = registry.spawn((
            Transform {
                scale,
                ..Transform::IDENTITY
            },
            MeshInstance {
                mesh: Some(mesh),
                material: Some(material),
            },
        ));
        registry
            .attach(look, e, None)
            .expect("a new entity attaches under a live one");
    }

    soft.sort_unstable_by_key(|e| e.to_bits());
    soft.dedup();
    for e in soft {
        let Ok(mesh) = soft_body_mesh(registry, e, ROPE_RADIUS) else {
            continue;
        };
        if registry.get::<DynamicMesh>(e).is_none() {
            let material = looks.cloth;
            registry.insert(e, (DynamicMesh { material },));
        }
        set_dynamic_mesh(registry, e, &mesh.vertices, &mesh.indices);
    }
}

/// The mesh, material and scale that draw `e`, or `None` when it is not a physics object the
/// demo draws or its shape is not known yet.
fn look_of(registry: &Registry, looks: &Looks, e: Entity) -> Option<(Entity, Entity, [f32; 3])> {
    if let Some(w) = registry.get::<VehicleWheel>(e) {
        let scale = [w.radius, 0.5 * w.width, w.radius];
        return Some((looks.sphere?, looks.tire?, scale));
    }
    let shape = if let Some(rb) = registry.get::<RigidBody>(e) {
        shape_of(registry, rb.shape?)?
    } else if let Some(c) = registry.get::<Character>(e) {
        shape_of(registry, c.shape?)?
    } else {
        // A ragdoll part's shape is in its ragdoll's settings: take it from the body.
        registry.get::<RagdollPart>(e)?;
        let id = entity_body(registry, e).ok()?;
        luna_physics_module::physics_of(registry)?
            .world
            .body(id)?
            .shape()
            .clone()
    };
    let (mesh, scale) = mesh_for(looks, &shape)?;
    let material = looks.materials[e.index() as usize % MATERIALS]?;
    Some((mesh, material, scale))
}

/// The mesh and scale drawing `shape`: a box, a sphere stretched over a capsule or cylinder,
/// and for other shapes a sphere (convex hulls) or box over their bounds.
fn mesh_for(looks: &Looks, shape: &ShapeRef) -> Option<(Entity, [f32; 3])> {
    Some(match ShapeDesc::of(shape) {
        Some(ShapeDesc::Box { half_extents }) => (looks.cube?, half_extents),
        Some(ShapeDesc::Sphere { radius }) => (looks.sphere?, [radius; 3]),
        Some(ShapeDesc::Capsule {
            half_height,
            radius,
        }) => (looks.sphere?, [radius, half_height + radius, radius]),
        Some(ShapeDesc::Cylinder {
            half_height,
            radius,
        }) => (looks.sphere?, [radius, half_height, radius]),
        None => {
            let b = shape.local_bounds();
            let half = (0.5 * (b.max - b.min)).to_array();
            let hull = shape.sub_type() == ShapeSubType::ConvexHull;
            (if hull { looks.sphere? } else { looks.cube? }, half)
        }
    })
}
