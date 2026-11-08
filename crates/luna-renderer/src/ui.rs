//! The `ui` pass: draws the UI primitives another module (`luna.ui`) publishes in [`RenderUi`]
//! onto the frame output after tonemapping and the debug overlay, blending in sRGB-encoded space.
//!
//! Every primitive is one fixed 96-byte [`UiPrim`]; the vertex shader pulls it through the order
//! list (6 vertices each) and the fragment shader evaluates its kind. One `Draw` per batch: the
//! command count depends on the batches, never on the primitive count. Only what the publisher
//! marked in [`UiChanges`] is uploaded, so an unchanged frame uploads nothing.

use std::collections::BTreeMap;
use std::ops::Range;

use bytemuck::{Pod, Zeroable};
use luna_render_graph::{Access, BufferId, PassKind, RenderGraph, TextureId};
use luna_rhi::*;

use crate::bindless::{Binder, Layout};
use crate::gpu::{GpuBuffer, OUTPUT_FORMAT, Variants, sampled};
use crate::shaders::{self, Variant};

/// No texture: a `UiPrim::texture` or `UiBatch::textures` entry that names none.
pub const UI_NO_TEXTURE: u32 = u32::MAX;
/// Textures one batch can sample.
pub const UI_BATCH_TEXTURES: usize = 8;

/// What a primitive draws: the low 8 bits of `UiPrim::kind_flags`.
#[repr(u32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PrimKind {
    /// Rounded box: `rect`, corner radii `p0` (top-left, top-right, bottom-right, bottom-left),
    /// border widths `p1` (left, top, right, bottom; negative = one pixel), fill `c0`, border
    /// `c1`.
    Box = 0,
    /// Box shadow fading linearly to nothing over `extra` (f32) outside `rect` with radii `p0`,
    /// colour `c0`.
    Shadow = 1,
    /// Nine-patch of texture region `p0` (texels) at atlas rect `p1` over `rect`; margins (left,
    /// top, right, bottom) as four halves in `c1`; modulate `c0`; axis modes in the flags.
    NinePatch = 2,
    /// Texture region `p0` (texels; larger than the image tiles it) at atlas rect `p1` over
    /// `rect`, modulated by `c0`. Colour glyphs are images.
    Image = 3,
    /// Grey glyph: the texture's alpha as coverage of colour `c0`; region and atlas as `Image`.
    GlyphGray = 4,
    /// Multi-channel signed distance field glyph; pixel range `extra` and outline `extra2` (f32).
    GlyphMsdf = 5,
    /// Subpixel glyph: per-channel coverage; drawn with the blend constant of its batch.
    GlyphLcd = 6,
    /// Triangle `rect.xy`, `rect.zw`, `p0.xy` with colours `c0`, `c1`, `c2`; with a texture,
    /// texture coordinates (0..1 of the image) as halves in `extra`, `extra2` and floats in
    /// `p0.zw`, atlas rect `p1`.
    Triangle = 7,
    /// Segment from `rect.xy` to `rect.zw` of width `p0.x` (negative = one pixel), colour `c0`.
    Line = 8,
    /// Gradient over `rect` from `c0` at `p0.xy` to `c1` at `p0.zw`.
    GradientLinear = 9,
    /// Gradient over `rect` from `c0` at centre `p0.xy` to `c1` at radius `p0.z`.
    GradientRadial = 10,
    /// Gradient over `rect` from `c0` to `c1` around centre `p0.xy`, starting at angle `p0.z`.
    GradientConic = 11,
    /// A flat style box over `rect` with Godot's geometry: corner radii `p0` (clamped to fit),
    /// border widths `p1`, centre `c0`, border `c1`, corner arcs cut into the segment count at
    /// `DETAIL_SHIFT`; the anti-aliased edge `extra` (f32) physical pixels wide when `AA`, the
    /// border shading from the centre colour when `BORDER_BLEND`. With `STYLE_SHADOW`: a shadow
    /// of colour `c0` fading to nothing over `extra` (f32) outside `rect`, filled inside when
    /// `DRAW_CENTER`.
    StyleBox = 12,
}

