//! The luna demo: a field of high-poly spheres on a ground slab (those on the diagonal
//! checker-textured) next to a pyramid of boxes that two thrown balls knock over, all driven by
//! `luna.physics`, lit by a sun and colored point lights and seen through a fly camera, with the
//! agent link open. The same App runs natively (`main.rs`) and in the browser (the wasm32 `start`
//! entry).

use glam::{EulerRot, Quat, Vec3};
use luna::luna_platform;
use luna::luna_platform_module::{PLATFORM, PointerState, key_held};
use luna::luna_renderer::{
    Camera, DirectionalLight, DynamicMesh, Material, MeshInstance, PointLight, RendererConfig,
    RendererModule, checker, set_dynamic_mesh, spawn_mesh, spawn_texture,
};
use luna::luna_scene::{PROPAGATE, Transform};
use luna::{
    AgentLink, App, Entity, KeyCode, Module, ModuleContext, ModuleError, ModuleManifest,
    PlatformModule, QueryState, Stage, SystemDesc, World,
};
use luna_physics_module::character::Character;
use luna_physics_module::hair::PhysicsHairModule;
use luna_physics_module::luna_physics::shape::{ShapeRef, ShapeSubType};
use luna_physics_module::ragdoll::RagdollPart;
use luna_physics_module::soft::{SoftBody, soft_body_mesh};
use luna_physics_module::vehicle::{Vehicle, vehicle_wheels};
use luna_physics_module::{
    MotionType, Physics, PhysicsModule, RigidBody, ShapeDesc, Velocity, entity_body, shape_of,
};
use luna_vgeo::VgMesh;

/// A unit cube sphere with 196,608 triangles, cooked by `build.rs`.
const SPHERE: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/sphere.lvgm"));
/// The cube (-1, -1, -1)..(1, 1, 1), cooked by `build.rs`.
const CUBE: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/cube.lvgm"));

/// Spheres per row and column of the grid.
const GRID: i32 = 5;
const SPACING: f32 = 3.0;
/// Boxes along the bottom row of the pyramid.
const PYRAMID_BASE: i32 = 7;
/// Where the pyramid's bottom row is centered.
const PYRAMID_AT: [f32; 3] = [0.0, 0.0, -10.0];
/// Fly speed in meters per second.
const SPEED: f32 = 8.0;
/// Meters moved along the view per wheel line.
const WHEEL_STEP: f32 = 1.0;
/// Radians turned per pixel of mouse drag.
const TURN_PER_PIXEL: f32 = 0.004;
/// Pitch stays inside ±86° so the view never flips over the pole.
const MAX_PITCH: f32 = 1.5;

/// The demo App: platform, scene, renderer and physics modules, the scene and the fly camera.
pub fn app(renderer: RendererConfig) -> App {
    let mut app = App::new();
    app.add_module(PlatformModule).expect("platform module");
    app.add_module(luna::luna_scene::SceneModule)
        .expect("luna.scene module");
    app.add_module(RendererModule::new(renderer))
        .expect("renderer module");
    app.add_module(PhysicsModule).expect("physics module");
    app.add_module(PhysicsHairModule)
        .expect("physics hair module");
    app.add_module(SceneModule).expect("demo scene module");
    app
}

/// `demo.scene`: spawns the scene on its first load, flies the camera, and draws physics
/// objects that come without a mesh of their own.
pub struct SceneModule;

