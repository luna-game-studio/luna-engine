//! Shared by the GPU tests: devices for every backend, a physics world and hair builders.
#![allow(dead_code)]

use std::sync::{Arc, Mutex};

use glam::{Mat4, Quat, Vec3};
use luna_physics::layers::{
    BroadPhaseLayer, BroadPhaseLayerInterfaceTable, ObjectLayer, ObjectLayerPairFilterTable,
    ObjectVsBroadPhaseLayerFilterTable,
};
use luna_physics::math::{RVec3, Vec3A};
use luna_physics::shape::{ConvexHullShapeSettings, ShapeRef, ShapeSettings};
use luna_physics::world::PhysicsWorld;
use luna_physics_hair::*;
use luna_rhi::{Device, RhiError};

pub const NON_MOVING: ObjectLayer = 0;
pub const MOVING: ObjectLayer = 1;
pub const SENSOR: ObjectLayer = 2;

static ERRORS: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Collects error-level log records: the Vulkan backend reports validation errors through them.
struct ErrorLog;

impl log::Log for ErrorLog {
    fn enabled(&self, metadata: &log::Metadata) -> bool {
        metadata.level() <= log::Level::Error
    }
    fn log(&self, record: &log::Record) {
        if self.enabled(record.metadata()) {
            eprintln!("{}: {}", record.level(), record.args());
            ERRORS.lock().unwrap().push(record.args().to_string());
        }
    }
    fn flush(&self) {}
}

static LOGGER: ErrorLog = ErrorLog;

/// Runs `test` on every GPU backend there is a device for: wgpu with WebGPU limits, and the
/// Vulkan backend when built with the `vulkan` feature. Prints a skip message per missing device.
/// Tests run one at a time (devices created on parallel threads crash some Vulkan loaders), and
/// a test that logged Vulkan validation errors fails.
pub fn on_gpus(test: impl Fn(&mut Device, &HairShaders)) {
    static GPU: Mutex<()> = Mutex::new(());
    let _guard = GPU.lock().unwrap_or_else(|e| e.into_inner());
    let _ = log::set_logger(&LOGGER).map(|()| log::set_max_level(log::LevelFilter::Error));
    ERRORS.lock().unwrap().clear();

    #[cfg_attr(not(feature = "vulkan"), allow(unused_mut))]
    let mut devices: Vec<(&str, Result<Device, RhiError>)> =
        vec![("wgpu", pollster::block_on(Device::webgpu()))];
    #[cfg(feature = "vulkan")]
    devices.push(("vulkan", Device::vulkan()));
    for (name, device) in devices {
        match device {
            Ok(mut device) => {
                println!("{name}: {}", device.capabilities().adapter_name);
                let shaders = HairShaders::new(&mut device).expect("hair shaders compile");
                test(&mut device, &shaders);
                drop(device);
                let errors = std::mem::take(&mut *ERRORS.lock().unwrap());
                assert!(errors.is_empty(), "{name} logged errors: {errors:#?}");
            }
            Err(RhiError::NoAdapter) => println!("skipping {name}: no adapter"),
            Err(e) => panic!("{name}: device creation failed: {e}"),
        }
    }
}

/// An empty world where MOVING collides with everything, NON_MOVING and SENSOR only with MOVING.
pub fn world() -> PhysicsWorld {
    let mut pairs = ObjectLayerPairFilterTable::new(3);
    pairs.enable_collision(MOVING, MOVING);
    pairs.enable_collision(MOVING, NON_MOVING);
    pairs.enable_collision(MOVING, SENSOR);
    let mut bp = BroadPhaseLayerInterfaceTable::new(3, 3);
    bp.map_object_to_broad_phase_layer(NON_MOVING, BroadPhaseLayer(0));
    bp.map_object_to_broad_phase_layer(MOVING, BroadPhaseLayer(1));
    bp.map_object_to_broad_phase_layer(SENSOR, BroadPhaseLayer(2));
    let obj_vs_bp = ObjectVsBroadPhaseLayerFilterTable::new(&bp, 3, &pairs, 3);
    PhysicsWorld::new(64, bp, obj_vs_bp, pairs)
}

/// A soft material that simulates all strands and doesn't pull them towards the modeled pose.
pub fn soft_material() -> Material {
    Material {
        simulation_strands_fraction: 1.0,
        global_pose: Gradient::constant(0.0),
        gravity_factor: Gradient::constant(1.0),
        bend_compliance: 1.0e-4,
        ..Material::default()
    }
}