/// `UiPrim::kind_flags` bits above the kind.
pub mod prim_flags {
    /// Analytic anti-aliasing of the shape's edges.
    pub const AA: u32 = 1 << 8;
    /// Box and nine-patch: draw the centre.
    pub const DRAW_CENTER: u32 = 1 << 9;
    /// Texture region repeats whatever the node's repeat mode.
    pub const TILE: u32 = 1 << 10;
    pub const TRANSPOSE: u32 = 1 << 11;
    pub const FLIP_H: u32 = 1 << 12;
    pub const FLIP_V: u32 = 1 << 13;
    /// Never samples outside the texture region.
    pub const CLIP_UV: u32 = 1 << 14;
    /// Nine-patch axis modes (0 stretch, 1 tile, 2 tile fit), horizontal then vertical.
    pub const NINE_H_SHIFT: u32 = 16;
    pub const NINE_V_SHIFT: u32 = 18;
    /// Style box: the border shades from the centre colour (or nothing) to its own.
    pub const BORDER_BLEND: u32 = 1 << 15;
    /// Style box: the primitive is the box's shadow.
    pub const STYLE_SHADOW: u32 = 1 << 21;
    /// Style box: segments per corner arc (1..20) from this bit up.
    pub const DETAIL_SHIFT: u32 = 24;
}

/// One primitive. Positions are in its node's space, before the transform entry `xform`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct UiPrim {
    pub rect: [f32; 4],
    pub p0: [f32; 4],
    pub p1: [f32; 4],
    /// Colours as packed RGBA16F (`pack_color`), sRGB-encoded with straight alpha.
    pub c0: [u32; 2],
    pub c1: [u32; 2],
    pub c2: [u32; 2],
    /// `PrimKind` | `prim_flags`.
    pub kind_flags: u32,
    /// Texture id in [`RenderUi::textures`], or [`UI_NO_TEXTURE`].
    pub texture: u32,
    /// Clip entry; 0 uses the transform entry's clip.
    pub clip: u32,
    /// Transform entry in [`RenderUi::xforms`].
    pub xform: u32,
    pub extra: u32,
    pub extra2: u32,
}

const _: () = assert!(size_of::<UiPrim>() == 96);

/// `UiXform::flags` bits.
pub mod xform_flags {
    /// Texture filter: nearest instead of linear.
    pub const NEAREST: u32 = 1;
    /// Texture repeat mode (0 clamp, 1 repeat, 2 mirror) at bits 1..3.
    pub const REPEAT_SHIFT: u32 = 1;
    /// Blend mode (`UiBlend as u32`) at bits 4..7; decides how the shader writes its colour.
    pub const BLEND_SHIFT: u32 = 4;
}

/// A transform entry: a node's root-space affine (x axis, y axis, origin), what its own drawing
/// is multiplied by, texture and blend flags and its clip entry.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct UiXform {
    pub axes: [f32; 4],
    pub origin: [f32; 2],
    pub flags: u32,
    pub clip: u32,
    pub modulate: [f32; 4],
}

impl Default for UiXform {
    fn default() -> Self {
        UiXform {
            axes: [1.0, 0.0, 0.0, 1.0],
            origin: [0.0; 2],
            flags: 0,
            clip: 0,
            modulate: [1.0; 4],
        }
    }
}

/// A clip entry: everything outside the (rounded) rectangle `size` of a space is dropped. `axes`
/// and `origin` map root space into that space; `parent` chains to the enclosing clip (0 =
/// none). Entry 0 of [`RenderUi::clips`] is the empty clip.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct UiClip {
    pub axes: [f32; 4],
    pub origin: [f32; 2],
    pub size: [f32; 2],
    pub radii: [f32; 4],
    pub parent: u32,
    /// Pixels per unit of the clip's space.
    pub px_per_unit: f32,
    pub pad: [u32; 2],
}

