//! The `luna.render_import` module: the `luna.assets` importers of renderer assets, OBJ meshes
//! built into virtual geometry, cooked LVGM meshes taken as they are, PNG and JPEG images
//! decoded to RGBA8 textures, SVG images rasterized into them and glTF models as meshes,
//! materials, textures and a node tree, with the settings components of the importers.

#[cfg(not(target_arch = "wasm32"))]
mod gltf;
mod svg;

/// The browser has no mesh builder, so glTF models do not import there.
#[cfg(target_arch = "wasm32")]
mod gltf {
    pub(super) fn import_gltf(_: &mut luna_app::ApiCall) -> i32 {
        luna_abi::status::FAILED
    }
}

use luna_abi::status;
use luna_app::{ApiCall, Module, ModuleContext, ModuleError, ModuleManifest};
use luna_ecs::{Component, Entity, Registry, component};
use luna_scene::{Import, ImporterName, SOURCE_BLOB, importer_api};

use crate::{MESH_BLOB, Mesh, PIXELS_BLOB, RENDERER, Texture};

/// Name of the import module.
pub const RENDER_IMPORT: &str = "luna.render_import";
/// The `.obj` importer's table.
pub const MESH_IMPORTER: &str = "luna.render_import.mesh.v2";
/// The `.lvgm` importer's table.
pub const LVGM_IMPORTER: &str = "luna.render_import.lvgm.v2";
/// The `.png`, `.jpg` and `.jpeg` importer's table.
pub const IMAGE_IMPORTER: &str = "luna.render_import.image.v2";
/// The `.svg` importer's table.
pub const SVG_IMPORTER: &str = "luna.render_import.svg.v1";
/// The `.gltf` and `.glb` importer's table.
pub const GLTF_IMPORTER: &str = "luna.render_import.gltf.v1";
/// Raising an importer's version makes the assets it imported import again.
pub const MESH_IMPORTER_VERSION: u32 = 1;
pub const IMAGE_IMPORTER_VERSION: u32 = 2;
pub const LVGM_IMPORTER_VERSION: u32 = 1;
pub const SVG_IMPORTER_VERSION: u32 = 1;
pub const GLTF_IMPORTER_VERSION: u32 = 1;

component! {
    /// The image importer's settings: `max_size` (0 for no limit) scales the image down, keeping
    /// its aspect ratio, until its longer side is `max_size`; `flip_y` turns the rows upside
    /// down (for tools that write them bottom to top).
    #[derive(Default)]
    pub struct ImageImport {
        #[unit(px)]
        pub max_size: u32,
        pub flip_y: bool,
    }
}