/// A straight strand starting at `root` with a fixed root.
pub fn add_strand(
    vertices: &mut Vec<SVertex>,
    strands: &mut Vec<SStrand>,
    root: Vec3,
    delta: Vec3,
    count: u32,
    material: u32,
) {
    let start = vertices.len() as u32;
    for i in 0..count {
        let inv_mass = if i == 0 { 0.0 } else { 1.0 };
        vertices.push(SVertex::new(root + i as f32 * delta, inv_mass));
    }
    strands.push(SStrand::new(start, start + count, material));
}

/// Settings split into simulated and render strands and initialized (not yet on the GPU).
pub fn create_settings(
    vertices: &[SVertex],
    strands: &[SStrand],
    materials: Vec<Material>,
    configure: impl FnOnce(&mut HairSettings),
) -> HairSettings {
    let mut settings = HairSettings {
        materials,
        ..HairSettings::default()
    };
    configure(&mut settings);
    settings.init_render_and_simulation_strands(vertices, strands);
    settings.init();
    settings
}

/// One horizontal strand along +X from the origin.
pub fn horizontal_strand(
    material: Material,
    count: u32,
    spacing: f32,
    configure: impl FnOnce(&mut HairSettings),
) -> HairSettings {
    let mut vertices = Vec::new();
    let mut strands = Vec::new();
    add_strand(
        &mut vertices,
        &mut strands,
        Vec3::ZERO,
        Vec3::new(spacing, 0.0, 0.0),
        count,
        0,
    );
    create_settings(&vertices, &strands, vec![material], configure)
}

/// Uploads the settings and creates an initialized hair at `position`.
pub fn new_hair(
    device: &mut Device,
    mut settings: HairSettings,
    position: RVec3,
    rotation: Quat,
) -> Hair {
    settings.init_compute(device).unwrap();
    hair_for(device, Arc::new(settings), position, rotation)
}

pub fn hair_for(
    device: &mut Device,
    settings: Arc<HairSettings>,
    position: RVec3,
    rotation: Quat,
) -> Hair {
    let mut hair = Hair::new(settings, position, rotation, MOVING);
    hair.init(device).unwrap();
    hair
}

/// One update, then a read back.
pub fn update(
    hair: &mut Hair,
    device: &mut Device,
    shaders: &HairShaders,
    world: &PhysicsWorld,
    dt: f32,
) {
    hair.update(dt, &Mat4::IDENTITY, None, world, shaders, device)
        .unwrap();
    hair.read_back_gpu_state(device).unwrap();
}

/// `time` seconds of 60 Hz updates, then a read back.
pub fn simulate(
    hair: &mut Hair,
    device: &mut Device,
    shaders: &HairShaders,
    world: &PhysicsWorld,
    time: f32,
) {
    let dt = 1.0 / 60.0;
    for _ in 0..(time / dt).round() as u32 {
        hair.update(dt, &Mat4::IDENTITY, None, world, shaders, device)
            .unwrap();
    }
    hair.read_back_gpu_state(device).unwrap();
}

/// Length of the polyline of a simulated strand as simulated.
pub fn strand_length(hair: &Hair, strand: &SStrand) -> f32 {
    let p = hair.positions();
    (strand.start_vtx + 1..strand.end_vtx)
        .map(|v| (p[v as usize] - p[v as usize - 1]).length())
        .sum()
}

/// A box as a convex hull of its 8 corners, centered at the origin.
pub fn box_hull(half_extent: Vec3A) -> ShapeRef {
    let mut points = Vec::new();
    for x in [-1.0, 1.0] {
        for y in [-1.0, 1.0] {
            for z in [-1.0, 1.0] {
                points.push(half_extent * Vec3A::new(x, y, z));
            }
        }
    }
    ConvexHullShapeSettings::new(points).create().unwrap()
}

#[track_caller]
pub fn assert_near(a: Vec3, b: Vec3, tol: f32) {
    assert!((a - b).length() <= tol, "{a} vs {b} (tolerance {tol})");
}

#[track_caller]
pub fn assert_approx(a: f32, b: f32, tol: f32) {
    assert!((a - b).abs() <= tol, "{a} vs {b} (tolerance {tol})");
}
