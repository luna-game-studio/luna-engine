//! The `luna.render_import` module: the `luna.assets` importers of renderer assets, OBJ meshes
//! built into virtual geometry, cooked LVGM meshes taken as they are and PNG images decoded to
//! RGBA8 textures, with the settings components of the OBJ and PNG importers.

use luna_abi::status;
use luna_app::{ApiCall, Module, ModuleContext, ModuleError, ModuleManifest};
use luna_ecs::{Component, Entity, World, component};
use luna_scene::{Import, ImporterName, SOURCE_BLOB, importer_api};

use crate::{MESH_BLOB, Mesh, PIXELS_BLOB, RENDERER, Texture};

/// Name of the import module.
pub const RENDER_IMPORT: &str = "luna.render_import";
/// The `.obj` importer's table.
pub const MESH_IMPORTER: &str = "luna.render_import.mesh.v2";
/// The `.lvgm` importer's table.
pub const LVGM_IMPORTER: &str = "luna.render_import.lvgm.v2";
/// The `.png` importer's table.
pub const IMAGE_IMPORTER: &str = "luna.render_import.image.v2";
/// Raising an importer's version makes the assets it imported import again.
pub const MESH_IMPORTER_VERSION: u32 = 1;
pub const IMAGE_IMPORTER_VERSION: u32 = 1;
pub const LVGM_IMPORTER_VERSION: u32 = 1;

component! {
    /// The PNG importer's settings: `max_size` (0 for no limit) halves the image until neither
    /// side exceeds it, `flip_y` turns the rows upside down (for tools that write them bottom to
    /// top).
    #[derive(Default)]
    pub struct ImageImport {
        #[unit(px)]
        pub max_size: u32,
        pub flip_y: bool,
    }
}

component! {
    /// The OBJ importer's settings: `scale` multiplies the positions (0.01 for a file exported in
    /// centimetres).
    pub struct MeshImport { pub scale: f32 }
}

impl Default for MeshImport {
    fn default() -> Self {
        MeshImport { scale: 1.0 }
    }
}

/// The `luna.render_import` static module.
pub struct RenderImportModule;

#[cfg(feature = "module")]
impl Module for RenderImportModule {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new(RENDER_IMPORT, env!("CARGO_PKG_VERSION"))
            .docs_dir("crates/luna-renderer/docs")
            // The renderer owns the mesh and texture components the importers write.
            .requires(RENDERER, "*")
            .contract_components(&[ImageImport::NAME, MeshImport::NAME])
            .provides_api(MESH_IMPORTER, 0)
            .provides_api(IMAGE_IMPORTER, 0)
            .provides_api(LVGM_IMPORTER, 0)
            .uses_api(importer_api::NAME, 0)
    }

    fn docs(&self) -> Vec<luna_app::DocFile> {
        vec![(
            "crates/luna-renderer/docs/import.luna",
            include_str!("../docs/import.luna"),
        )]
    }

    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        ctx.provide_api(
            include_str!("../api/luna.render_import.mesh.v2.luna"),
            import_mesh,
        )?;
        ctx.provide_api(
            include_str!("../api/luna.render_import.image.v2.luna"),
            import_image,
        )?;
        ctx.provide_api(
            include_str!("../api/luna.render_import.lvgm.v2.luna"),
            import_lvgm,
        )?;
        let registry = ctx.api(importer_api::NAME)?;
        let world = ctx.world();
        world.register::<ImageImport>();
        world.register::<MeshImport>();
        for (extension, table, version, settings) in [
            (
                "obj",
                MESH_IMPORTER,
                MESH_IMPORTER_VERSION,
                Some(MeshImport::NAME),
            ),
            (
                "png",
                IMAGE_IMPORTER,
                IMAGE_IMPORTER_VERSION,
                Some(ImageImport::NAME),
            ),
            ("lvgm", LVGM_IMPORTER, LVGM_IMPORTER_VERSION, None),
        ] {
            let name = ImporterName {
                extension: world.intern(extension).0,
                importer: world.intern(table).0,
                version,
                settings: settings.map_or(u32::MAX, |s| world.intern(s).0),
            };
            importer_api::register(&registry, &mut *world, &name).map_err(|s| {
                ModuleError::Failed(format!("registering the `.{extension}` importer: {s}"))
            })?;
        }
        Ok(())
    }
}

/// The World, the asset entity, the source bytes and the settings entity of an importer call.
type Call<'a> = (&'a mut World, Entity, Vec<u8>, Option<Entity>);