component! {
    /// The SVG importer's settings: the texture's size. 0 takes the document's size, or with
    /// the other side set keeps the document's aspect ratio.
    #[derive(Default)]
    pub struct SvgImport {
        #[unit(px)]
        pub width: u32,
        #[unit(px)]
        pub height: u32,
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

component! {
    /// The glTF importer's settings: `scale` multiplies positions, translations and light
    /// ranges (0.01 for a file exported in centimetres); `cameras` and `lights` keep the
    /// file's cameras and `KHR_lights_punctual` lights; `max_texture_size` (0 for no limit)
    /// scales embedded images down as `ImageImport.max_size` does.
    pub struct GltfImport {
        pub scale: f32,
        pub cameras: bool,
        pub lights: bool,
        #[unit(px)]
        pub max_texture_size: u32,
    }
}

impl Default for GltfImport {
    fn default() -> Self {
        GltfImport {
            scale: 1.0,
            cameras: true,
            lights: true,
            max_texture_size: 0,
        }
    }
}

/// The `luna.render_import` static module.
pub struct RenderImportModule;

#[cfg(feature = "module")]
luna_app::api! {
    pub(crate) mod lvgm_api = "luna.render_import.lvgm.v2", minor 0 {
        0 => #[since(0)] #[thread(exclusive)] #[status(OK, INVALID)]
            fn import(luna_scene::Import) -> luna_scene::Empty;
    }
}

#[cfg(feature = "module")]
luna_app::api! {
    pub(crate) mod gltf_api = "luna.render_import.gltf.v1", minor 0 {
        0 => #[since(0)] #[thread(exclusive)] #[status(OK, INVALID, FAILED)]
            fn import(luna_scene::Import) -> luna_scene::Empty;
        1 => #[since(0)] #[thread(exclusive)] #[status(OK, INVALID, FAILED)]
            fn scan(luna_scene::Import) -> luna_scene::Empty;
    }
}

#[cfg(feature = "module")]
luna_app::api! {
    pub(crate) mod svg_api = "luna.render_import.svg.v1", minor 0 {
        0 => #[since(0)] #[thread(exclusive)] #[status(OK, INVALID)]
            fn import(luna_scene::Import) -> luna_scene::Empty;
    }
}

#[cfg(feature = "module")]
luna_app::api! {
    pub(crate) mod image_api = "luna.render_import.image.v2", minor 0 {
        0 => #[since(0)] #[thread(exclusive)] #[status(OK, INVALID)]
            fn import(luna_scene::Import) -> luna_scene::Empty;
    }
}

#[cfg(feature = "module")]
luna_app::api! {
    pub(crate) mod mesh_api = "luna.render_import.mesh.v2", minor 0 {
        0 => #[since(0)] #[thread(exclusive)] #[status(OK, INVALID, FAILED)]
            fn import(luna_scene::Import) -> luna_scene::Empty;
    }
}

#[cfg(feature = "module")]
impl Module for RenderImportModule {
    fn manifest(&self) -> ModuleManifest {
        ModuleManifest::new(RENDER_IMPORT, env!("CARGO_PKG_VERSION"))
            .docs_dir("crates/luna-renderer/docs/import")
            // The renderer owns the mesh and texture components the importers write.
            .requires(RENDERER, "*")
            .provides_api(MESH_IMPORTER, 0)
            .provides_api(IMAGE_IMPORTER, 0)
            .provides_api(LVGM_IMPORTER, 0)
            .provides_api(SVG_IMPORTER, 0)
            .provides_api(GLTF_IMPORTER, 0)
            .uses_api(importer_api::NAME, 0)
    }

    fn docs(&self) -> Vec<luna_app::DocFile> {
        luna_app::doc_files!("crates/luna-renderer/docs/import")
    }

    fn load(&mut self, ctx: &mut ModuleContext) -> Result<(), ModuleError> {
        ctx.provide(mesh_api::table(), import_mesh)?;
        ctx.provide(image_api::table(), import_image)?;
        ctx.provide(lvgm_api::table(), import_lvgm)?;
        ctx.provide(svg_api::table(), svg::import_svg)?;
        ctx.provide(gltf_api::table(), gltf::import_gltf)?;
        let importers = ctx.api(importer_api::NAME)?;
        let registry = ctx.registry();
        registry.register::<ImageImport>();
        registry.register::<MeshImport>();
        registry.register::<SvgImport>();
        registry.register::<GltfImport>();
        let image = Some(ImageImport::NAME);
        let gltf = Some(GltfImport::NAME);
        for (extension, table, version, settings) in [
            (
                "obj",
                MESH_IMPORTER,
                MESH_IMPORTER_VERSION,
                Some(MeshImport::NAME),
            ),
            ("png", IMAGE_IMPORTER, IMAGE_IMPORTER_VERSION, image),
            ("jpg", IMAGE_IMPORTER, IMAGE_IMPORTER_VERSION, image),
            ("jpeg", IMAGE_IMPORTER, IMAGE_IMPORTER_VERSION, image),
            ("lvgm", LVGM_IMPORTER, LVGM_IMPORTER_VERSION, None),
            (
                "svg",
                SVG_IMPORTER,
                SVG_IMPORTER_VERSION,
                Some(SvgImport::NAME),
            ),
            ("gltf", GLTF_IMPORTER, GLTF_IMPORTER_VERSION, gltf),
            ("glb", GLTF_IMPORTER, GLTF_IMPORTER_VERSION, gltf),
        ] {
            let name = ImporterName {
                extension: registry.intern(extension).0,
                importer: registry.intern(table).0,
                version,
                settings: settings.map_or(u32::MAX, |s| registry.intern(s).0),
            };
            importer_api::register(&importers, &mut *registry, &name).map_err(|s| {
                ModuleError::Failed(format!("registering the `.{extension}` importer: {s}"))
            })?;
        }
        Ok(())
    }
}

/// The Registry, the asset entity, the source bytes and the settings entity of an importer call.
type Call<'a> = (&'a mut Registry, Entity, Vec<u8>, Option<Entity>);

fn source<'a>(call: &'a mut ApiCall) -> Result<Call<'a>, i32> {
    let Ok(Import {
        asset: Some(asset),
        source: Some(source),
        settings,
    }) = call.input::<Import>()
    else {
        return Err(status::INVALID);
    };
    let w = call.registry.write().ok_or(status::WRONG_PHASE)?;
    let blob = w.register_blob(SOURCE_BLOB);
    let bytes = w.blob(source, blob).ok_or(status::NOT_FOUND)?.to_vec();
    Ok((w, asset, bytes, settings))
}