/// Blend modes (Godot's canvas item blend modes, plus subpixel text).
#[repr(u32)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum UiBlend {
    /// Premultiplied over.
    #[default]
    Mix = 0,
    Add = 1,
    Subtract = 2,
    Multiply = 3,
    /// As `Mix`, for textures that already hold premultiplied colours.
    PremultipliedAlpha = 4,
    /// Replaces the target.
    Disabled = 5,
    /// Subpixel glyphs: the batch's `constant` is the text colour.
    Lcd = 6,
}

impl UiBlend {
    const ALL: [UiBlend; 7] = [
        UiBlend::Mix,
        UiBlend::Add,
        UiBlend::Subtract,
        UiBlend::Multiply,
        UiBlend::PremultipliedAlpha,
        UiBlend::Disabled,
        UiBlend::Lcd,
    ];

    fn rhi(self) -> BlendMode {
        match self {
            UiBlend::Mix | UiBlend::PremultipliedAlpha => BlendMode::PremultipliedAlpha,
            UiBlend::Add => BlendMode::Additive,
            UiBlend::Subtract => BlendMode::Subtract,
            UiBlend::Multiply => BlendMode::Multiply,
            UiBlend::Disabled => BlendMode::Replace,
            UiBlend::Lcd => BlendMode::Constant,
        }
    }
}

/// One `Draw`: order list entries `first..first + count` with one blend mode, one material and
/// up to [`UI_BATCH_TEXTURES`] textures.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct UiBatch {
    pub first: u32,
    pub count: u32,
    pub blend: UiBlend,
    /// The blend constant of `UiBlend::Lcd`.
    pub constant: [f32; 4],
    /// Texture ids the batch's primitives use; unused entries are [`UI_NO_TEXTURE`].
    pub textures: [u32; UI_BATCH_TEXTURES],
    /// Physical pixels per logical unit of the batch's root.
    pub scale: f32,
    /// The custom material (a key of [`RenderUi::materials`]); `None` is the default one.
    pub material: Option<u64>,
}

/// An RGBA8 image (sRGB-encoded, straight alpha), rows top to bottom.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UiImage {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// What changed since the renderer last uploaded; the renderer takes it each frame.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct UiChanges {
    pub prims: Vec<Range<u32>>,
    pub xforms: Vec<Range<u32>>,
    pub clips: bool,
    /// The order list or the batches.
    pub order: bool,
    /// Texture ids and the rectangles (x, y, width, height) written in them.
    pub textures: Vec<(u32, [u32; 4])>,
}

/// What the renderer did with the last frame's UI.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct UiUploadStats {
    pub uploaded_bytes: u64,
    pub draws: u32,
}

/// The UI the frame draws over the scene, published by the UI module. World data.
#[derive(Default)]
pub struct RenderUi {
    /// The primitive pool; slots no order entry names are not drawn.
    pub prims: Vec<UiPrim>,
    pub xforms: Vec<UiXform>,
    pub clips: Vec<UiClip>,
    /// Indices into `prims`, back to front.
    pub order: Vec<u32>,
    pub batches: Vec<UiBatch>,
    pub textures: BTreeMap<u32, UiImage>,
    /// Custom materials by id: the body of `fn ui_material(f: UiFragment) -> vec4f`, the WGSL
    /// function that turns a fragment's colour into the colour drawn.
    pub materials: BTreeMap<u64, String>,
    pub changes: UiChanges,
    /// Written by the renderer.
    pub stats: UiUploadStats,
    /// Written by the renderer: the materials that do not compile, and why. Their batches draw
    /// with the default material.
    pub material_errors: BTreeMap<u64, String>,
}

