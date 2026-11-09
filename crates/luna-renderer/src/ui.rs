//! The `ui` pass: draws the UI draw lists another module (`luna.ui`) publishes on its root
//! entities ([`UiDrawList`]) onto the frame output after tonemapping and the debug overlay,
//! blending in sRGB-encoded space.
//!
//! Every primitive is one fixed 96-byte [`UiPrim`]; the vertex shader pulls it through the order
//! list (6 vertices each) and the fragment shader evaluates its kind. One `Draw` per batch: the
//! command count depends on the batches, never on the primitive count. Only what a publish lists
//! in [`UI_CHANGES_BLOB`] and [`UI_WRITTEN_BLOB`] is uploaded, so an unchanged frame uploads
//! nothing.

use std::collections::BTreeMap;

use bytemuck::{Pod, Zeroable};
use luna_ecs::{BlobId, Entity, World, component};
use luna_platform::log;
use luna_render_graph::{Access, BufferId, PassKind, RenderGraph, TextureId};
use luna_rhi::*;

use crate::PIXELS_BLOB;
use crate::bindless::{Binder, Layout};
use crate::gpu::{GpuBuffer, OUTPUT_FORMAT, Variants, sampled};
use crate::shaders::{self, Variant};
use crate::slots::ERROR_BLOB;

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
    /// Texture id ([`UiDrawTexture::id`]), or [`UI_NO_TEXTURE`].
    pub texture: u32,
    /// Clip entry; 0 uses the transform entry's clip.
    pub clip: u32,
    /// Transform entry in the root's [`UI_XFORMS_BLOB`].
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
/// none). Entry 0 of a root's [`UI_CLIPS_BLOB`] is the empty clip.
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
/// up to [`UI_BATCH_TEXTURES`] textures. A record of a root's [`UI_BATCHES_BLOB`].
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct UiBatch {
    pub first: u32,
    pub count: u32,
    /// `UiBlend as u32`; an unknown value draws as `Mix`.
    pub blend: u32,
    /// Physical pixels per logical unit of the batch's root.
    pub scale: f32,
    /// The blend constant of `UiBlend::Lcd`.
    pub constant: [f32; 4],
    /// Texture ids the batch's primitives use; unused entries are [`UI_NO_TEXTURE`].
    pub textures: [u32; UI_BATCH_TEXTURES],
    /// The bits of the custom material's entity, whose [`UI_WGSL_BLOB`] holds its function; 0
    /// is the default material.
    pub material: u64,
}

const _: () = assert!(size_of::<UiBatch>() == 72);

component! {
    /// A UI root's draw list, published by the UI module and drawn by the `ui` pass (roots by
    /// `layer`, then entity). Its blobs hold the primitives ([`UI_PRIMS_BLOB`]), the order list
    /// ([`UI_ORDER_BLOB`]), transform and clip entries ([`UI_XFORMS_BLOB`], [`UI_CLIPS_BLOB`])
    /// and the batches ([`UI_BATCHES_BLOB`]). Every publish adds one to `version` and lists in
    /// [`UI_CHANGES_BLOB`] what it changed, so the renderer uploads only that.
    pub struct UiDrawList { pub layer: i32, pub version: u32 }
}

component! {
    /// A texture UI primitives sample as texture `id`: `width * height` RGBA8 texels
    /// (sRGB-encoded, straight alpha, rows top to bottom) in [`PIXELS_BLOB`]. Every publish adds
    /// one to `version` and lists the rectangles it wrote in [`UI_WRITTEN_BLOB`].
    pub struct UiDrawTexture { pub id: u32, pub width: u32, pub height: u32, pub version: u32 }
}

