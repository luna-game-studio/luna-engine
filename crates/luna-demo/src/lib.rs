//! The luna demo: a field of high-poly spheres on a ground slab (those on the diagonal
//! checker-textured) next to a pyramid of boxes that two thrown balls knock over, all driven by
//! `luna.physics`, lit by a sun and colored point lights and seen through a fly camera, with the
//! agent link open. The same App runs natively (`main.rs`) and in the browser (the wasm32 `start`
//! entry).

use glam::{EulerRot, Quat, Vec3};
use luna::luna_platform;
use luna::luna_renderer::{
    Camera, DirectionalLight, Material, MeshInstance, NO_TEXTURE, PointLight, RenderAssets,
    RendererConfig, RendererModule, Transform, checker,
};
use luna::{
    AgentLink, App, Entity, Input, KeyCode, MouseButton, PlatformModule, Stage, Time, World,
};
use luna_physics_module::character::Character;
use luna_physics_module::hair::{PhysicsHairModule, hair_segments};
use luna_physics_module::luna_physics::shape::{ShapeRef, ShapeSubType};
use luna_physics_module::ragdoll::RagdollPart;
use luna_physics_module::soft::{SoftBody, soft_body_edges, soft_body_vertices};
use luna_physics_module::vehicle::{Vehicle, vehicle_wheels};
use luna_physics_module::{
    MotionType, PhysicsModule, PhysicsShapes, RigidBody, ShapeDesc, Velocity,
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

/// The demo App: platform, renderer and physics modules, the scene and the fly camera.
pub fn app(renderer: RendererConfig) -> App {
    let mut app = App::new();
    app.add_module(PlatformModule).expect("platform module");
    app.add_module(RendererModule::new(renderer))
        .expect("renderer module");
    app.add_module(PhysicsModule).expect("physics module");
    app.add_module(PhysicsHairModule)
        .expect("physics hair module");
    spawn_scene(&mut app.world);
    app.world.insert_resource(Extras(Vec::new()));
    app.world.insert_resource(DragCursor(None));
    app.schedule
        .add_system(Stage::Update, "luna_demo.fly_camera", fly_camera);
    app.schedule
        .add_system(Stage::Update, "luna_demo.draw_bodies", draw_bodies);
    app.schedule
        .add_system(Stage::PostUpdate, "luna_demo.draw_extras", draw_extras);
    app
}

/// Opens the window and runs the demo with the agent link. Natively it blocks until the window
/// closes; on wasm32 it returns and the browser drives the frames.
pub fn run() -> Result<(), luna_platform::PlatformError> {
    luna_platform::init_logging();
    let mut app = app(RendererConfig::default());
    app.add_module(agent_link()).expect("agent link module");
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
    let assets = world
        .resource_mut::<RenderAssets>()
        .expect("the renderer module inserts RenderAssets");
    let sphere = assets.add_mesh(mesh(SPHERE));
    let cube = assets.add_mesh(mesh(CUBE));
    let ground_material = assets.add_material(Material {
        base_color: [0.45, 0.45, 0.42, 1.0],
        roughness: 0.9,
        ..Material::default()
    });
    // Light and dark squares, tinted by each sphere's base color: 8 per cube face edge.
    let checker = assets.add_texture(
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
            let material = assets.add_material(Material {
                base_color: [r, g, b, 1.0],
                metallic: row as f32 / (GRID - 1) as f32,
                roughness: 0.15 + 0.7 * col as f32 / (GRID - 1) as f32,
                base_color_tex: if row == col { checker } else { NO_TEXTURE },
                ..Material::default()
            });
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
    let body_materials: Vec<u32> = palette
        .iter()
        .map(|&[r, g, b]| {
            assets.add_material(Material {
                base_color: [r, g, b, 1.0],
                roughness: 0.6,
                ..Material::default()
            })
        })
        .collect();
    let mut flat = |base_color: [f32; 3], roughness: f32| {
        let [r, g, b] = base_color;
        assets.add_material(Material {
            base_color: [r, g, b, 1.0],
            roughness,
            ..Material::default()
        })
    };
    let (cloth, hair, tire) = (
        flat([0.9, 0.85, 0.7], 0.8),
        flat([0.35, 0.2, 0.08], 0.5),
        flat([0.08, 0.08, 0.08], 0.9),
    );
    world.insert_resource(BodyMeshes {
        sphere,
        cube,
        materials: body_materials.clone(),
        cloth,
        hair,
        tire,
    });

    let shapes = world
        .resource_mut::<PhysicsShapes>()
        .expect("the physics module inserts PhysicsShapes");
    let mut shape = |desc| shapes.add_desc(desc).expect("valid demo shape");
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
                mesh: sphere,
                material,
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
            mesh: cube,
            material: ground_material,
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
                    mesh: cube,
                    material: body_materials[(level + i) as usize % body_materials.len()],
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
                mesh: sphere,
                material: body_materials[k],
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
    sphere: u32,
    cube: u32,
    materials: Vec<u32>,
    cloth: u32,
    hair: u32,
    tire: u32,
}

/// The mesh and scale drawing `shape`: a box, a sphere stretched over a capsule or cylinder,
/// and for other shapes a sphere (convex hulls) or box over their bounds.
fn mesh_for(meshes: &BodyMeshes, shape: &ShapeRef) -> (u32, [f32; 3]) {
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

/// Gives rigid bodies added without a mesh (by an agent's `physics.create_body`, say), ragdoll
/// parts and characters a sphere or cube mesh scaled to their shape.
fn draw_bodies(world: &mut World) {
    let mut bare: Vec<(Entity, u32)> = Vec::new();
    world
        .query::<(Entity, &RigidBody)>()
        .without::<MeshInstance>()
        .for_each(world, |(e, rb)| bare.push((e, rb.shape)));
    world
        .query::<(Entity, &RagdollPart)>()
        .without::<MeshInstance>()
        .for_each(world, |(e, p)| bare.push((e, p.shape)));
    world
        .query::<(Entity, &Character)>()
        .without::<MeshInstance>()
        .for_each(world, |(e, c)| bare.push((e, c.shape)));
    let (Some(meshes), Some(shapes)) = (
        world.resource::<BodyMeshes>(),
        world.resource::<PhysicsShapes>(),
    ) else {
        return;
    };
    let drawn: Vec<(Entity, MeshInstance, [f32; 3])> = bare
        .into_iter()
        .filter_map(|(e, shape)| {
            let (mesh, scale) = mesh_for(meshes, shapes.get(shape)?);
            let material = meshes.materials[e.index() as usize % meshes.materials.len()];
            Some((e, MeshInstance { mesh, material }, scale))
        })
        .collect();
    for (e, instance, scale) in drawn {
        world.insert(e, (instance,));
        if let Some(t) = world.get_mut::<Transform>(e) {
            t.scale = scale;
        }
    }
}

/// Entities drawing what has no entity of its own: soft body edges, hair strands, vehicle wheels.
struct Extras(Vec<Entity>);

/// A box of `thickness` from `a` to `b`, or none for a zero length segment.
fn segment(a: [f32; 3], b: [f32; 3], thickness: f32) -> Option<Transform> {
    let (a, b) = (Vec3::from_array(a), Vec3::from_array(b));
    let d = b - a;
    let len = d.length();
    (len > 1.0e-5).then(|| Transform {
        translation: (0.5 * (a + b)).to_array(),
        rotation: Quat::from_rotation_arc(Vec3::X, d / len).to_array(),
        scale: [0.5 * len, thickness, thickness],
    })
}

/// Draws soft bodies as thin boxes along their edges, hair as thin boxes along its strands and
/// vehicle wheels as flattened spheres, reusing a pool of entities.
fn draw_extras(world: &mut World) {
    let Some(meshes) = world.resource::<BodyMeshes>() else {
        return;
    };
    let (cube, sphere, cloth, hair, tire) = (
        meshes.cube,
        meshes.sphere,
        meshes.cloth,
        meshes.hair,
        meshes.tire,
    );
    let mut soft = Vec::new();
    world
        .query::<(Entity, &SoftBody)>()
        .for_each(world, |(e, _)| soft.push(e));
    let mut vehicles = Vec::new();
    world
        .query::<(Entity, &Vehicle)>()
        .for_each(world, |(e, _)| vehicles.push(e));
    let mut items: Vec<(MeshInstance, Transform)> = Vec::new();
    for e in soft {
        let (Ok(v), Ok(edges)) = (soft_body_vertices(world, e), soft_body_edges(world, e)) else {
            continue;
        };
        let instance = MeshInstance {
            mesh: cube,
            material: cloth,
        };
        items.extend(
            edges
                .iter()
                .filter_map(|&[a, b]| segment(v[a as usize], v[b as usize], 0.012))
                .map(|t| (instance, t)),
        );
    }
    let instance = MeshInstance {
        mesh: cube,
        material: hair,
    };
    items.extend(
        hair_segments(world)
            .into_iter()
            .filter_map(|[a, b]| segment(a, b, 0.004))
            .map(|t| (instance, t)),
    );
    for e in vehicles {
        let instance = MeshInstance {
            mesh: sphere,
            material: tire,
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
    let mut pool = world
        .remove_resource::<Extras>()
        .unwrap_or(Extras(Vec::new()));
    while pool.0.len() > items.len() {
        world.despawn(pool.0.pop().unwrap());
    }
    for (i, (instance, t)) in items.into_iter().enumerate() {
        match pool.0.get(i) {
            Some(&e) => {
                world.insert(e, (instance, t));
            }
            None => pool.0.push(world.spawn((t, instance))),
        }
    }
    world.insert_resource(pool);
}

/// The cursor position of the previous frame while a drag button was held.
struct DragCursor(Option<(f32, f32)>);

/// WASD flies along the view, dragging with the left or right button turns it, the wheel moves
/// along it. Yaw and pitch are read back from the camera's rotation each frame, so whoever else
/// sets the camera (an agent, a script) is not overridden.
fn fly_camera(world: &mut World) {
    let (Some(input), Some(time)) = (world.resource::<Input>(), world.resource::<Time>()) else {
        return;
    };
    let dragging = input.mouse_buttons.pressed(MouseButton::Left)
        || input.mouse_buttons.pressed(MouseButton::Right);
    let cursor = dragging.then_some(input.cursor).flatten();
    let last = world.resource::<DragCursor>().and_then(|c| c.0);
    let turn = match (last, cursor) {
        (Some((x0, y0)), Some((x1, y1))) => ((x1 - x0), (y1 - y0)),
        _ => (0.0, 0.0),
    };
    let key = |k| if input.keys.pressed(k) { 1.0 } else { 0.0 };
    let ahead = key(KeyCode::KeyW) - key(KeyCode::KeyS);
    let side = key(KeyCode::KeyD) - key(KeyCode::KeyA);
    let (dt, wheel) = (time.delta_secs(), input.wheel.1);
    world.insert_resource(DragCursor(cursor));

    world
        .query::<(&mut Transform, &Camera)>()
        .for_each(world, |(t, c)| {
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