/// RGBA as four halves (IEEE binary16, rounded to nearest even), two per word.
pub fn pack_color(c: [f32; 4]) -> [u32; 2] {
    let h = c.map(|x| u32::from(half(x)));
    [h[0] | h[1] << 16, h[2] | h[3] << 16]
}

/// The colour `pack_color` packed.
pub fn unpack_color(c: [u32; 2]) -> [f32; 4] {
    let h = |w: u32, i: u32| unhalf((w >> (16 * i)) as u16);
    [h(c[0], 0), h(c[0], 1), h(c[1], 0), h(c[1], 1)]
}

/// An IEEE binary16 as `f32`.
pub fn unhalf(h: u16) -> f32 {
    let sign = if h & 0x8000 != 0 { -1.0 } else { 1.0 };
    let (e, m) = (i32::from((h >> 10) & 0x1f), f32::from(h & 0x3ff));
    match e {
        0 => sign * m * 2f32.powi(-24),
        31 if m == 0.0 => sign * f32::INFINITY,
        31 => f32::NAN,
        _ => sign * (1.0 + m / 1024.0) * 2f32.powi(e - 15),
    }
}

/// `x` as an IEEE binary16, rounded to nearest even.
pub fn half(x: f32) -> u16 {
    let b = x.to_bits();
    let sign = ((b >> 16) & 0x8000) as u16;
    let exp = ((b >> 23) & 0xff) as i32;
    let man = b & 0x7f_ffff;
    if exp == 0xff {
        return sign | 0x7c00 | if man != 0 { 0x200 } else { 0 };
    }
    let e = exp - 127 + 15;
    if e >= 0x1f {
        return sign | 0x7c00;
    }
    let round = |v: u32, shift: u32| {
        let (kept, rest, mid) = (v >> shift, v & ((1 << shift) - 1), 1 << (shift - 1));
        kept + u32::from(rest > mid || (rest == mid && kept & 1 == 1))
    };
    if e <= 0 {
        if e < -10 {
            return sign;
        }
        return sign | round(man | 0x80_0000, (14 - e) as u32) as u16;
    }
    // A carry out of the mantissa correctly bumps the exponent (up to infinity).
    sign | round(((e as u32) << 23) | man, 13) as u16
}

/// One pipeline per blend mode.
type Pipelines = [RenderPipelineHandle; 7];

/// A custom material's function body and its shader and pipelines, or why it does not compile.
type Material = (
    String,
    std::result::Result<(ShaderHandle, Pipelines), String>,
);

/// The `ui` pass's pipelines (one per blend mode, for the default material and each custom one)
/// and its GPU copies of [`RenderUi`].
pub(crate) struct UiGpu {
    layout: Layout,
    variant: Variant,
    pipeline_layout: PipelineLayoutHandle,
    pipelines: Pipelines,
    materials: BTreeMap<u64, Material>,
    prims: GpuBuffer,
    xforms: GpuBuffer,
    clips: GpuBuffer,
    order: GpuBuffer,
    batches: GpuBuffer,
    /// What `batches` holds.
    batch_params: Vec<u32>,
    textures: BTreeMap<u32, (TextureHandle, TextureViewHandle, TextureDesc)>,
    placeholder: (TextureHandle, TextureViewHandle, TextureDesc),
    /// Nothing uploaded yet: the next frame uploads everything.
    fresh: bool,
}

/// What one frame's `ui` pass draws.
#[derive(Clone)]
pub(crate) struct UiFrame {
    layout: Layout,
    pipelines: Pipelines,
    /// The custom materials that compiled.
    materials: BTreeMap<u64, Pipelines>,
    buffers: [GpuBuffer; 5],
    batches: Vec<UiBatch>,
    /// Texture id → texture, view and description; `UI_NO_TEXTURE` is the placeholder.
    textures: BTreeMap<u32, (TextureHandle, TextureViewHandle, TextureDesc)>,
}