impl Module for SceneModule {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new("demo.scene", env!("CARGO_PKG_VERSION"))
            .docs_dir("crates/luna-demo/docs")
            .requires("luna.renderer", "*")
            .requires("luna.physics", "*")
    }

    fn docs(&self) -> Vec<luna::luna_app::DocFile> {
        vec![(
            "crates/luna-demo/docs/demo.toml",
            include_str!("../docs/demo.toml"),
        )]
    }

    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        let world = ctx.world();
        if world.resource::<BodyMeshes>().is_none() {
            spawn_scene(world);
            world.insert_resource(Extras::default());
        }
        let mut bare = (
            world
                .query::<(Entity, &RigidBody)>()
                .without::<MeshInstance>(),
            world
                .query::<(Entity, &RagdollPart)>()
                .without::<MeshInstance>(),
            world
                .query::<(Entity, &Character)>()
                .without::<MeshInstance>(),
        );
        let mut drawn = (
            world.query::<(Entity, &SoftBody)>(),
            world.query::<(Entity, &Vehicle)>(),
        );
        let camera = SystemDesc {
            exclusive: true,
            ..SystemDesc::new("demo.scene.fly_camera", Stage::Update)
        };
        ctx.system(camera, fly_camera)?;
        // After physics writes this frame's poses and soft-body vertices; the wheels it moves
        // are propagated in the same frame.
        let draw = SystemDesc {
            exclusive: true,
            before: vec![PROPAGATE.into()],
            ..SystemDesc::new("demo.scene.draw", Stage::PostUpdate)
        };
        ctx.system(draw, move |w, _: &mut QueryState<()>| {
            draw_bodies(w, &mut bare);
            draw_extras(w, &mut drawn);
        })?;
        Ok(())
    }
}

/// Opens the window and runs the demo with the agent link, natively also with the docs server
/// unless the environment turns it off. Natively it blocks until the window closes; on wasm32 it
/// returns and the browser drives the frames.
pub fn run() -> Result<(), luna_platform::PlatformError> {
    luna_platform::init_logging();
    let mut app = app(RendererConfig::default());
    app.add_module(agent_link()).expect("agent link module");
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(docs) = luna_docs_http::DocsHttp::from_env() {
        app.add_module(docs).expect("docs server module");
    }
    luna::run(app)
}

/// Natively the port comes from `LUNA_MCP_PORT`; in the browser from the page's `?luna_mcp=`.
fn agent_link() -> AgentLink {
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(port) = std::env::var("LUNA_MCP_PORT")
        .ok()
        .and_then(|p| p.parse().ok())
    {
        return AgentLink { port };
    }
    AgentLink::default()
}

#[cfg(target_arch = "wasm32")]
#[wasm_bindgen::prelude::wasm_bindgen(start)]
pub fn start() -> Result<(), wasm_bindgen::JsValue> {
    run().map_err(|e| wasm_bindgen::JsValue::from_str(&e.to_string()))
}

fn mesh(bytes: &[u8]) -> VgMesh {
    VgMesh::from_bytes(bytes).expect("meshes cooked by build.rs are valid")
}