/// Blob of a [`UiDrawList`]: its [`UiPrim`]s.
pub const UI_PRIMS_BLOB: &str = "luna-renderer::ui_prims";
/// Blob of a [`UiDrawList`]: `u32` indices into its primitives, back to front.
pub const UI_ORDER_BLOB: &str = "luna-renderer::ui_order";
/// Blob of a [`UiDrawList`]: its [`UiXform`] entries.
pub const UI_XFORMS_BLOB: &str = "luna-renderer::ui_xforms";
/// Blob of a [`UiDrawList`]: its [`UiClip`] entries; entry 0 is no clip.
pub const UI_CLIPS_BLOB: &str = "luna-renderer::ui_clips";
/// Blob of a [`UiDrawList`]: its [`UiBatch`]es in draw order.
pub const UI_BATCHES_BLOB: &str = "luna-renderer::ui_batches";
/// Blob of a [`UiDrawList`]: the [`UiRange`]s its last publish changed.
pub const UI_CHANGES_BLOB: &str = "luna-renderer::ui_changes";
/// Blob of a [`UiDrawTexture`]: the rectangles (x, y, width, height as `u32`) its last publish
/// wrote.
pub const UI_WRITTEN_BLOB: &str = "luna-renderer::ui_written";
/// Blob of a UI material entity: the UTF-8 WGSL body of `fn ui_material(f: UiFragment) ->
/// vec4f`. A body that does not compile gets its error in the entity's [`ERROR_BLOB`] (empty
/// once it compiles) and its batches draw with the default material.
pub const UI_WGSL_BLOB: &str = "luna-ui::wgsl";

/// Which blob of a [`UiDrawList`] a [`UiRange`] names; also the binding of its GPU copy.
pub mod ui_buffer {
    pub const PRIMS: u32 = 0;
    pub const ORDER: u32 = 1;
    pub const XFORMS: u32 = 2;
    pub const CLIPS: u32 = 3;
    pub const BATCHES: u32 = 4;
}

/// Records `start..end` of a draw list blob ([`ui_buffer`]) as changed, in elements. Ranges of
/// primitives and transform entries are uploaded alone; any range of the others uploads the
/// whole blob.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Pod, Zeroable)]
pub struct UiRange {
    pub buffer: u32,
    pub start: u32,
    pub end: u32,
}

/// The blobs of a [`UiDrawList`] by [`ui_buffer`].
pub const UI_LIST_BLOBS: [&str; 5] = [
    UI_PRIMS_BLOB,
    UI_ORDER_BLOB,
    UI_XFORMS_BLOB,
    UI_CLIPS_BLOB,
    UI_BATCHES_BLOB,
];

/// Element sizes of the [`UI_LIST_BLOBS`].
const STRIDES: [usize; 5] = [
    size_of::<UiPrim>(),
    4,
    size_of::<UiXform>(),
    size_of::<UiClip>(),
    size_of::<UiBatch>(),
];

/// The records in `bytes`; a trailing partial record is dropped.
pub(crate) fn pods<T: Pod>(bytes: Option<&[u8]>) -> Vec<T> {
    let b = bytes.unwrap_or(&[]);
    bytemuck::pod_collect_to_vec(&b[..b.len() / size_of::<T>() * size_of::<T>()])
}

/// A UI root's draw list decoded from its blobs (empty where it has none).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct UiDrawData {
    pub prims: Vec<UiPrim>,
    pub order: Vec<u32>,
    pub xforms: Vec<UiXform>,
    pub clips: Vec<UiClip>,
    pub batches: Vec<UiBatch>,
}

impl UiDrawData {
    pub fn read(world: &World, root: Entity) -> Self {
        let bytes = |name: &str| world.blob(root, world.blob_id(name)?);
        UiDrawData {
            prims: pods(bytes(UI_PRIMS_BLOB)),
            order: pods(bytes(UI_ORDER_BLOB)),
            xforms: pods(bytes(UI_XFORMS_BLOB)),
            clips: pods(bytes(UI_CLIPS_BLOB)),
            batches: pods(bytes(UI_BATCHES_BLOB)),
        }
    }
}

/// What the `ui` pass uploaded and drew in the last frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct UiUploadStats {
    pub uploaded_bytes: u64,
    pub draws: u32,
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

/// The GPU copy of one root's draw list.
struct RootGpu {
    /// The [`UiDrawList::version`] uploaded; `None` before the first upload.
    version: Option<u32>,
    /// By [`ui_buffer`]; `BATCHES` holds [`batch_params`].
    buffers: [GpuBuffer; 5],
    batches: Vec<UiBatch>,
    /// What `buffers[BATCHES]` holds.
    params: Vec<u32>,
    /// Entries in the order list.
    order_len: u32,
}