/// The state UI textures rest in.
const SAMPLED: ResourceState = ResourceState::ShaderRead(ShaderStages::FRAGMENT);

impl UiGpu {
    pub fn new(device: &mut Device, variants: Variants) -> Result<Self> {
        const READ: BindingKind = BindingKind::StorageBuffer {
            read_only: true,
            dynamic_offset: false,
        };
        let mut kinds = vec![READ; 5];
        kinds.extend([sampled(SampleType::UnfilterableFloat); UI_BATCH_TEXTURES]);
        let (module, layout, pipeline_layout) = variants.layouts(
            device,
            shaders::ui,
            ShaderStages::VERTEX | ShaderStages::FRAGMENT,
            &kinds,
        )?;
        let pipelines = pipelines(device, module, pipeline_layout)?;
        let storage = BufferUsage::STORAGE;
        let placeholder = texture(
            device,
            &UiImage {
                width: 1,
                height: 1,
                rgba: vec![0; 4],
            },
        )?;
        Ok(UiGpu {
            layout,
            variant: variants.variant,
            pipeline_layout,
            pipelines,
            materials: BTreeMap::new(),
            prims: GpuBuffer::new(device, 0, storage)?,
            xforms: GpuBuffer::new(device, 0, storage)?,
            clips: GpuBuffer::new(device, 0, storage)?,
            order: GpuBuffer::new(device, 0, storage)?,
            batches: GpuBuffer::new(device, 0, storage)?,
            batch_params: vec![],
            textures: BTreeMap::new(),
            placeholder,
            fresh: true,
        })
    }

    /// Uploads what changed in `ui` (everything on the first frame) and takes its changes.
    /// `None` when there is nothing to draw.
    pub fn prepare(
        &mut self,
        device: &mut Device,
        ui: &mut RenderUi,
        size: (u32, u32),
    ) -> Result<Option<UiFrame>> {
        let changes = std::mem::take(&mut ui.changes);
        let fresh = std::mem::take(&mut self.fresh);
        let mut bytes = 0u64;
        bytes += upload(device, &mut self.prims, &ui.prims, &changes.prims, fresh)?;
        bytes += upload(device, &mut self.xforms, &ui.xforms, &changes.xforms, fresh)?;
        if fresh || changes.clips {
            bytes += whole(device, &mut self.clips, &ui.clips)?;
        }
        if fresh || changes.order {
            bytes += whole(device, &mut self.order, &ui.order)?;
        }
        let params = batch_params(&ui.batches, size);
        if params != self.batch_params {
            bytes += whole(device, &mut self.batches, &params)?;
            self.batch_params = params;
        }
        bytes += self.sync_textures(device, ui, &changes.textures, fresh)?;
        self.sync_materials(device, ui)?;
        let draws = ui.batches.iter().filter(|b| b.count > 0).count() as u32;
        ui.stats = UiUploadStats {
            uploaded_bytes: bytes,
            draws,
        };
        if draws == 0 {
            return Ok(None);
        }
        let mut textures = self.textures.clone();
        textures.insert(UI_NO_TEXTURE, self.placeholder);
        Ok(Some(UiFrame {
            layout: self.layout,
            pipelines: self.pipelines,
            materials: self
                .materials
                .iter()
                .filter_map(|(&id, (_, m))| Some((id, m.as_ref().ok()?.1)))
                .collect(),
            buffers: [
                self.prims,
                self.order,
                self.xforms,
                self.clips,
                self.batches,
            ],
            batches: ui.batches.clone(),
            textures,
        }))
    }

