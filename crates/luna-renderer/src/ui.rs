//! The `ui` passes: draw the UI draw lists another module (`luna.ui`) publishes on its root
//! entities ([`UiDrawList`]) onto the frame output after tonemapping and the debug overlay, or
//! into their target textures before the scene, blending in sRGB-encoded space (or linear space
//! for linear lists). A batch may draw into a layer of its root, an image that starts as a copy
//! of what is under it and that a later batch shows through its primitives' alpha.
//!
//! Every primitive is one fixed 96-byte [`UiPrim`]; the vertex shader pulls it through the order
//! list (6 vertices each) and the fragment shader evaluates its kind. One `Draw` per batch: the
//! command count depends on the batches, never on the primitive count. Only what a publish lists
//! in [`UI_CHANGES_BLOB`] and [`UI_WRITTEN_BLOB`] is uploaded, so an unchanged frame uploads
//! nothing.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::sync::{Arc, Mutex};

use bytemuck::{Pod, Zeroable};
use luna_ecs::{BlobId, ChangeFeed, ChangeLogKey, Entity, Poll, Registry, Symbol, component};
use luna_platform::log;
use luna_render_graph::{Access, BufferId, Name, PassKind, RenderGraph, TextureId};
use luna_resource::{ResourceKey, ResourceRef, VramCache};
use luna_rhi::*;

use crate::bindless::{Binder, Layout};
use crate::gpu::{GpuBuffer, OUTPUT_FORMAT, Variants, sampled};
use crate::shaders::{self, Variant};
use crate::slots::ERROR_BLOB;
use crate::{GpuTexture, PIXELS_BLOB, Texture};

/// No texture: a `UiPrim::texture` or `UiBatch::textures` entry that names none.
pub const UI_NO_TEXTURE: u32 = u32::MAX;
/// Textures one batch can sample.
pub const UI_BATCH_TEXTURES: usize = 8;
/// A `UiBatch::textures` id with this bit names layer `id & !UI_LAYER_TEXTURE` of its root (see
/// [`UiBatch::layer`]): the batch draws what that layer holds through its primitives' alpha.
pub const UI_LAYER_TEXTURE: u32 = 1 << 31;
/// [`UiDrawList::flags`]: the list blends in linear space (its sRGB-encoded colours and
/// textures are linearised in the shader); without a target it is drawn into a linear
/// `Rgba16Float` image that is then composited over the output with encoding.
pub const UI_LIST_LINEAR: u32 = 1;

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
/// up to [`UI_BATCH_TEXTURES`] textures, into layer `layer` of its root. A record of a root's
/// [`UI_BATCHES_BLOB`].
///
/// Layer 0 is the root's target. Layer `k > 0` is an image of the target's size that starts, when
/// a batch first draws into it or samples it, as a copy of the image the batch before drew into
/// (Godot's back buffer copy for a canvas group). A batch whose textures include
/// `UI_LAYER_TEXTURE | k` draws layer `k`'s colours where its primitives cover, scaled by their
/// alpha (Godot's clip-children material).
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
    /// The layer the batch draws into; 0 is the root's target.
    pub layer: u32,
    pub pad: u32,
}

const _: () = assert!(size_of::<UiBatch>() == 80);

component! {
    /// A UI root's draw list, published by the UI module and drawn by the `ui` passes. Its blobs
    /// hold the primitives ([`UI_PRIMS_BLOB`]), the order list ([`UI_ORDER_BLOB`]), transform
    /// and clip entries ([`UI_XFORMS_BLOB`], [`UI_CLIPS_BLOB`]) and the batches
    /// ([`UI_BATCHES_BLOB`]). Every publish adds one to `version` and lists in
    /// [`UI_CHANGES_BLOB`] what it changed, so the renderer uploads only that.
    ///
    /// Without a `target` the list is drawn over the frame output after the debug overlay (roots
    /// by `layer`, then entity). With one, a `GpuTexture` of format `RGBA8` or `RGBA16F` with
    /// `RENDER_TARGET` usage, it is drawn into that texture, cleared to `clear` first, before the
    /// scene passes, so materials sample it in the same frame. `flags`: [`UI_LIST_LINEAR`].
    pub struct UiDrawList {
        pub target: Option<Entity>,
        pub clear: [f32; 4],
        pub layer: i32,
        pub version: u32,
        pub flags: u32,
    }
}

component! {
    /// A texture UI primitives sample as texture `id`: `width * height` RGBA8 texels
    /// (sRGB-encoded, straight alpha, rows top to bottom) in [`PIXELS_BLOB`]. Every publish adds
    /// one to `version` and lists the rectangles it wrote in [`UI_WRITTEN_BLOB`].
    pub struct UiDrawTexture { pub id: u32, pub width: u32, pub height: u32, pub version: u32 }
}