/// The settings component `T` on `settings`, else its default.
fn settings<T: Component + Default + Copy>(w: &Registry, settings: Option<Entity>) -> T {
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
    let Some((width, height, mut rgba)) = decode_image(&bytes) else {
        return status::INVALID;
    };
    let s = settings::<ImageImport>(w, with);
    if s.flip_y {
        let rows: Vec<&[u8]> = rgba.chunks_exact(width as usize * 4).rev().collect();
        rgba = rows.concat();
    }
    let (width, height, rgba) = fit(width, height, rgba, s.max_size);
    set_texture(w, asset, width, height, rgba);
    status::OK
}

/// Makes `e` a [`Texture`] holding `rgba`.
fn set_texture(w: &mut Registry, e: Entity, width: u32, height: u32, rgba: Vec<u8>) {
    let blob = w.register_blob(PIXELS_BLOB);
    w.insert(e, (Texture { width, height },));
    w.set_blob(e, blob, rgba);
}

/// RGBA8 texels scaled down, keeping the aspect ratio, until the longer side is `max` (0 for
/// no limit); each new texel is the mean of the texels it covers, weighted by how much of each.
fn fit(width: u32, height: u32, rgba: Vec<u8>, max: u32) -> (u32, u32, Vec<u8>) {
    let longer = width.max(height);
    if max == 0 || longer <= max {
        return (width, height, rgba);
    }
    let side = |n: u32| {
        let (n, max, longer) = (u64::from(n), u64::from(max), u64::from(longer));
        ((n * max + longer / 2) / longer).max(1) as u32
    };
    let (w, h) = (side(width), side(height));
    let texels: Vec<f32> = rgba.iter().map(|&c| f32::from(c)).collect();
    let rows = resample(&texels, width, height, w, true);
    let both = resample(&rows, w, height, h, false);
    (w, h, both.iter().map(|&c| (c + 0.5) as u8).collect())
}

/// `width` x `height` RGBA texels resampled to `to` texels along x (`along_x`) or y, each the
/// mean of the old texels it covers weighted by the overlap.
fn resample(src: &[f32], width: u32, height: u32, to: u32, along_x: bool) -> Vec<f32> {
    let (n, across) = if along_x {
        (width, height)
    } else {
        (height, width)
    };
    let out_width = if along_x { to } else { width };
    let step = f64::from(n) / f64::from(to);
    let mut out = vec![0.0; (to * across * 4) as usize];
    for i in 0..to {
        let (start, end) = (f64::from(i) * step, f64::from(i + 1) * step);
        let covered: Vec<(u32, f32)> = (start.floor() as u32..(end.ceil() as u32).min(n))
            .map(|j| {
                let overlap = end.min(f64::from(j + 1)) - start.max(f64::from(j));
                (j, (overlap / step) as f32)
            })
            .collect();
        for k in 0..across {
            let at = |along: u32, w: u32| {
                let (x, y) = if along_x { (along, k) } else { (k, along) };
                ((y * w + x) * 4) as usize
            };
            for c in 0..4 {
                let weighted = covered
                    .iter()
                    .map(|&(j, weight)| src[at(j, width) + c] * weight);
                out[at(i, out_width) + c] = weighted.sum();
            }
        }
    }
    out
}

/// PNG or JPEG to straight-alpha RGBA8, rows top to bottom.
fn decode_image(bytes: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    if !bytes.starts_with(&[0xff, 0xd8]) {
        return decode_png(bytes);
    }
    let format = image::ImageFormat::Jpeg;
    let rgba = image::load_from_memory_with_format(bytes, format)
        .ok()?
        .to_rgba8();
    Some((rgba.width(), rgba.height(), rgba.into_raw()))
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