fn spawn_scene(world: &mut World) {
    let sphere = spawn_mesh(world, &mesh(SPHERE));
    let cube = spawn_mesh(world, &mesh(CUBE));
    let ground_material = world.spawn((Material {
        base_color: [0.45, 0.45, 0.42, 1.0],
        roughness: 0.9,
        ..Material::default()
    },));
    // Light and dark squares, tinted by each sphere's base color: 8 per cube face edge.
    let checker = spawn_texture(
        world,
        256,
        256,
        checker(256, 8, [[240, 240, 240, 255], [70, 70, 70, 255]]),
    );
    let palette = [
        [0.85, 0.20, 0.15],
        [0.95, 0.65, 0.15],
        [0.25, 0.70, 0.30],
        [0.20, 0.45, 0.90],
        [0.65, 0.30, 0.80],
    ];
    let mut spheres = vec![];
    for row in 0..GRID {
        for col in 0..GRID {
            let [r, g, b] = palette[((row + col) % GRID) as usize];
            let material = world.spawn((Material {
                base_color: [r, g, b, 1.0],
                metallic: row as f32 / (GRID - 1) as f32,
                roughness: 0.15 + 0.7 * col as f32 / (GRID - 1) as f32,
                base_color_tex: (row == col).then_some(checker),
                ..Material::default()
            },));
            let half = (GRID - 1) as f32 / 2.0;
            let at = [
                (col as f32 - half) * SPACING,
                1.0,
                (row as f32 - half) * SPACING,
            ];
            spheres.push((Transform::from_translation(at), material));
        }
    }

    // Materials for the pyramid and for bodies agents add (`draw_bodies`).
    let body_materials: Vec<Entity> = palette
        .iter()
        .map(|&[r, g, b]| {
            world.spawn((Material {
                base_color: [r, g, b, 1.0],
                roughness: 0.6,
                ..Material::default()
            },))
        })
        .collect();
    let mut flat = |base_color: [f32; 3], roughness: f32| {
        let [r, g, b] = base_color;
        world.spawn((Material {
            base_color: [r, g, b, 1.0],
            roughness,
            ..Material::default()
        },))
    };
    let (cloth, tire) = (flat([0.9, 0.85, 0.7], 0.8), flat([0.08, 0.08, 0.08], 0.9));
    world.insert_resource(BodyMeshes {
        sphere,
        cube,
        materials: body_materials.clone(),
        cloth,
        tire,
    });

    let mut shape = |desc: ShapeDesc| desc.spawn(world).expect("valid demo shape");
    let ground_shape = shape(ShapeDesc::Box {
        half_extents: [40.0, 0.5, 40.0],
    });
    let unit_ball = shape(ShapeDesc::Sphere { radius: 1.0 });
    let brick = shape(ShapeDesc::Box {
        half_extents: [0.5; 3],
    });
    let ball = shape(ShapeDesc::Sphere { radius: 0.5 });

    for (transform, material) in spheres {
        world.spawn((
            transform,
            MeshInstance {
                mesh: Some(sphere),
                material: Some(material),
            },
            RigidBody::new(unit_ball, MotionType::Dynamic),
        ));
    }
    world.spawn((
        Transform {
            translation: [0.0, -0.5, 0.0],
            scale: [40.0, 0.5, 40.0],
            ..Transform::IDENTITY
        },
        MeshInstance {
            mesh: Some(cube),
            material: Some(ground_material),
        },
        RigidBody::new(ground_shape, MotionType::Static),
    ));
    for level in 0..PYRAMID_BASE {
        let row = PYRAMID_BASE - level;
        for i in 0..row {
            let x = i as f32 - (row - 1) as f32 / 2.0;
            let at = [
                PYRAMID_AT[0] + x,
                PYRAMID_AT[1] + 0.5 + level as f32,
                PYRAMID_AT[2],
            ];
            world.spawn((
                Transform {
                    scale: [0.5; 3],
                    ..Transform::from_translation(at)
                },
                MeshInstance {
                    mesh: Some(cube),
                    material: Some(body_materials[(level + i) as usize % body_materials.len()]),
                },
                RigidBody::new(brick, MotionType::Dynamic),
            ));
        }
    }
    // Two fast, heavy balls (swept, so they cannot tunnel) are thrown into the pyramid's sides.
    let throws = [
        ([-9.0, 5.0, -10.0], [12.0, 1.0, 0.0]),
        ([9.0, 3.5, -10.2], [-12.0, 2.0, 0.0]),
    ];
    for (k, (at, linear)) in throws.into_iter().enumerate() {
        world.spawn((
            Transform {
                scale: [0.5; 3],
                ..Transform::from_translation(at)
            },
            MeshInstance {
                mesh: Some(sphere),
                material: Some(body_materials[k]),
            },
            RigidBody {
                motion_quality: 1,
                mass: 5000.0,
                ..RigidBody::new(ball, MotionType::Dynamic)
            },
            Velocity {
                linear,
                angular: [0.0; 3],
            },
        ));
    }
    world.spawn((DirectionalLight {
        direction: Vec3::new(-0.4, -1.0, -0.6).normalize().to_array(),
        color: [1.0, 0.95, 0.85],
        illuminance: 2.5,
    },));
    let lights = [
        ([-1.5, 2.0, -1.5], [1.0, 0.3, 0.2]),
        ([1.5, 2.0, -1.5], [0.2, 1.0, 0.4]),
        ([-1.5, 2.0, 1.5], [0.3, 0.5, 1.0]),
        ([1.5, 2.0, 1.5], [1.0, 0.8, 0.4]),
    ];
    for (at, color) in lights {
        world.spawn((
            Transform::from_translation(at),
            PointLight {
                color,
                intensity: 6.0,
                range: 6.0,
            },
        ));
    }
    let eye = Vec3::new(0.0, 7.0, 15.0);
    let look = Vec3::new(0.0, 1.5, -3.0) - eye;
    let pitch = look.y.atan2(look.x.hypot(look.z));
    world.spawn((
        Transform {
            translation: eye.to_array(),
            rotation: Quat::from_euler(EulerRot::YXZ, 0.0, pitch, 0.0).to_array(),
            scale: [1.0; 3],
        },
        Camera::default(),
    ));
}