component! {
    /// On a [`UiDrawTexture`] entity: its texels are those of entity `texture`, not a pixels blob
    /// of its own. Either a `GpuTexture` that is an `RGBA8` or `RGBA16F` render target (another
    /// root's target, a camera's), as drawn this frame, where a list drawing into that same
    /// texture samples nothing; or a material [`Texture`](crate::Texture) of the same size,
    /// whose GPU copy the UI samples where the renderer holds one of its own (the bindless path)
    /// and its texels otherwise.
    pub struct UiDrawTarget { pub texture: Option<Entity> }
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
    pub fn read(registry: &Registry, root: Entity) -> Self {
        let bytes = |name: &str| registry.blob(root, registry.blob_id(name)?);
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

/// The formats UI lists draw into: the output's, and linear images.
const FORMATS: [TextureFormat; 2] = [OUTPUT_FORMAT, TextureFormat::Rgba16Float];

/// Pipelines by target format ([`FORMATS`]).
type Formats = [Pipelines; 2];

fn format_index(format: TextureFormat) -> usize {
    usize::from(format == TextureFormat::Rgba16Float)
}

/// A custom material's function body and its shader and pipelines, or why it does not compile.
type Material = (String, std::result::Result<(ShaderHandle, Formats), String>);

/// A render-slot texture as the frame graph imports it: handle, description, current state.
pub(crate) type SlotTexture = (TextureHandle, TextureDesc, ResourceState);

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

/// The GPU copy of a [`UiDrawTexture`]: its entity, the version uploaded, and the material
/// [`Texture`] whose texels it copies, for one the renderer holds no copy of to share.
struct TextureGpu {
    entity: Entity,
    version: u32,
    source: Option<Entity>,
    texture: (TextureHandle, TextureViewHandle, TextureDesc),
}

/// The consumer name the UI textures' entries of the VRAM cache carry; an entry's number is the
/// texture id.
pub(crate) const UI_TEXTURES: &str = "luna-ui.textures";

/// A GPU texture, its view and description.
pub(crate) type Shared = (TextureHandle, TextureViewHandle, TextureDesc);

/// Blob ids the `ui` pass reads.
struct Blobs {
    lists: [BlobId; 5],
    changes: BlobId,
    pixels: BlobId,
    written: BlobId,
    wgsl: BlobId,
    error: BlobId,
}

/// The `ui` passes' pipelines (per target format one per blend mode, for the default material
/// and each custom one) and their GPU copies of the published draw lists and textures.
pub(crate) struct UiGpu {
    layout: Layout,
    variant: Variant,
    pipeline_layout: PipelineLayoutHandle,
    pipelines: Formats,
    /// Composites a linear image over the output.
    composite: RenderPipelineHandle,
    /// By material entity bits.
    materials: BTreeMap<u64, Material>,
    roots: BTreeMap<Entity, RootGpu>,
    /// The resident textures: each is an entry of the engine's VRAM cache, pinned in the frames
    /// whose batches sample it, and evicted as any consumer's entries are.
    textures: BTreeMap<u32, TextureGpu>,
    cache: Arc<Mutex<VramCache>>,
    consumer: Symbol,
    pins: BTreeMap<u32, ResourceRef>,
    /// Follows the material textures some UI textures copy.
    sources: ChangeFeed,
    placeholder: (TextureHandle, TextureViewHandle, TextureDesc),
    blobs: Blobs,
}

/// One root as a frame draws it.
#[derive(Clone)]
struct FrameRoot {
    /// What its passes are called, and its passes drawing into a layer.
    name: Name,
    layer_name: Name,
    buffers: [GpuBuffer; 5],
    /// The batches that draw, with their index in the root's list.
    batches: Vec<(u32, UiBatch)>,
    /// `None`: the frame output.
    target: Option<SlotTexture>,
    clear: [f32; 4],
    linear: bool,
}

/// What one frame's `ui` passes draw.
#[derive(Clone)]
pub(crate) struct UiFrame {
    layout: Layout,
    pipelines: Formats,
    composite: RenderPipelineHandle,
    /// The custom materials that compiled.
    materials: BTreeMap<u64, Formats>,
    /// Offscreen roots, then the others back to front.
    roots: Vec<FrameRoot>,
    /// Texture id → texture, view and description; `UI_NO_TEXTURE` is the placeholder.
    textures: BTreeMap<u32, (TextureHandle, TextureViewHandle, TextureDesc)>,
    /// Texture id → the render-slot texture a [`UiDrawTarget`] names.
    sources: BTreeMap<u32, SlotTexture>,
}

/// The state UI textures rest in.
const SAMPLED: ResourceState = ResourceState::ShaderRead(ShaderStages::FRAGMENT);

const VS_FS: ShaderStages = ShaderStages::VERTEX.union(ShaderStages::FRAGMENT);

/// The roots holding a draw list, back to front.
pub(crate) fn draw_lists(registry: &mut Registry) -> Vec<(Entity, UiDrawList)> {
    let mut lists = vec![];
    registry
        .query::<(Entity, &UiDrawList)>()
        .for_each(registry, |(e, l)| lists.push((e, *l)));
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
        registry: &Registry,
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
            pods(registry.blob(e, blobs.changes))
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
            let data = registry.blob(e, blobs.lists[i]).unwrap_or(&[]);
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
            self.batches = pods(registry.blob(e, blobs.lists[ui_buffer::BATCHES as usize]));
        }
        let order = registry.blob(e, blobs.lists[ui_buffer::ORDER as usize]);
        self.order_len = (order.map_or(0, <[u8]>::len) / 4) as u32;
        self.version = Some(version);
        Ok(bytes)
    }

    /// The batches that draw, cut to the order list, with their index in the list.
    fn batches(&self) -> Vec<(u32, UiBatch)> {
        (0..)
            .zip(&self.batches)
            .map(|(i, &b)| {
                let count = b.count.min(self.order_len.saturating_sub(b.first));
                (i, UiBatch { count, ..b })
            })
            .filter(|(_, b)| b.count > 0)
            .collect()
    }

    fn destroy(self, device: &mut Device) -> Result<()> {
        self.buffers.into_iter().try_for_each(|b| b.destroy(device))
    }
}