/// The GPU copy of a [`UiDrawTexture`].
struct TextureGpu {
    entity: Entity,
    version: u32,
    texture: (TextureHandle, TextureViewHandle, TextureDesc),
}

/// Blob ids the `ui` pass reads.
struct Blobs {
    lists: [BlobId; 5],
    changes: BlobId,
    pixels: BlobId,
    written: BlobId,
    wgsl: BlobId,
    error: BlobId,
}

/// The `ui` pass's pipelines (one per blend mode, for the default material and each custom one)
/// and its GPU copies of the published draw lists and textures.
pub(crate) struct UiGpu {
    layout: Layout,
    variant: Variant,
    pipeline_layout: PipelineLayoutHandle,
    pipelines: Pipelines,
    /// By material entity bits.
    materials: BTreeMap<u64, Material>,
    roots: BTreeMap<Entity, RootGpu>,
    textures: BTreeMap<u32, TextureGpu>,
    placeholder: (TextureHandle, TextureViewHandle, TextureDesc),
    blobs: Blobs,
}

/// What one frame's `ui` pass draws.
#[derive(Clone)]
pub(crate) struct UiFrame {
    layout: Layout,
    pipelines: Pipelines,
    /// The custom materials that compiled.
    materials: BTreeMap<u64, Pipelines>,
    /// Per root, back to front: its buffers and batches.
    roots: Vec<([GpuBuffer; 5], Vec<UiBatch>)>,
    /// Texture id → texture, view and description; `UI_NO_TEXTURE` is the placeholder.
    textures: BTreeMap<u32, (TextureHandle, TextureViewHandle, TextureDesc)>,
}

/// The state UI textures rest in.
const SAMPLED: ResourceState = ResourceState::ShaderRead(ShaderStages::FRAGMENT);

/// The roots holding a draw list, back to front.
pub(crate) fn draw_lists(world: &mut World) -> Vec<(Entity, UiDrawList)> {
    let mut lists = vec![];
    world
        .query::<(Entity, &UiDrawList)>()
        .for_each(world, |(e, l)| lists.push((e, *l)));
    lists.sort_by_key(|(e, l)| (l.layer, e.to_bits()));
    lists
}

impl RootGpu {
    fn new(device: &mut Device) -> Result<Self> {
        let buffer = |d: &mut Device| GpuBuffer::new(d, 0, BufferUsage::STORAGE);
        Ok(RootGpu {
            version: None,
            buffers: [
                buffer(device)?,
                buffer(device)?,
                buffer(device)?,
                buffer(device)?,
                buffer(device)?,
            ],
            batches: vec![],
            params: vec![],
            order_len: 0,
        })
    }

    /// Uploads what changed in root `e`'s draw list since the version this copy holds. Returns
    /// bytes uploaded.
    fn sync(
        &mut self,
        device: &mut Device,
        world: &World,
        blobs: &Blobs,
        e: Entity,
        version: u32,
    ) -> Result<u64> {
        if self.version == Some(version) {
            return Ok(0);
        }
        // Ranges hold only for the publish right after the one uploaded.
        let step = self.version.map(|v| v.wrapping_add(1)) == Some(version);
        let changes: Vec<UiRange> = if step {
            pods(world.blob(e, blobs.changes))
        } else {
            vec![]
        };
        let mut bytes = 0;
        for k in [
            ui_buffer::PRIMS,
            ui_buffer::ORDER,
            ui_buffer::XFORMS,
            ui_buffer::CLIPS,
        ] {
            let i = k as usize;
            let data = world.blob(e, blobs.lists[i]).unwrap_or(&[]);
            let mut ranges = changes.iter().filter(|r| r.buffer == k).peekable();
            let ranged = matches!(k, ui_buffer::PRIMS | ui_buffer::XFORMS);
            let fits = data.len() as u64 <= self.buffers[i].size();
            if !step || (ranges.peek().is_some() && !(ranged && fits)) {
                self.buffers[i].write(device, data)?;
                bytes += data.len() as u64;
                continue;
            }
            for r in ranges {
                let (a, b) = (r.start as usize * STRIDES[i], r.end as usize * STRIDES[i]);
                let (a, b) = (a.min(data.len()), b.min(data.len()));
                if a < b {
                    self.buffers[i].write_at(device, a as u64, &data[a..b])?;
                    bytes += (b - a) as u64;
                }
            }
        }
        if !step || changes.iter().any(|r| r.buffer == ui_buffer::BATCHES) {
            self.batches = pods(world.blob(e, blobs.lists[ui_buffer::BATCHES as usize]));
        }
        let order = world.blob(e, blobs.lists[ui_buffer::ORDER as usize]);
        self.order_len = (order.map_or(0, <[u8]>::len) / 4) as u32;
        self.version = Some(version);
        Ok(bytes)
    }