    /// Compiles the materials of `ui` that are new or changed, drops those gone, and reports
    /// in `ui.material_errors` those that do not compile.
    fn sync_materials(&mut self, device: &mut Device, ui: &mut RenderUi) -> Result<()> {
        let stale: Vec<u64> = self
            .materials
            .iter()
            .filter(|(id, (body, _))| ui.materials.get(id) != Some(body))
            .map(|(&id, _)| id)
            .collect();
        for id in stale {
            if let Some((_, Ok((module, pipelines)))) = self.materials.remove(&id) {
                for p in pipelines {
                    device.destroy(p)?;
                }
                device.destroy(module)?;
            }
        }
        for (&id, body) in &ui.materials {
            if !self.materials.contains_key(&id) {
                let compiled = self.compile(device, body);
                self.materials.insert(id, (body.clone(), compiled));
            }
        }
        ui.material_errors = self
            .materials
            .iter()
            .filter_map(|(&id, (_, m))| Some((id, m.as_ref().err()?.clone())))
            .collect();
        Ok(())
    }

    /// The shader and pipelines of the material function `body`, or why it does not compile.
    fn compile(
        &self,
        device: &mut Device,
        body: &str,
    ) -> std::result::Result<(ShaderHandle, Pipelines), String> {
        // Checked here first: backends report errors differently, the browser only later.
        let portable = shaders::ui_material(Variant::Portable, body).source;
        let module =
            naga::front::wgsl::parse_str(&portable).map_err(|e| e.emit_to_string(&portable))?;
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::default(),
        )
        .validate(&module)
        .map_err(|e| e.emit_to_string(&portable))?;
        let source = shaders::ui_material(self.variant, body).source;
        let module = device.create_shader(&source).map_err(|e| e.to_string())?;
        match pipelines(device, module, self.pipeline_layout) {
            Ok(p) => Ok((module, p)),
            Err(e) => {
                let _ = device.destroy(module);
                Err(e.to_string())
            }
        }
    }

    /// Creates, rewrites and destroys textures to match `ui.textures`. Returns bytes uploaded.
    fn sync_textures(
        &mut self,
        device: &mut Device,
        ui: &RenderUi,
        written: &[(u32, [u32; 4])],
        fresh: bool,
    ) -> Result<u64> {
        let gone: Vec<u32> = self
            .textures
            .keys()
            .filter(|id| !ui.textures.contains_key(id))
            .copied()
            .collect();
        for id in gone {
            let (t, v, _) = self.textures.remove(&id).unwrap();
            device.destroy(v)?;
            device.destroy(t)?;
        }
        let mut bytes = 0;
        let mut touched = vec![];
        for (&id, image) in &ui.textures {
            let stale = self
                .textures
                .get(&id)
                .is_some_and(|t| (t.2.width, t.2.height) != (image.width, image.height));
            if stale {
                let (t, v, _) = self.textures.remove(&id).unwrap();
                device.destroy(v)?;
                device.destroy(t)?;
            }
            if fresh || !self.textures.contains_key(&id) {
                let t = texture(device, image)?;
                self.textures.insert(id, t);
                bytes += image.rgba.len() as u64;
                continue;
            }
            for &(_, [x, y, w, h]) in written.iter().filter(|(t, _)| *t == id) {
                let (x, y) = (x.min(image.width), y.min(image.height));
                let (w, h) = (w.min(image.width - x), h.min(image.height - y));
                if w == 0 || h == 0 {
                    continue;
                }
                let rows: Vec<u8> = (y..y + h)
                    .flat_map(|r| {
                        let start = ((r * image.width + x) * 4) as usize;
                        &image.rgba[start..start + (w * 4) as usize]
                    })
                    .copied()
                    .collect();
                let region = TextureRegion {
                    texture: self.textures[&id].0,
                    mip: 0,
                    origin: [x, y, 0],
                    size: [w, h, 1],
                };
                device.write_texture(region, &rows, w * 4)?;
                bytes += rows.len() as u64;
                touched.push(self.textures[&id].0);
            }
        }
        ready(device, &touched)?;
        Ok(bytes)
    }
}

