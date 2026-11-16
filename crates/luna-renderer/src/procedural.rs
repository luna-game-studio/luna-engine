//! `luna.renderer.procedural.v1`: meshes and textures the renderer builds from a few numbers.

use luna_abi::status;
use luna_app::ApiCall;
use luna_ecs::{Entity, Registry, component};

use crate::{spawn_mesh, spawn_texture};

/// The table's name.
pub const PROCEDURAL: &str = "luna.renderer.procedural.v1";

component! {
    /// Input of `sphere`: grid cells per cube face edge, 1..=128 (0 for 16).
    #[derive(Default)]
    pub struct SphereMesh { pub subdivisions: u32 }
}

component! {
    /// Output of `sphere`: the mesh entity and its size.
    #[derive(Default)]
    pub struct MadeMesh {
        pub mesh: Option<Entity>,
        pub triangles: u32,
        pub clusters: u32,
        pub levels: u32,
    }
}

component! {
    /// Input of `checker`: edge in texels (0 for 256), squares per edge (0 for 8) and the two
    /// sRGB colors, RGBA in 0..=1 (both all zero for light and dark grey).
    #[derive(Default)]
    pub struct CheckerTexture {
        pub size: u32,
        pub cells: u32,
        pub color_a: [f32; 4],
        pub color_b: [f32; 4],
    }
}

component! {
    /// Output of `checker`: the texture entity.
    #[derive(Default)]
    pub struct MadeTexture { pub texture: Option<Entity> }
}

luna_app::api! {
    /// Typed calls into `luna.renderer.procedural.v1`.
    pub mod procedural_api = "luna.renderer.procedural.v1", minor 0 {
        0 => #[since(0)] #[thread(exclusive)] #[status(OK, INVALID, FAILED)]
            fn sphere(SphereMesh) -> MadeMesh;
        1 => #[since(0)] #[thread(exclusive)] #[status(OK, INVALID)]
            fn checker(CheckerTexture) -> MadeTexture;
    }
}

/// Spawns a unit sphere mesh of `n` subdivisions (1..=128).
pub(crate) fn make_sphere(registry: &mut Registry, n: u32) -> Result<MadeMesh, String> {
    if !(1..=128).contains(&n) {
        return Err("`subdivisions` must be 1..=128".into());
    }
    let mesh = sphere(n)?;
    Ok(MadeMesh {
        triangles: 2 * 6 * n * n,
        clusters: mesh.clusters.len() as u32,
        levels: mesh.level_count,
        mesh: Some(spawn_mesh(registry, &mesh)),
    })
}

#[cfg(not(target_arch = "wasm32"))]
fn sphere(n: u32) -> Result<luna_vgeo::VgMesh, String> {
    use luna_vgeo::builder;
    Ok(builder::build(&builder::cube_sphere(n)))
}

#[cfg(target_arch = "wasm32")]
fn sphere(_: u32) -> Result<luna_vgeo::VgMesh, String> {
    Err("building meshes needs the native mesh builder".into())
}

/// Spawns a `size` x `size` checkerboard of `cells` squares per edge in `colors` (RGBA in 0..=1).
pub(crate) fn make_checker(
    registry: &mut Registry,
    size: u32,
    cells: u32,
    colors: [[f32; 4]; 2],
) -> Result<Entity, String> {
    if !(1..=4096).contains(&size) || !(1..=size).contains(&cells) {
        return Err(format!(
            "`size` must be 1..=4096 and `cells` 1..={size}; got {size} and {cells}"
        ));
    }
    if colors.iter().flatten().any(|c| !(0.0..=1.0).contains(c)) {
        return Err("colors must be RGBA in 0..=1".into());
    }
    let to_u8 = |c: [f32; 4]| c.map(|x| (x * 255.0).round() as u8);
    let rgba = crate::checker(size, cells, colors.map(to_u8));
    Ok(spawn_texture(registry, size, size, rgba))
}

/// The light and dark grey a checker gets without colors.
pub(crate) const GREYS: [[f32; 4]; 2] = [[0.9, 0.9, 0.9, 1.0], [0.2, 0.2, 0.2, 1.0]];

pub(crate) fn serve(call: &mut ApiCall) -> i32 {
    if call.entry == 0 {
        let Ok(input) = call.input::<SphereMesh>() else {
            return status::INVALID;
        };
        let n = if input.subdivisions == 0 {
            16
        } else {
            input.subdivisions
        };
        if !(1..=128).contains(&n) {
            return status::INVALID;
        }
        let Some(registry) = call.registry.write() else {
            return status::WRONG_PHASE;
        };
        match make_sphere(registry, n) {
            Ok(made) => call.output(&made),
            Err(_) => status::FAILED,
        }
    } else {
        let Ok(c) = call.input::<CheckerTexture>() else {
            return status::INVALID;
        };
        let or = |v: u32, default: u32| if v == 0 { default } else { v };
        let colors = match [c.color_a, c.color_b] {
            colors if colors != [[0.0; 4]; 2] => colors,
            _ => GREYS,
        };
        let Some(registry) = call.registry.write() else {
            return status::WRONG_PHASE;
        };
        match make_checker(registry, or(c.size, 256), or(c.cells, 8), colors) {
            Ok(e) => call.output(&MadeTexture { texture: Some(e) }),
            Err(_) => status::INVALID,
        }
    }
}