    /// The batches that draw, cut to the order list.
    fn batches(&self) -> Vec<UiBatch> {
        self.batches
            .iter()
            .map(|&b| UiBatch {
                count: b.count.min(self.order_len.saturating_sub(b.first)),
                ..b
            })
            .collect()
    }

    fn destroy(self, device: &mut Device) -> Result<()> {
        self.buffers.into_iter().try_for_each(|b| b.destroy(device))
    }
}

impl UiGpu {
    pub fn new(device: &mut Device, variants: Variants, world: &mut World) -> Result<Self> {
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
        let placeholder = texture(device, 1, 1, &[0; 4])?;
        let mut blob = |name| world.register_blob(name);
        let blobs = Blobs {
            lists: UI_LIST_BLOBS.map(&mut blob),
            changes: blob(UI_CHANGES_BLOB),
            pixels: blob(PIXELS_BLOB),
            written: blob(UI_WRITTEN_BLOB),
            wgsl: blob(UI_WGSL_BLOB),
            error: blob(ERROR_BLOB),
        };
        Ok(UiGpu {
            layout,
            variant: variants.variant,
            pipeline_layout,
            pipelines,
            materials: BTreeMap::new(),
            roots: BTreeMap::new(),
            textures: BTreeMap::new(),
            placeholder,
            blobs,
        })
    }

    /// Uploads what changed in the draw `lists` ([`draw_lists`]) and the UI textures, and
    /// compiles the materials they use. `None` when there is nothing to draw.
    pub fn prepare(
        &mut self,
        device: &mut Device,
        world: &mut World,
        lists: &[(Entity, UiDrawList)],
        size: (u32, u32),
    ) -> Result<(Option<UiFrame>, UiUploadStats)> {
        let mut bytes = 0u64;
        let mut roots = BTreeMap::new();
        let mut frame_roots = vec![];
        for &(e, list) in lists {
            let mut root = match self.roots.remove(&e) {
                Some(r) => r,
                None => RootGpu::new(device)?,
            };
            bytes += root.sync(device, world, &self.blobs, e, list.version)?;
            let params = batch_params(&root.batches, size);
            if params != root.params {
                let data: &[u8] = bytemuck::cast_slice(&params);
                root.buffers[ui_buffer::BATCHES as usize].write(device, data)?;
                bytes += data.len() as u64;
                root.params = params;
            }
            frame_roots.push((root.buffers, root.batches()));
            roots.insert(e, root);
        }
        for (_, gone) in std::mem::replace(&mut self.roots, roots) {
            gone.destroy(device)?;
        }
        bytes += self.sync_textures(device, world)?;
        self.sync_materials(device, world)?;
        let draws = frame_roots
            .iter()
            .flat_map(|(_, b)| b)
            .filter(|b| b.count > 0)
            .count() as u32;
        let stats = UiUploadStats {
            uploaded_bytes: bytes,
            draws,
        };
        if draws == 0 {
            return Ok((None, stats));
        }
        let mut textures: BTreeMap<_, _> = (self.textures.iter())
            .map(|(&id, t)| (id, t.texture))
            .collect();
        textures.insert(UI_NO_TEXTURE, self.placeholder);
        let frame = UiFrame {
            layout: self.layout,
            pipelines: self.pipelines,
            materials: self
                .materials
                .iter()
                .filter_map(|(&id, (_, m))| Some((id, m.as_ref().ok()?.1)))
                .collect(),
            roots: frame_roots,
            textures,
        };
        Ok((Some(frame), stats))
    }