/// Meshes and materials for drawing physics objects that come without a `MeshInstance`.
struct BodyMeshes {
    sphere: Entity,
    cube: Entity,
    materials: Vec<Entity>,
    cloth: Entity,
    tire: Entity,
}

/// The mesh and scale drawing `shape`: a box, a sphere stretched over a capsule or cylinder,
/// and for other shapes a sphere (convex hulls) or box over their bounds.
fn mesh_for(meshes: &BodyMeshes, shape: &ShapeRef) -> (Entity, [f32; 3]) {
    match ShapeDesc::of(shape) {
        Some(ShapeDesc::Box { half_extents }) => (meshes.cube, half_extents),
        Some(ShapeDesc::Sphere { radius }) => (meshes.sphere, [radius; 3]),
        Some(ShapeDesc::Capsule {
            half_height,
            radius,
        }) => (meshes.sphere, [radius, half_height + radius, radius]),
        Some(ShapeDesc::Cylinder {
            half_height,
            radius,
        }) => (meshes.sphere, [radius, half_height, radius]),
        None => {
            let b = shape.local_bounds();
            let half = (0.5 * (b.max - b.min)).to_array();
            let hull = shape.sub_type() == ShapeSubType::ConvexHull;
            (if hull { meshes.sphere } else { meshes.cube }, half)
        }
    }
}