fn source<'a>(call: &'a mut ApiCall) -> Result<Call<'a>, i32> {
    let Ok(Import {
        asset: Some(asset),
        source: Some(source),
        settings,
    }) = call.input::<Import>()
    else {
        return Err(status::INVALID);
    };
    let w = call.world.write().ok_or(status::WRONG_PHASE)?;
    let blob = w.register_blob(SOURCE_BLOB);
    let bytes = w.blob(source, blob).ok_or(status::NOT_FOUND)?.to_vec();
    Ok((w, asset, bytes, settings))
}

/// The settings component `T` on `settings`, else its default.
fn settings<T: Component + Default + Copy>(w: &World, settings: Option<Entity>) -> T {
    settings
        .and_then(|s| w.get::<T>(s).copied())
        .unwrap_or_default()
}

fn import_mesh(call: &mut ApiCall) -> i32 {
    let (w, asset, bytes, with) = match source(call) {
        Ok(s) => s,
        Err(s) => return s,
    };
    #[cfg(not(target_arch = "wasm32"))]
    {
        let Some(mut mesh) = std::str::from_utf8(&bytes)
            .ok()
            .and_then(|text| luna_vgeo::obj::parse(text).ok())
        else {
            return status::INVALID;
        };
        let scale = settings::<MeshImport>(w, with).scale;
        for p in &mut mesh.positions {
            *p = p.map(|x| x * scale);
        }
        let blob = w.register_blob(MESH_BLOB);
        w.insert(asset, (Mesh {},));
        w.set_blob(asset, blob, luna_vgeo::builder::build(&mesh).to_bytes());
        status::OK
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = (w, asset, bytes, with, MESH_BLOB, Mesh {});
        status::FAILED
    }
}

fn import_lvgm(call: &mut ApiCall) -> i32 {
    let (w, asset, bytes, _) = match source(call) {
        Ok(s) => s,
        Err(s) => return s,
    };
    if luna_vgeo::VgMesh::from_bytes(&bytes).is_err() {
        return status::INVALID;
    }
    let blob = w.register_blob(MESH_BLOB);
    w.insert(asset, (Mesh {},));
    w.set_blob(asset, blob, bytes);
    status::OK
}

fn import_image(call: &mut ApiCall) -> i32 {
    let (w, asset, bytes, with) = match source(call) {
        Ok(s) => s,
        Err(s) => return s,
    };
    let Some((mut width, mut height, mut rgba)) = decode_png(&bytes) else {
        return status::INVALID;
    };
    let s = settings::<ImageImport>(w, with);
    if s.flip_y {
        let rows: Vec<&[u8]> = rgba.chunks_exact(width as usize * 4).rev().collect();
        rgba = rows.concat();
    }
    // shortcut: halving can land well below `max_size` (3000 texels with 1024 gives 750); scale
    // to the exact size when a project needs it.
    while s.max_size > 0 && width.max(height) > s.max_size {
        (width, height, rgba) = halve(width, height, &rgba);
    }
    let blob = w.register_blob(PIXELS_BLOB);
    w.insert(asset, (Texture { width, height },));
    w.set_blob(asset, blob, rgba);
    status::OK
}

/// RGBA8 texels at half the size (at least 1 a side), each the rounded mean of the 2 x 2
/// texels it covers; an odd last row or column counts twice.
fn halve(width: u32, height: u32, rgba: &[u8]) -> (u32, u32, Vec<u8>) {
    let (w, h) = ((width / 2).max(1), (height / 2).max(1));
    let at = |x: u32, y: u32, c: usize| {
        let (x, y) = (x.min(width - 1), y.min(height - 1));
        u32::from(rgba[(y * width + x) as usize * 4 + c])
    };
    let mut out = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            for c in 0..4 {
                let (x2, y2) = (2 * x, 2 * y);
                let sum =
                    at(x2, y2, c) + at(x2 + 1, y2, c) + at(x2, y2 + 1, c) + at(x2 + 1, y2 + 1, c);
                out.push(((sum + 2) / 4) as u8);
            }
        }
    }
    (w, h, out)
}

/// PNG to straight-alpha RGBA8, rows top to bottom.
fn decode_png(bytes: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().ok()?;
    let mut buf = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut buf).ok()?;
    buf.truncate(info.buffer_size());
    let rgba = match info.color_type {
        png::ColorType::Rgba => buf,
        png::ColorType::Rgb => (buf.as_chunks::<3>().0.iter())
            .flat_map(|&[r, g, b]| [r, g, b, 255])
            .collect(),
        png::ColorType::GrayscaleAlpha => (buf.as_chunks::<2>().0.iter())
            .flat_map(|&[g, a]| [g, g, g, a])
            .collect(),
        png::ColorType::Grayscale => buf.iter().flat_map(|&g| [g, g, g, 255]).collect(),
        // EXPAND turns palettes into RGB or RGBA.
        png::ColorType::Indexed => return None,
    };
    (info.width > 0 && info.height > 0).then_some((info.width, info.height, rgba))
}
