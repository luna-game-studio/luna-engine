//! The `luna.render_import` module: the `luna.assets` importers of renderer assets, OBJ meshes
//! built into virtual geometry, cooked LVGM meshes taken as they are and PNG images decoded to
//! RGBA8 textures.

use luna_abi::status;
use luna_app::{ApiCall, Module, ModuleContext, ModuleError, ModuleManifest};
use luna_ecs::{Entity, World};
use luna_scene::{Import, ImporterName, SOURCE_BLOB, importer_api};

use crate::{MESH_BLOB, Mesh, PIXELS_BLOB, RENDERER, Texture};

/// Name of the import module.
pub const RENDER_IMPORT: &str = "luna.render_import";
/// The `.obj` importer's table.
pub const MESH_IMPORTER: &str = "luna.render_import.mesh.v1";
/// The `.lvgm` importer's table.
pub const LVGM_IMPORTER: &str = "luna.render_import.lvgm.v1";
/// The `.png` importer's table.
pub const IMAGE_IMPORTER: &str = "luna.render_import.image.v1";
/// Raising an importer's version makes the assets it imported import again.
pub const MESH_IMPORTER_VERSION: u32 = 1;
pub const IMAGE_IMPORTER_VERSION: u32 = 1;
pub const LVGM_IMPORTER_VERSION: u32 = 1;

/// The `luna.render_import` static module.
pub struct RenderImportModule;

#[cfg(feature = "module")]
impl Module for RenderImportModule {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new(RENDER_IMPORT, env!("CARGO_PKG_VERSION"))
            .docs_dir("crates/luna-renderer/docs")
            // The renderer owns the mesh and texture components the importers write.
            .requires(RENDERER, "*")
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
            include_str!("../api/luna.render_import.mesh.v1.luna"),
            import_mesh,
        )?;
        ctx.provide_api(
            include_str!("../api/luna.render_import.image.v1.luna"),
            import_image,
        )?;
        ctx.provide_api(
            include_str!("../api/luna.render_import.lvgm.v1.luna"),
            import_lvgm,
        )?;
        let registry = ctx.api(importer_api::NAME)?;
        let world = ctx.world();
        for (extension, table, version) in [
            ("obj", MESH_IMPORTER, MESH_IMPORTER_VERSION),
            ("png", IMAGE_IMPORTER, IMAGE_IMPORTER_VERSION),
            ("lvgm", LVGM_IMPORTER, LVGM_IMPORTER_VERSION),
        ] {
            let name = ImporterName {
                extension: world.intern(extension).0,
                importer: world.intern(table).0,
                version,
            };
            importer_api::register(&registry, &mut *world, &name).map_err(|s| {
                ModuleError::Failed(format!("registering the `.{extension}` importer: {s}"))
            })?;
        }
        Ok(())
    }
}

/// The World, the asset entity and the source bytes of an importer call.
fn source<'a>(call: &'a mut ApiCall) -> Result<(&'a mut World, Entity, Vec<u8>), i32> {
    let Ok(Import {
        asset: Some(asset),
        source: Some(source),
    }) = call.input::<Import>()
    else {
        return Err(status::INVALID);
    };
    let w = call.world.write().ok_or(status::WRONG_PHASE)?;
    let blob = w.register_blob(SOURCE_BLOB);
    let bytes = w.blob(source, blob).ok_or(status::NOT_FOUND)?.to_vec();
    Ok((w, asset, bytes))
}

fn import_mesh(call: &mut ApiCall) -> i32 {
    let (w, asset, bytes) = match source(call) {
        Ok(s) => s,
        Err(s) => return s,
    };
    #[cfg(not(target_arch = "wasm32"))]
    {
        let Some(mesh) = std::str::from_utf8(&bytes)
            .ok()
            .and_then(|text| luna_vgeo::obj::parse(text).ok())
        else {
            return status::INVALID;
        };
        let blob = w.register_blob(MESH_BLOB);
        w.insert(asset, (Mesh {},));
        w.set_blob(asset, blob, luna_vgeo::builder::build(&mesh).to_bytes());
        status::OK
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = (w, asset, bytes, MESH_BLOB, Mesh {});
        status::FAILED
    }
}

fn import_lvgm(call: &mut ApiCall) -> i32 {
    let (w, asset, bytes) = match source(call) {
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
    let (w, asset, bytes) = match source(call) {
        Ok(s) => s,
        Err(s) => return s,
    };
    let Some((width, height, rgba)) = decode_png(&bytes) else {
        return status::INVALID;
    };
    let blob = w.register_blob(PIXELS_BLOB);
    w.insert(asset, (Texture { width, height },));
    w.set_blob(asset, blob, rgba);
    status::OK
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