/// Gives rigid bodies added without a mesh (by an agent's `physics.body.create`, say), ragdoll
/// parts and characters a sphere or cube mesh scaled to their shape.
type BareQueries = (
    QueryState<(Entity, &'static RigidBody)>,
    QueryState<(Entity, &'static RagdollPart)>,
    QueryState<(Entity, &'static Character)>,
);

fn draw_bodies(world: &mut World, (bodies, parts, characters): &mut BareQueries) {
    let mut bare: Vec<(Entity, Option<Entity>)> = Vec::new();
    let mut bare_parts: Vec<Entity> = Vec::new();
    bodies.for_each(world, |(e, rb)| bare.push((e, rb.shape)));
    parts.for_each(world, |(e, _)| bare_parts.push(e));
    characters.for_each(world, |(e, c)| bare.push((e, c.shape)));
    let Some(meshes) = world.resource::<BodyMeshes>() else {
        return;
    };
    // A ragdoll part's shape is in its ragdoll's settings: take it from the body.
    let part_shape = |e: Entity| {
        let id = entity_body(world, e).ok()?;
        Some(world.resource::<Physics>()?.world.body(id)?.shape().clone())
    };
    let shapes: Vec<(Entity, ShapeRef)> = bare
        .into_iter()
        .filter_map(|(e, shape)| Some((e, shape_of(world, shape?)?)))
        .chain(
            bare_parts
                .into_iter()
                .filter_map(|e| Some((e, part_shape(e)?))),
        )
        .collect();
    let drawn: Vec<(Entity, MeshInstance, [f32; 3])> = shapes
        .into_iter()
        .map(|(e, shape)| {
            let (mesh, scale) = mesh_for(meshes, &shape);
            let material = meshes.materials[e.index() as usize % meshes.materials.len()];
            let (mesh, material) = (Some(mesh), Some(material));
            (e, MeshInstance { mesh, material }, scale)
        })
        .collect();
    for (e, instance, scale) in drawn {
        world.insert(e, (instance,));
        if let Some(t) = world.get_mut::<Transform>(e) {
            t.scale = scale;
        }
    }
}

/// What draws vehicle wheels: a pool of entities.
#[derive(Default)]
struct Extras {
    wheels: Vec<Entity>,
}

/// Radius of the tube a rope is drawn as.
const ROPE_RADIUS: f32 = 0.03;

/// Draws soft bodies as lit dynamic meshes from their faces (ropes as tubes): each soft body
/// entity gets a `DynamicMesh`, rewritten every frame. Vehicle wheels are flattened spheres from
/// a pool of entities. (The renderer draws hair from its GPU buffers.)
type ExtraQueries = (
    QueryState<(Entity, &'static SoftBody)>,
    QueryState<(Entity, &'static Vehicle)>,
);

fn draw_extras(world: &mut World, (soft_bodies, vehicle_bodies): &mut ExtraQueries) {
    let Some(meshes) = world.resource::<BodyMeshes>() else {
        return;
    };
    let (sphere, cloth, tire) = (meshes.sphere, meshes.cloth, meshes.tire);
    let mut soft = Vec::new();
    soft_bodies.for_each(world, |(e, _)| soft.push(e));
    let mut vehicles = Vec::new();
    vehicle_bodies.for_each(world, |(e, _)| vehicles.push(e));
    let mut extras = world.remove_resource::<Extras>().unwrap_or_default();
    for e in soft {
        let Ok(mesh) = soft_body_mesh(world, e, ROPE_RADIUS) else {
            continue;
        };
        if world.get::<DynamicMesh>(e).is_none() {
            let material = Some(cloth);
            world.insert(e, (DynamicMesh { material },));
        }
        set_dynamic_mesh(world, e, &mesh.vertices, &mesh.indices);
    }
    let mut items: Vec<(MeshInstance, Transform)> = Vec::new();
    for e in vehicles {
        let instance = MeshInstance {
            mesh: Some(sphere),
            material: Some(tire),
        };
        for w in vehicle_wheels(world, e).unwrap_or_default() {
            let t = Transform {
                translation: w.position,
                rotation: w.rotation,
                scale: [w.radius, 0.5 * w.width, w.radius],
            };
            items.push((instance, t));
        }
    }
    let pool = &mut extras.wheels;
    while pool.len() > items.len() {
        world.despawn(pool.pop().unwrap());
    }
    for (i, (instance, t)) in items.into_iter().enumerate() {
        match pool.get(i) {
            Some(&e) => {
                world.insert(e, (instance, t));
            }
            None => pool.push(world.spawn((t, instance))),
        }
    }
    world.insert_resource(extras);
}

/// WASD flies along the view, dragging with the left or right button turns it, the wheel moves
/// along it. Yaw and pitch are read back from the camera's rotation each frame, so whoever else
/// sets the camera (an agent, a script) is not overridden.
fn fly_camera(world: &mut World, cameras: &mut QueryState<(&mut Transform, &Camera)>) {
    let pointer = world
        .find_singleton(PLATFORM)
        .and_then(|p| world.get::<PointerState>(p).copied());
    let clock = world
        .find_singleton(luna::luna_ecs::CORE)
        .and_then(|c| world.get::<luna::luna_ecs::Time>(c).copied());
    let (Some(pointer), Some(clock)) = (pointer, clock) else {
        return;
    };
    // Left or right button.
    let dragging = pointer.buttons & 0b11 != 0;
    let turn = if dragging {
        (pointer.dx, pointer.dy)
    } else {
        (0.0, 0.0)
    };
    let key = |k| if key_held(world, k) { 1.0 } else { 0.0 };
    let ahead = key(KeyCode::KeyW) - key(KeyCode::KeyS);
    let side = key(KeyCode::KeyD) - key(KeyCode::KeyA);
    let (dt, wheel) = (clock.delta as f32, pointer.wheel_y);

    cameras.for_each_sys(world, |(mut t, c)| {
        if c.active == 0 {
            return;
        }
        let mut rotation = Quat::from_array(t.rotation);
        if turn != (0.0, 0.0) {
            let (yaw, pitch, _) = rotation.to_euler(EulerRot::YXZ);
            let yaw = yaw - turn.0 * TURN_PER_PIXEL;
            let pitch = (pitch - turn.1 * TURN_PER_PIXEL).clamp(-MAX_PITCH, MAX_PITCH);
            rotation = Quat::from_euler(EulerRot::YXZ, yaw, pitch, 0.0);
            t.rotation = rotation.to_array();
        }
        let step = rotation * Vec3::NEG_Z * (ahead * SPEED * dt + wheel * WHEEL_STEP)
            + rotation * Vec3::X * side * SPEED * dt;
        if step != Vec3::ZERO {
            t.translation = (Vec3::from_array(t.translation) + step).to_array();
        }
    });
}