/// One pipeline per blend mode of the UI shader `module`.
fn pipelines(
    device: &mut Device,
    module: ShaderHandle,
    layout: PipelineLayoutHandle,
) -> Result<Pipelines> {
    let mut out = [None; 7];
    for (p, blend) in out.iter_mut().zip(UiBlend::ALL) {
        *p = Some(device.create_render_pipeline(&RenderPipelineDesc {
            layout,
            vertex: ShaderEntry::new(module, "ui_vs"),
            vertex_buffers: vec![],
            fragment: Some(ShaderEntry::new(module, "ui_fs")),
            color_targets: vec![ColorTarget {
                format: OUTPUT_FORMAT,
                blend: blend.rhi(),
            }],
            primitive: PrimitiveState {
                cull: CullMode::None,
                ..PrimitiveState::default()
            },
            depth: None,
        })?);
    }
    // All filled above.
    Ok(out.map(Option::unwrap))
}

/// A sampled texture holding `image`, ready for the `ui` pass.
fn texture(
    device: &mut Device,
    image: &UiImage,
) -> Result<(TextureHandle, TextureViewHandle, TextureDesc)> {
    let desc = TextureDesc::d2(
        TextureFormat::Rgba8Unorm,
        image.width.max(1),
        image.height.max(1),
        TextureUsage::SAMPLED | TextureUsage::COPY_DST,
    );
    let texture = device.create_texture(&desc)?;
    if !image.rgba.is_empty() {
        let region = TextureRegion {
            texture,
            mip: 0,
            origin: [0; 3],
            size: [image.width, image.height, 1],
        };
        device.write_texture(region, &image.rgba, image.width * 4)?;
    }
    ready(device, &[texture])?;
    let view = device.create_texture_view(&TextureViewDesc::whole(texture))?;
    Ok((texture, view, desc))
}

/// Moves freshly written textures to where the `ui` pass samples them.
fn ready(device: &mut Device, textures: &[TextureHandle]) -> Result<()> {
    if textures.is_empty() {
        return Ok(());
    }
    let textures = textures
        .iter()
        .map(|&texture| TextureBarrier {
            texture,
            range: TextureRange::ALL,
            before: ResourceState::CopyDst,
            after: SAMPLED,
        })
        .collect();
    device.submit(&CommandList {
        commands: vec![Command::Barrier {
            buffers: vec![],
            textures,
        }],
    })
}

/// Writes the `ranges` of `items` (all of them when `all` or the buffer grows). Returns bytes.
fn upload<T: Pod>(
    device: &mut Device,
    buffer: &mut GpuBuffer,
    items: &[T],
    ranges: &[Range<u32>],
    all: bool,
) -> Result<u64> {
    let stride = size_of::<T>() as u64;
    if all || stride * items.len() as u64 > buffer.size() {
        return whole(device, buffer, items);
    }
    let mut bytes = 0;
    for r in ranges {
        let r = r.start.min(items.len() as u32) as usize..r.end.min(items.len() as u32) as usize;
        let data: &[u8] = bytemuck::cast_slice(&items[r.clone()]);
        buffer.write_at(device, stride * r.start as u64, data)?;
        bytes += data.len() as u64;
    }
    Ok(bytes)
}

fn whole<T: Pod>(device: &mut Device, buffer: &mut GpuBuffer, items: &[T]) -> Result<u64> {
    let data: &[u8] = bytemuck::cast_slice(items);
    buffer.write(device, data)?;
    Ok(data.len() as u64)
}

/// Per batch, three `vec4u`: its texture ids, then (root scale bits, target width, height, 0).
fn batch_params(batches: &[UiBatch], (width, height): (u32, u32)) -> Vec<u32> {
    batches
        .iter()
        .flat_map(|b| {
            let mut p = [0u32; 12];
            p[..8].copy_from_slice(&b.textures);
            p[8..].copy_from_slice(&[b.scale.to_bits(), width, height, 0]);
            p
        })
        .collect()
}