    /// Compiles the materials the drawn batches use that are new or changed, drops those no
    /// longer used, and keeps each material entity's error blob in step.
    fn sync_materials(&mut self, device: &mut Device, world: &mut World) -> Result<()> {
        let mut used = BTreeMap::new();
        for b in self.roots.values().flat_map(|r| &r.batches) {
            if let Some(m) = Entity::from_bits(b.material).filter(|_| b.material != 0) {
                let body = world.blob(m, self.blobs.wgsl).unwrap_or(&[]);
                used.insert(b.material, (m, String::from_utf8_lossy(body).into_owned()));
            }
        }
        let stale: Vec<u64> = self
            .materials
            .iter()
            .filter(|(id, (body, _))| used.get(id).is_none_or(|(_, b)| b != body))
            .map(|(&id, _)| id)
            .collect();
        for id in stale {
            match self.materials.remove(&id) {
                Some((_, Ok((module, pipelines)))) => {
                    for p in pipelines {
                        device.destroy(p)?;
                    }
                    device.destroy(module)?;
                }
                Some((_, Err(_))) => {
                    if let Some(m) = Entity::from_bits(id) {
                        world.set_blob(m, self.blobs.error, Vec::new());
                    }
                }
                None => {}
            }
        }
        for (id, (m, body)) in used {
            if self.materials.contains_key(&id) {
                continue;
            }
            let compiled = self.compile(device, &body);
            if let Err(error) = &compiled {
                log::warn!(
                    "UI material {id} does not compile; its nodes draw with the default material: {error}"
                );
                world.set_blob(m, self.blobs.error, error.as_bytes());
            }
            self.materials.insert(id, (body, compiled));
        }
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

    /// Creates, rewrites and destroys textures to match the [`UiDrawTexture`] entities. Returns
    /// bytes uploaded.
    fn sync_textures(&mut self, device: &mut Device, world: &mut World) -> Result<u64> {
        let mut published = vec![];
        world
            .query::<(Entity, &UiDrawTexture)>()
            .for_each(world, |(e, t)| published.push((e, *t)));
        let mut kept = BTreeMap::new();
        let (mut bytes, mut touched) = (0, vec![]);
        for (e, t) in published {
            let pixels = world.blob(e, self.blobs.pixels).unwrap_or(&[]);
            let full = u64::from(t.width) * u64::from(t.height) * 4;
            // Of two entities claiming one id, the first keeps it.
            if pixels.len() as u64 != full || kept.contains_key(&t.id) {
                continue;
            }
            match self.textures.remove(&t.id) {
                Some(old) if old.entity != e => destroy_texture(device, old.texture)?,
                None => {}
                Some(old) => {
                    let size = (old.texture.2.width, old.texture.2.height);
                    if old.version == t.version {
                        kept.insert(t.id, old);
                        continue;
                    }
                    if old.version.wrapping_add(1) == t.version && size == (t.width, t.height) {
                        let rects: Vec<[u32; 4]> = pods(world.blob(e, self.blobs.written));
                        for [x, y, w, h] in rects {
                            let (x, y) = (x.min(t.width), y.min(t.height));
                            let (w, h) = (w.min(t.width - x), h.min(t.height - y));
                            if w == 0 || h == 0 {
                                continue;
                            }
                            let rows: Vec<u8> = (y..y + h)
                                .flat_map(|r| {
                                    let start = ((r * t.width + x) * 4) as usize;
                                    &pixels[start..start + (w * 4) as usize]
                                })
                                .copied()
                                .collect();
                            let region = TextureRegion {
                                texture: old.texture.0,
                                mip: 0,
                                origin: [x, y, 0],
                                size: [w, h, 1],
                            };
                            device.write_texture(region, &rows, w * 4)?;
                            bytes += rows.len() as u64;
                            touched.push(old.texture.0);
                        }
                        kept.insert(
                            t.id,
                            TextureGpu {
                                version: t.version,
                                ..old
                            },
                        );
                        continue;
                    }
                    destroy_texture(device, old.texture)?;
                }
            }
            let texture = texture(device, t.width, t.height, pixels)?;
            bytes += pixels.len() as u64;
            kept.insert(
                t.id,
                TextureGpu {
                    entity: e,
                    version: t.version,
                    texture,
                },
            );
        }
        for (_, gone) in std::mem::replace(&mut self.textures, kept) {
            destroy_texture(device, gone.texture)?;
        }
        ready(device, &touched)?;
        Ok(bytes)
    }
}

fn destroy_texture(
    device: &mut Device,
    (t, v, _): (TextureHandle, TextureViewHandle, TextureDesc),
) -> Result<()> {
    device.destroy(v)?;
    device.destroy(t)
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

/// A sampled texture holding `rgba` (`width * height` texels), ready for the `ui` pass.
fn texture(
    device: &mut Device,
    width: u32,
    height: u32,
    rgba: &[u8],
) -> Result<(TextureHandle, TextureViewHandle, TextureDesc)> {
    let desc = TextureDesc::d2(
        TextureFormat::Rgba8Unorm,
        width.max(1),
        height.max(1),
        TextureUsage::SAMPLED | TextureUsage::COPY_DST,
    );
    let texture = device.create_texture(&desc)?;
    if !rgba.is_empty() {
        let region = TextureRegion {
            texture,
            mip: 0,
            origin: [0; 3],
            size: [width, height, 1],
        };
        device.write_texture(region, rgba, width * 4)?;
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
    /// Adds the `ui` pass: loads `out` and draws every root's batches over it, back to front.
    pub fn add_pass(self, g: &mut RenderGraph<'static>, binder: &Binder, out: TextureId) {
        const VS_FS: ShaderStages = ShaderStages::VERTEX.union(ShaderStages::FRAGMENT);
        let names = [
            "ui_prims",
            "ui_order",
            "ui_xforms",
            "ui_clips",
            "ui_batches",
        ];
        let ids: Vec<[BufferId; 5]> = self
            .roots
            .iter()
            .map(|(buffers, _)| std::array::from_fn(|i| buffers[i].import(g, names[i])))
            .collect();
        let textures: Vec<TextureId> = self
            .textures
            .values()
            .map(|&(t, _, desc)| g.import_texture("ui_texture", t, desc, SAMPLED, SAMPLED))
            .collect();
        let mut pass = g.add_pass("ui", PassKind::Render);
        for &id in ids.iter().flatten() {
            pass = pass.buffer(id, Access::StorageRead(VS_FS));
        }
        for id in textures {
            pass = pass.texture(id, Access::Sampled(ShaderStages::FRAGMENT));
        }
        let binder = binder.clone();
        pass.color_attachment(out, LoadOp::Load, StoreOp::Store)
            .record(move |ctx| {
                let mut pipeline = None;
                for (ids, (_, batches)) in ids.iter().zip(&self.roots) {
                    let buffers: Vec<BindingResource> = ids
                        .iter()
                        .map(|&id| BindingResource::whole(ctx.buffer(id)))
                        .collect();
                    let mut bound: Option<[u32; UI_BATCH_TEXTURES]> = None;
                    for (i, b) in batches.iter().enumerate() {
                        if b.count == 0 {
                            continue;
                        }
                        let blend = UiBlend::ALL
                            .get(b.blend as usize)
                            .copied()
                            .unwrap_or_default();
                        // A material that did not compile draws with the default one.
                        let material = Some(b.material).filter(|m| self.materials.contains_key(m));
                        if pipeline != Some((blend, material)) {
                            let set = material.map_or(&self.pipelines, |m| &self.materials[&m]);
                            ctx.push(Command::SetRenderPipeline(set[blend as usize]));
                            pipeline = Some((blend, material));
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
                        if blend == UiBlend::Lcd {
                            ctx.push(Command::SetBlendConstant(b.constant));
                        }
                        ctx.push(Command::Draw {
                            vertex_count: 6 * b.count,
                            instance_count: 1,
                            first_vertex: 6 * b.first,
                            first_instance: i as u32,
                        });
                    }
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