impl UiGpu {
    pub fn new(device: &mut Device, variants: Variants, registry: &mut Registry) -> Result<Self> {
        const READ: BindingKind = BindingKind::StorageBuffer {
            read_only: true,
            dynamic_offset: false,
        };
        let mut kinds = vec![READ; 5];
        kinds.extend([sampled(SampleType::UnfilterableFloat); UI_BATCH_TEXTURES]);
        let (module, layout, pipeline_layout) =
            variants.layouts(device, shaders::ui, VS_FS, &kinds)?;
        let pipelines = formats(device, module, pipeline_layout)?;
        let composite = pipeline(
            device,
            (module, "ui_composite_vs", "ui_composite_fs"),
            pipeline_layout,
            OUTPUT_FORMAT,
            BlendMode::PremultipliedAlpha,
        )?;
        let placeholder = texture(device, 1, 1, &[0; 4])?;
        let mut blob = |name| registry.register_blob(name);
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
            composite,
            materials: BTreeMap::new(),
            roots: BTreeMap::new(),
            textures: BTreeMap::new(),
            cache: luna_resource::vram(registry),
            consumer: registry.intern(UI_TEXTURES),
            pins: BTreeMap::new(),
            sources: ChangeFeed::default(),
            placeholder,
            blobs,
        })
    }

    /// Uploads what changed in the draw `lists` ([`draw_lists`]) and the UI textures, and
    /// compiles the materials they use. `size` is the frame's; `targets` finds the render-slot
    /// texture of a list's target (a list whose target it does not find is not drawn);
    /// `shared` holds the material textures the renderer has GPU copies of for the UI to
    /// sample ([`shown_textures`]). `None` when there is nothing to draw.
    pub fn prepare(
        &mut self,
        device: &mut Device,
        registry: &mut Registry,
        lists: &[(Entity, UiDrawList)],
        size: (u32, u32),
        targets: impl Fn(Entity) -> Option<SlotTexture>,
        shared: &BTreeMap<Entity, Shared>,
    ) -> Result<(Option<UiFrame>, UiUploadStats)> {
        let mut bytes = 0u64;
        let mut roots = BTreeMap::new();
        let (mut offscreen, mut screen) = (vec![], vec![]);
        for &(e, list) in lists {
            let target = match list.target {
                Some(t) => match targets(t) {
                    Some(t) => Some(t),
                    None => continue,
                },
                None => None,
            };
            let mut root = match self.roots.remove(&e) {
                Some(r) => r,
                None => RootGpu::new(device)?,
            };
            bytes += root.sync(device, registry, &self.blobs, e, list.version)?;
            let linear = list.flags & UI_LIST_LINEAR != 0;
            let target_size = target.map_or(size, |(_, d, _)| (d.width, d.height));
            let params = batch_params(&root.batches, target_size, linear);
            if params != root.params {
                let data: &[u8] = bytemuck::cast_slice(&params);
                root.buffers[ui_buffer::BATCHES as usize].write(device, data)?;
                bytes += data.len() as u64;
                root.params = params;
            }
            let frame_root = FrameRoot {
                name: match target {
                    Some(_) => Name::indexed("ui.", e.to_bits()),
                    None => "ui".into(),
                },
                layer_name: match target {
                    Some(_) => Name::indexed("ui.layer.", e.to_bits()),
                    None => "ui.layer".into(),
                },
                buffers: root.buffers,
                batches: root.batches(),
                target,
                clear: list.clear,
                linear,
            };
            match target {
                Some(_) => offscreen.push(frame_root),
                None => screen.push(frame_root),
            }
            roots.insert(e, root);
        }
        for (_, gone) in std::mem::replace(&mut self.roots, roots) {
            gone.destroy(device)?;
        }
        offscreen.append(&mut screen);
        let frame_roots = offscreen;
        let sampled: BTreeSet<u32> = (frame_roots.iter())
            .flat_map(|r| &r.batches)
            .flat_map(|(_, b)| b.textures)
            .collect();
        bytes += self.sync_textures(device, registry, &sampled, shared)?;
        self.sync_materials(device, registry)?;
        let draws = frame_roots.iter().map(|r| r.batches.len() as u32).sum();
        let stats = UiUploadStats {
            uploaded_bytes: bytes,
            draws,
        };
        // Offscreen targets are cleared even when nothing draws into them.
        if draws == 0 && frame_roots.iter().all(|r| r.target.is_none()) {
            return Ok((None, stats));
        }
        let mut textures: BTreeMap<_, _> = (self.textures.iter())
            .map(|(&id, t)| (id, t.texture))
            .collect();
        textures.insert(UI_NO_TEXTURE, self.placeholder);
        let mut named = vec![];
        registry
            .query::<(&UiDrawTexture, &UiDrawTarget)>()
            .for_each(registry, |(t, s)| named.push((t.id, s.texture)));
        for (id, t) in &named {
            if let Some(&copy) = t.and_then(|t| shared.get(&t)) {
                textures.insert(*id, copy);
            }
        }
        let sources = (named.into_iter())
            .filter_map(|(id, t)| Some((id, targets(t?)?)))
            .collect();
        let frame = UiFrame {
            layout: self.layout,
            pipelines: self.pipelines,
            composite: self.composite,
            materials: self
                .materials
                .iter()
                .filter_map(|(&id, (_, m))| Some((id, m.as_ref().ok()?.1)))
                .collect(),
            roots: frame_roots,
            textures,
            sources,
        };
        Ok((Some(frame), stats))
    }

    /// Compiles the materials the drawn batches use that are new or changed, drops those no
    /// longer used, and keeps each material entity's error blob in step.
    fn sync_materials(&mut self, device: &mut Device, registry: &mut Registry) -> Result<()> {
        let mut used = BTreeMap::new();
        for b in self.roots.values().flat_map(|r| &r.batches) {
            if let Some(m) = Entity::from_bits(b.material).filter(|_| b.material != 0) {
                let body = registry.blob(m, self.blobs.wgsl).unwrap_or(&[]);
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
                Some((_, Ok((module, formats)))) => {
                    for p in formats.into_iter().flatten() {
                        device.destroy(p)?;
                    }
                    device.destroy(module)?;
                }
                Some((_, Err(_))) => {
                    if let Some(m) = Entity::from_bits(id) {
                        registry.set_blob(m, self.blobs.error, Vec::new());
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
                registry.set_blob(m, self.blobs.error, error.as_bytes());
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
    ) -> std::result::Result<(ShaderHandle, Formats), String> {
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
        match formats(device, module, self.pipeline_layout) {
            Ok(p) => Ok((module, p)),
            Err(e) => {
                let _ = device.destroy(module);
                Err(e.to_string())
            }
        }
    }

    /// Creates, rewrites and destroys textures to match the [`UiDrawTexture`] entities, by the
    /// resource policy: a texture the frame's batches sample (`sampled`) is uploaded if it is not
    /// resident and pinned; one they do not sample is released, so idle time and the budget
    /// shared with the other consumers can take it, and uploaded again from its blob by the
    /// frame that samples it again. A texture naming a material [`Texture`] is the renderer's
    /// copy when `shared` holds one, and a copy of its texels otherwise. Returns bytes uploaded.
    fn sync_textures(
        &mut self,
        device: &mut Device,
        registry: &mut Registry,
        sampled: &BTreeSet<u32>,
        shared: &BTreeMap<Entity, Shared>,
    ) -> Result<u64> {
        let now = luna_resource::now_ms(registry);
        let policy = luna_resource::settings(registry);
        let (component, pixels) = (registry.register::<Texture>(), self.blobs.pixels);
        let changed: Option<HashSet<Entity>> = match self.sources.poll(registry, |_| {
            vec![
                ChangeLogKey::Component(component),
                ChangeLogKey::Blob(pixels),
            ]
        }) {
            Poll::Changed(changed) => Some(changed.into_iter().collect()),
            Poll::Nothing => Some(HashSet::new()),
            Poll::Missed => None,
        };
        self.free_evicted(device)?;
        let mut published = vec![];
        registry
            .query::<(Entity, &UiDrawTexture)>()
            .for_each(registry, |(e, t)| published.push((e, *t)));
        let cache = self.cache.clone();
        let mut cache = cache.lock().unwrap();
        let consumer = self.consumer;
        let key = |id: u32| ResourceKey {
            consumer,
            id: u64::from(id),
        };
        let mut kept = BTreeMap::new();
        let (mut bytes, mut touched) = (0, vec![]);
        for (e, t) in published {
            // A render target's texels stay on the GPU, and so do those of a material texture
            // the renderer holds.
            let source = registry.get::<UiDrawTarget>(e).map(|s| s.texture);
            let source = match source {
                None => None,
                Some(Some(m))
                    if registry.get::<Texture>(m).is_some()
                        && registry.get::<GpuTexture>(m).is_none()
                        && !shared.contains_key(&m) =>
                {
                    Some(m)
                }
                Some(_) => continue,
            };
            let pixels = registry.blob(source.unwrap_or(e), pixels).unwrap_or(&[]);
            let full = u64::from(t.width) * u64::from(t.height) * 4;
            // Of two entities claiming one id, the first keeps it.
            if pixels.len() as u64 != full || kept.contains_key(&t.id) {
                continue;
            }
            let stale = source.is_some_and(|m| changed.as_ref().is_none_or(|c| c.contains(&m)));
            match self.textures.remove(&t.id) {
                Some(old) if old.entity != e || old.source != source || stale => {
                    self.forget(device, &mut cache, t.id, old)?
                }
                None => {}
                Some(old) => {
                    let size = (old.texture.2.width, old.texture.2.height);
                    if old.version == t.version {
                        kept.insert(t.id, old);
                        continue;
                    }
                    if old.version.wrapping_add(1) == t.version && size == (t.width, t.height) {
                        let rects: Vec<[u32; 4]> = pods(registry.blob(e, self.blobs.written));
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
                    self.forget(device, &mut cache, t.id, old)?;
                }
            }
            // One the frame does not sample waits for a frame that does.
            if !sampled.contains(&t.id) {
                continue;
            }
            let texture = texture(device, t.width, t.height, pixels)?;
            bytes += pixels.len() as u64;
            cache.insert(key(t.id), full, now);
            kept.insert(
                t.id,
                TextureGpu {
                    entity: e,
                    version: t.version,
                    source,
                    texture,
                },
            );
        }
        for (id, gone) in std::mem::replace(&mut self.textures, kept) {
            self.forget(device, &mut cache, id, gone)?;
        }
        // Pins follow what the frame samples; then the budget takes the textures, of any
        // consumer, used longest ago.
        let released: Vec<u32> = (self.pins.keys())
            .filter(|id| !sampled.contains(id))
            .copied()
            .collect();
        for id in released {
            cache.release(self.pins.remove(&id).unwrap(), now);
        }
        for &id in self.textures.keys() {
            if sampled.contains(&id)
                && !self.pins.contains_key(&id)
                && let Some(r) = cache.find(&key(id))
                && cache.acquire(r, now)
            {
                self.pins.insert(id, r);
            }
        }
        cache.set_policy(policy.vram_budget_bytes(), u64::from(policy.idle_ms));
        cache.sweep_when_due(now);
        drop(cache);
        self.free_evicted(device)?;
        ready(device, &touched)?;
        Ok(bytes)
    }

    /// Destroys texture `id`'s GPU copy and takes its entry out of the VRAM cache.
    fn forget(
        &mut self,
        device: &mut Device,
        cache: &mut VramCache,
        id: u32,
        gone: TextureGpu,
    ) -> Result<()> {
        self.pins.remove(&id);
        cache.remove_key(&ResourceKey {
            consumer: self.consumer,
            id: u64::from(id),
        });
        destroy_texture(device, gone.texture)
    }

    /// Destroys the textures the VRAM cache evicted.
    fn free_evicted(&mut self, device: &mut Device) -> Result<()> {
        let evicted = self.cache.lock().unwrap().take_evicted(self.consumer);
        for e in evicted {
            if let Some(gone) = self.textures.remove(&(e.key.id as u32)) {
                self.pins.remove(&(e.key.id as u32));
                destroy_texture(device, gone.texture)?;
            }
        }
        Ok(())
    }
}

impl Drop for UiGpu {
    /// The UI's entries leave the VRAM cache with the renderer that held them.
    fn drop(&mut self) {
        let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        for &id in self.textures.keys() {
            cache.remove_key(&ResourceKey {
                consumer: self.consumer,
                id: u64::from(id),
            });
        }
        cache.take_evicted(self.consumer);
    }
}

/// The material [`Texture`]s the published UI lists sample through a [`UiDrawTarget`] this
/// frame: the renderer makes them resident and pinned as it does the ones a view draws.
pub(crate) fn shown_textures(registry: &mut Registry) -> Vec<Entity> {
    let mut named = BTreeMap::new();
    registry
        .query::<(&UiDrawTexture, &UiDrawTarget)>()
        .for_each(registry, |(t, s)| {
            if let Some(e) = s.texture {
                named.insert(t.id, e);
            }
        });
    named.retain(|_, &mut e| {
        registry.get::<Texture>(e).is_some() && registry.get::<GpuTexture>(e).is_none()
    });
    if named.is_empty() {
        return vec![];
    }
    let blob = registry.register_blob(UI_BATCHES_BLOB);
    let mut shown: Vec<Entity> = (draw_lists(registry).into_iter())
        .flat_map(|(root, _)| pods::<UiBatch>(registry.blob(root, blob)))
        .filter(|b| b.count > 0)
        .flat_map(|b| b.textures)
        .filter_map(|id| named.get(&id).copied())
        .collect();
    shown.sort_unstable();
    shown.dedup();
    shown
}

fn destroy_texture(
    device: &mut Device,
    (t, v, _): (TextureHandle, TextureViewHandle, TextureDesc),
) -> Result<()> {
    device.destroy(v)?;
    device.destroy(t)
}

/// A pipeline of the UI shader `module`'s entries drawing into `format` with `blend`.
fn pipeline(
    device: &mut Device,
    (module, vertex, fragment): (ShaderHandle, &str, &str),
    layout: PipelineLayoutHandle,
    format: TextureFormat,
    blend: BlendMode,
) -> Result<RenderPipelineHandle> {
    device.create_render_pipeline(&RenderPipelineDesc {
        layout,
        vertex: ShaderEntry::new(module, vertex),
        vertex_buffers: vec![],
        fragment: Some(ShaderEntry::new(module, fragment)),
        color_targets: vec![ColorTarget { format, blend }],
        primitive: PrimitiveState {
            cull: CullMode::None,
            ..PrimitiveState::default()
        },
        depth: None,
    })
}

/// Per target format, one pipeline per blend mode of the UI shader `module`.
fn formats(
    device: &mut Device,
    module: ShaderHandle,
    layout: PipelineLayoutHandle,
) -> Result<Formats> {
    let mut out = [[None; 7]; 2];
    for (set, format) in out.iter_mut().zip(FORMATS) {
        for (p, blend) in set.iter_mut().zip(UiBlend::ALL) {
            let entries = (module, "ui_vs", "ui_fs");
            *p = Some(pipeline(device, entries, layout, format, blend.rhi())?);
        }
    }
    // All filled above.
    Ok(out.map(|set| set.map(Option::unwrap)))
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

/// `params` word 3 of a batch: blend in linear space.
const PARAM_LINEAR: u32 = 1;
/// `params` word 3 of a batch: from this bit, one more than the slot of the layer it shows.
const PARAM_LAYER_SHIFT: u32 = 8;

/// Per batch, three `vec4u`: its texture ids, then (root scale bits, target width, height,
/// flags: [`PARAM_LINEAR`], the layer slot at [`PARAM_LAYER_SHIFT`]).
fn batch_params(batches: &[UiBatch], (width, height): (u32, u32), linear: bool) -> Vec<u32> {
    batches
        .iter()
        .flat_map(|b| {
            let layer = b
                .textures
                .iter()
                .position(|t| t & UI_LAYER_TEXTURE != 0 && *t != UI_NO_TEXTURE);
            let slot = layer.map_or(0, |s| s as u32 + 1);
            let flags = (u32::from(linear) * PARAM_LINEAR) | (slot << PARAM_LAYER_SHIFT);
            let mut p = [0u32; 12];
            p[..8].copy_from_slice(&b.textures);
            p[8..].copy_from_slice(&[b.scale.to_bits(), width, height, flags]);
            p
        })
        .collect()
}

/// The graph's imports of one frame's UI data: per root its buffers, the UI textures, and the
/// render-slot textures shown by id.
pub(crate) struct UiImports {
    buffers: Vec<[BufferId; 5]>,
    textures: Vec<TextureId>,
    sources: BTreeMap<u32, TextureId>,
}

impl UiFrame {
    /// Imports the buffers and textures every `ui` pass reads; `import` imports a render-slot
    /// texture (once per graph).
    pub fn import(
        &self,
        g: &mut RenderGraph<'static>,
        mut import: impl FnMut(&mut RenderGraph<'static>, SlotTexture) -> TextureId,
    ) -> UiImports {
        let names = [
            "ui_prims",
            "ui_order",
            "ui_xforms",
            "ui_clips",
            "ui_batches",
        ];
        UiImports {
            buffers: (self.roots.iter())
                .map(|r| std::array::from_fn(|i| r.buffers[i].import(g, names[i])))
                .collect(),
            textures: (self.textures.values())
                .map(|&(t, _, desc)| g.import_texture("ui_texture", t, desc, SAMPLED, SAMPLED))
                .collect(),
            sources: (self.sources.iter())
                .map(|(&id, &t)| (id, import(g, t)))
                .collect(),
        }
    }

    /// The render-slot textures the offscreen roots draw into.
    pub fn targets(&self) -> impl Iterator<Item = SlotTexture> + '_ {
        self.roots.iter().filter_map(|r| r.target)
    }

    /// Adds the passes of the roots with targets: each target is cleared and drawn into.
    /// `import` imports a render-slot texture (once per graph).
    pub fn add_offscreen_passes(
        &self,
        g: &mut RenderGraph<'static>,
        binder: &Binder,
        imports: &UiImports,
        mut import: impl FnMut(&mut RenderGraph<'static>, SlotTexture) -> TextureId,
    ) {
        for (i, root) in self.roots.iter().enumerate() {
            let Some(target) = root.target else { continue };
            let id = import(g, target);
            self.add_root(g, binder, imports, i, (id, target.1), Some(root.clear));
        }
    }

    /// Adds the passes of the roots without a target over `out`, back to front.
    pub fn add_passes(
        &self,
        g: &mut RenderGraph<'static>,
        binder: &Binder,
        imports: &UiImports,
        out: (TextureId, TextureDesc),
    ) {
        for (i, root) in self.roots.iter().enumerate() {
            if root.target.is_some() {
                continue;
            }
            if !root.linear {
                self.add_root(g, binder, imports, i, out, None);
                continue;
            }
            // Drawn into a linear image first, then encoded over the output.
            let desc = TextureDesc::d2(
                TextureFormat::Rgba16Float,
                out.1.width,
                out.1.height,
                layer_usage(),
            );
            let linear = g.create_texture("ui_linear", desc);
            self.add_root(g, binder, imports, i, (linear, desc), Some([0.0; 4]));
            let (layout, pipeline, binder) = (self.layout, self.composite, binder.clone());
            let ids = imports.buffers[i];
            let placeholder = self.textures[&UI_NO_TEXTURE].1;
            let mut pass = g.add_pass("ui.composite", PassKind::Render);
            for id in ids {
                pass = pass.buffer(id, Access::StorageRead(VS_FS));
            }
            pass.texture(linear, Access::Sampled(ShaderStages::FRAGMENT))
                .color_attachment(out.0, LoadOp::Load, StoreOp::Store)
                .record(move |ctx| {
                    let mut res: Vec<BindingResource> = ids
                        .iter()
                        .map(|&id| BindingResource::whole(ctx.buffer(id)))
                        .collect();
                    let view = ctx.texture_view(linear, ViewDimension::D2, TextureRange::ALL)?;
                    res.push(BindingResource::TextureView(view));
                    res.extend(
                        (1..UI_BATCH_TEXTURES).map(|_| BindingResource::TextureView(placeholder)),
                    );
                    ctx.push(Command::SetRenderPipeline(pipeline));
                    binder.bind(ctx, layout, &res)?;
                    ctx.push(Command::Draw {
                        vertex_count: 3,
                        instance_count: 1,
                        first_vertex: 0,
                        first_instance: 0,
                    });
                    Ok(())
                });
        }
    }

    /// Adds the passes drawing root `i` into `target`: one per run of batches drawing into one
    /// layer, after copies that start the layers. With `clear`, the target is cleared first.
    fn add_root(
        &self,
        g: &mut RenderGraph<'static>,
        binder: &Binder,
        imports: &UiImports,
        i: usize,
        (target, desc): (TextureId, TextureDesc),
        clear: Option<[f32; 4]>,
    ) {
        let root = &self.roots[i];
        let format = format_index(desc.format);
        let layer_desc = TextureDesc::d2(desc.format, desc.width, desc.height, layer_usage());
        let mut layers: BTreeMap<u32, TextureId> = BTreeMap::new();
        let mut clear = clear.map(|c| LoadOp::Clear(c.map(f64::from)));
        let mut last = target;
        for run in root.batches.chunk_by(|a, b| a.1.layer == b.1.layer) {
            let k = run[0].1.layer;
            let sampled = run
                .iter()
                .flat_map(|(_, b)| b.textures)
                .filter(|&t| t & UI_LAYER_TEXTURE != 0 && t != UI_NO_TEXTURE)
                .map(|t| t & !UI_LAYER_TEXTURE);
            for n in sampled.chain((k != 0).then_some(k)) {
                if layers.contains_key(&n) {
                    continue;
                }
                if let Some(load) = clear.take() {
                    clear_pass(g, root.name, target, load);
                }
                let layer = g.create_texture("ui_layer", layer_desc);
                copy_pass(g, last, layer, layer_desc);
                layers.insert(n, layer);
            }
            let into = if k == 0 { target } else { layers[&k] };
            let load = match clear.take_if(|_| k == 0) {
                Some(load) => load,
                None => LoadOp::Load,
            };
            self.draw_pass(g, binder, imports, i, run, &layers, format, (into, load));
            last = into;
        }
        if let Some(load) = clear {
            clear_pass(g, root.name, target, load);
        }
    }

    /// One render pass drawing `run`, batches of root `i` into one image.
    #[allow(clippy::too_many_arguments)]
    fn draw_pass(
        &self,
        g: &mut RenderGraph<'static>,
        binder: &Binder,
        imports: &UiImports,
        i: usize,
        run: &[(u32, UiBatch)],
        layers: &BTreeMap<u32, TextureId>,
        format: usize,
        (into, load): (TextureId, LoadOp<[f64; 4]>),
    ) {
        let ids = imports.buffers[i];
        let name = match run[0].1.layer {
            0 => self.roots[i].name,
            _ => self.roots[i].layer_name,
        };
        let mut pass = g.add_pass(name, PassKind::Render);
        for id in ids {
            pass = pass.buffer(id, Access::StorageRead(VS_FS));
        }
        for &id in &imports.textures {
            pass = pass.texture(id, Access::Sampled(ShaderStages::FRAGMENT));
        }
        let shown: BTreeMap<u32, TextureId> = run
            .iter()
            .flat_map(|(_, b)| b.textures)
            .filter_map(|t| {
                let n = t & !UI_LAYER_TEXTURE;
                (t & UI_LAYER_TEXTURE != 0 && t != UI_NO_TEXTURE).then(|| (t, layers[&n]))
            })
            .collect();
        for &id in shown.values() {
            pass = pass.texture(id, Access::Sampled(ShaderStages::FRAGMENT));
        }
        // Render-slot textures the run shows, except the one it draws into.
        let sources: BTreeMap<u32, TextureId> = run
            .iter()
            .flat_map(|(_, b)| b.textures)
            .filter_map(|t| Some((t, *imports.sources.get(&t)?)))
            .filter(|&(_, id)| id != into)
            .collect();
        let mut declared: Vec<TextureId> = vec![];
        for &id in sources.values() {
            if !declared.contains(&id) {
                declared.push(id);
                pass = pass.texture(id, Access::Sampled(ShaderStages::FRAGMENT));
            }
        }
        let pipelines = self.pipelines[format];
        let materials: BTreeMap<u64, Pipelines> = self
            .materials
            .iter()
            .map(|(&m, f)| (m, f[format]))
            .collect();
        let textures: BTreeMap<u32, TextureViewHandle> =
            self.textures.iter().map(|(&id, t)| (id, t.1)).collect();
        let (layout, binder, run) = (self.layout, binder.clone(), run.to_vec());
        pass.color_attachment(into, load, StoreOp::Store)
            .record(move |ctx| {
                let buffers: Vec<BindingResource> = ids
                    .iter()
                    .map(|&id| BindingResource::whole(ctx.buffer(id)))
                    .collect();
                let mut pipeline = None;
                let mut bound: Option<[u32; UI_BATCH_TEXTURES]> = None;
                for (i, b) in run {
                    let blend = UiBlend::ALL
                        .get(b.blend as usize)
                        .copied()
                        .unwrap_or_default();
                    // A material that did not compile draws with the default one.
                    let material = Some(b.material).filter(|m| materials.contains_key(m));
                    if pipeline != Some((blend, material)) {
                        let set = material.map_or(&pipelines, |m| &materials[&m]);
                        ctx.push(Command::SetRenderPipeline(set[blend as usize]));
                        pipeline = Some((blend, material));
                        // A new pipeline starts without bind groups on some backends.
                        bound = None;
                    }
                    if bound != Some(b.textures) {
                        let mut res = buffers.clone();
                        for id in b.textures {
                            let view = match shown.get(&id).or_else(|| sources.get(&id)) {
                                Some(&image) => {
                                    ctx.texture_view(image, ViewDimension::D2, TextureRange::ALL)?
                                }
                                None => *textures.get(&id).unwrap_or(&textures[&UI_NO_TEXTURE]),
                            };
                            res.push(BindingResource::TextureView(view));
                        }
                        binder.bind(ctx, layout, &res)?;
                        bound = Some(b.textures);
                    }
                    if blend == UiBlend::Lcd {
                        ctx.push(Command::SetBlendConstant(b.constant));
                    }
                    ctx.push(Command::Draw {
                        vertex_count: 6 * b.count,
                        instance_count: 1,
                        first_vertex: 6 * b.first,
                        first_instance: i,
                    });
                }
                Ok(())
            });
    }
}

/// Usage of the images UI roots draw into besides the output and render-slot textures.
fn layer_usage() -> TextureUsage {
    TextureUsage::RENDER_TARGET
        | TextureUsage::SAMPLED
        | TextureUsage::COPY_SRC
        | TextureUsage::COPY_DST
}

/// A render pass that only clears `target`.
fn clear_pass(g: &mut RenderGraph<'static>, name: Name, target: TextureId, load: LoadOp<[f64; 4]>) {
    g.add_pass(name, PassKind::Render)
        .color_attachment(target, load, StoreOp::Store)
        .record(|_| Ok(()));
}

/// Copies all of `src` into `dst` (both `desc`'s size and format).
fn copy_pass(g: &mut RenderGraph<'static>, src: TextureId, dst: TextureId, desc: TextureDesc) {
    g.add_pass("ui.layer_copy", PassKind::Transfer)
        .texture(src, Access::CopySrc)
        .texture(dst, Access::CopyDst)
        .record(move |ctx| {
            let region = |texture| TextureRegion {
                texture,
                mip: 0,
                origin: [0; 3],
                size: [desc.width, desc.height, 1],
            };
            let (src, dst) = (region(ctx.texture(src)), region(ctx.texture(dst)));
            ctx.push(Command::CopyTextureToTexture { src, dst });
            Ok(())
        });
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
