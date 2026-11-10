//! `demo.camera`: flies the active camera on the gameplay actions and the mouse.

use glam::{EulerRot, Quat, Vec3};
use luna::luna_ecs::{CORE, Time};
use luna::luna_platform_module::{Action, PLATFORM, PointerState};
use luna::luna_renderer::Camera;
use luna::luna_scene::Transform;
use luna::{Module, ModuleContext, ModuleError, ModuleManifest, QueryState};
use luna::{Registry, Stage, SystemDesc};

/// Fly speed in meters per second.
const SPEED: f32 = 8.0;
/// Meters moved along the view per wheel line.
const WHEEL_STEP: f32 = 1.0;
/// Radians turned per pixel of mouse drag.
const TURN_PER_PIXEL: f32 = 0.004;
/// Radians per second turned by a fully tilted look stick.
const TURN_RATE: f32 = 2.5;
/// Pitch stays inside ±86° so the view never flips over the pole.
const MAX_PITCH: f32 = 1.5;
/// The gameplay actions read, in the order of [`Axes`].
const ACTIONS: [&str; 8] = [
    "move_forward",
    "move_back",
    "move_left",
    "move_right",
    "look_up",
    "look_down",
    "look_left",
    "look_right",
];

/// The strength of each action of [`ACTIONS`] this frame.
type Axes = [f32; 8];

/// The `demo.camera` module.
pub struct CameraModule;

impl Module for CameraModule {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new("demo.camera", env!("CARGO_PKG_VERSION"))
            .docs_dir("crates/luna-demo/docs")
            .requires("luna.platform", "*")
            .requires("luna.renderer", "*")
    }

    fn docs(&self) -> Vec<luna::luna_app::DocFile> {
        vec![(
            "crates/luna-demo/docs/camera.luna",
            include_str!("../docs/camera.luna"),
        )]
    }

    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        let registry = ctx.registry();
        let names = ACTIONS.map(|a| registry.intern(a).0);
        let mut actions = registry.query::<&Action>();
        // Exclusive: `luna-ecs::Time` is registered by the first frame, after this module
        // loads, so its read cannot be declared yet.
        let fly = SystemDesc {
            exclusive: true,
            ..SystemDesc::new("demo.camera.fly", Stage::Update)
        };
        ctx.system(
            fly,
            move |w, cameras: &mut QueryState<(&mut Transform, &Camera)>| {
                let mut axes = Axes::default();
                actions.for_each(w, |a| {
                    if let Some(i) = names.iter().position(|&n| n == a.name) {
                        axes[i] = if a.pressed != 0 { a.strength } else { 0.0 };
                    }
                });
                fly_camera(w, cameras, axes);
            },
        )?;
        Ok(())
    }
}

/// The move actions fly along the view, the look actions and dragging with the left or right
/// button turn it, the wheel moves along it. Yaw and pitch are read back from the camera's
/// rotation each frame, so whoever else sets the camera (an agent, a script) is not overridden.
fn fly_camera(
    registry: &mut Registry,
    cameras: &mut QueryState<(&mut Transform, &Camera)>,
    axes: Axes,
) {
    let pointer = registry
        .find_singleton(PLATFORM)
        .and_then(|p| registry.get::<PointerState>(p).copied());
    let clock = registry
        .find_singleton(CORE)
        .and_then(|c| registry.get::<Time>(c).copied());
    let (Some(pointer), Some(clock)) = (pointer, clock) else {
        return;
    };
    let [forward, back, left, right, up, down, look_left, look_right] = axes;
    let dt = clock.delta as f32;
    // Left or right button.
    let dragging = pointer.buttons & 0b11 != 0;
    let (dx, dy) = if dragging {
        (pointer.dx, pointer.dy)
    } else {
        (0.0, 0.0)
    };
    let yaw = dx * TURN_PER_PIXEL + (look_right - look_left) * TURN_RATE * dt;
    let pitch = dy * TURN_PER_PIXEL + (down - up) * TURN_RATE * dt;
    let (ahead, side) = (forward - back, right - left);
    let wheel = pointer.wheel_y;

    cameras.for_each_sys(registry, |(mut t, c)| {
        // Cameras drawing into a texture (the UI's sub-viewport) stay where they are.
        if c.active == 0 || c.target.is_some() {
            return;
        }
        let mut rotation = Quat::from_array(t.rotation);
        if (yaw, pitch) != (0.0, 0.0) {
            let (y, p, _) = rotation.to_euler(EulerRot::YXZ);
            let p = (p - pitch).clamp(-MAX_PITCH, MAX_PITCH);
            rotation = Quat::from_euler(EulerRot::YXZ, y - yaw, p, 0.0);
            t.rotation = rotation.to_array();
        }
        let step = rotation * Vec3::NEG_Z * (ahead * SPEED * dt + wheel * WHEEL_STEP)
            + rotation * Vec3::X * side * SPEED * dt;
        if step != Vec3::ZERO {
            t.translation = (Vec3::from_array(t.translation) + step).to_array();
        }
    });
}