impl UiFrame {
    /// Adds the `ui` pass: loads `out` and draws every batch over it.
    pub fn add_pass(self, g: &mut RenderGraph<'static>, binder: &Binder, out: TextureId) {
        const VS_FS: ShaderStages = ShaderStages::VERTEX.union(ShaderStages::FRAGMENT);
        let names = [
            "ui_prims",
            "ui_order",
            "ui_xforms",
            "ui_clips",
            "ui_batches",
        ];
        let ids: Vec<BufferId> = self
            .buffers
            .iter()
            .zip(names)
            .map(|(b, name)| b.import(g, name))
            .collect();
        let textures: Vec<TextureId> = self
            .textures
            .values()
            .map(|&(t, _, desc)| g.import_texture("ui_texture", t, desc, SAMPLED, SAMPLED))
            .collect();
        let mut pass = g.add_pass("ui", PassKind::Render);
        for &id in &ids {
            pass = pass.buffer(id, Access::StorageRead(VS_FS));
        }
        for id in textures {
            pass = pass.texture(id, Access::Sampled(ShaderStages::FRAGMENT));
        }
        let binder = binder.clone();
        pass.color_attachment(out, LoadOp::Load, StoreOp::Store)
            .record(move |ctx| {
                let buffers: Vec<BindingResource> = ids
                    .iter()
                    .map(|&id| BindingResource::whole(ctx.buffer(id)))
                    .collect();
                let mut bound: Option<[u32; UI_BATCH_TEXTURES]> = None;
                let mut pipeline = None;
                for (i, b) in self.batches.iter().enumerate() {
                    if b.count == 0 {
                        continue;
                    }
                    // A material that did not compile draws with the default one.
                    let material = b.material.filter(|m| self.materials.contains_key(m));
                    if pipeline != Some((b.blend, material)) {
                        let set = material.map_or(&self.pipelines, |m| &self.materials[&m]);
                        ctx.push(Command::SetRenderPipeline(set[b.blend as usize]));
                        pipeline = Some((b.blend, material));
                        // A new pipeline starts without bind groups on some backends.
                        bound = None;
                    }
                    if bound != Some(b.textures) {
                        let mut res = buffers.clone();
                        for id in b.textures {
                            let t = self
                                .textures
                                .get(&id)
                                .unwrap_or(&self.textures[&UI_NO_TEXTURE]);
                            res.push(BindingResource::TextureView(t.1));
                        }
                        binder.bind(ctx, self.layout, &res)?;
                        bound = Some(b.textures);
                    }
                    if b.blend == UiBlend::Lcd {
                        ctx.push(Command::SetBlendConstant(b.constant));
                    }
                    ctx.push(Command::Draw {
                        vertex_count: 6 * b.count,
                        instance_count: 1,
                        first_vertex: 6 * b.first,
                        first_instance: i as u32,
                    });
                }
                Ok(())
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors_pack_as_ieee_halves() {
        assert_eq!(half(1.0), 0x3c00);
        assert_eq!(half(0.5), 0x3800);
        assert_eq!(half(-2.0), 0xc000);
        assert_eq!(half(0.0), 0);
        assert_eq!(half(65504.0), 0x7bff);
        assert_eq!(half(1e6), 0x7c00, "too large is infinity");
        assert_eq!(half(5.960_464_5e-8), 1, "the smallest subnormal");
        // 1 + 2^-11 lies halfway between 1 and the next half; ties go to even.
        assert_eq!(half(1.0 + 1.0 / 2048.0), 0x3c00);
        assert_eq!(half(1.0 + 3.0 / 2048.0), 0x3c02);
        assert_eq!(pack_color([1.0, 0.5, 0.0, 1.0]), [0x3800_3c00, 0x3c00_0000]);
        let c = [0.25, -3.5, 1.0e-6, 2.0];
        assert_eq!(
            unpack_color(pack_color(c)).map(|x| (x * 1e3).round()),
            c.map(|x| (x * 1e3).round())
        );
    }
}
