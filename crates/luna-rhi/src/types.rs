//! Handles and resource descriptors.

use bitflags::bitflags;

macro_rules! handles {
    ($($name:ident),* $(,)?) => {
        $(
            /// Copy id of a backend object, valid only on the device that created it: slot index,
            /// generation and the epoch of the device's object pool.
            #[repr(transparent)]
            #[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
            pub struct $name(pub(crate) u64);

            impl From<$name> for AnyHandle {
                fn from(h: $name) -> Self {
                    AnyHandle::$name(h)
                }
            }
        )*

        /// Any handle, for `destroy`.
        #[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
        pub enum AnyHandle {
            $($name($name)),*
        }
    };
}

handles!(
    BufferHandle,
    TextureHandle,
    TextureViewHandle,
    SamplerHandle,
    ShaderHandle,
    BindGroupLayoutHandle,
    PipelineLayoutHandle,
    BindGroupHandle,
    ComputePipelineHandle,
    RenderPipelineHandle,
    QuerySetHandle,
    SurfaceHandle,
);

bitflags! {
    #[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
    pub struct BufferUsage: u32 {
        const VERTEX = 1 << 0;
        const INDEX = 1 << 1;
        const UNIFORM = 1 << 2;
        const STORAGE = 1 << 3;
        const INDIRECT = 1 << 4;
        const COPY_SRC = 1 << 5;
        const COPY_DST = 1 << 6;
        const QUERY_RESOLVE = 1 << 7;
    }

    #[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
    pub struct TextureUsage: u32 {
        const COPY_SRC = 1 << 0;
        const COPY_DST = 1 << 1;
        const SAMPLED = 1 << 2;
        const STORAGE = 1 << 3;
        const RENDER_TARGET = 1 << 4;
    }

    #[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
    pub struct ShaderStages: u32 {
        const VERTEX = 1 << 0;
        const FRAGMENT = 1 << 1;
        const COMPUTE = 1 << 2;
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct BufferDesc {
    pub size: u64,
    pub usage: BufferUsage,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum TextureFormat {
    R8Unorm,
    Rgba8Unorm,
    Rgba8UnormSrgb,
    Bgra8Unorm,
    Bgra8UnormSrgb,
    R32Uint,
    Rg32Uint,
    Rgba32Uint,
    R32Float,
    Rg32Float,
    Rgba16Float,
    Rgba32Float,
    Depth16Unorm,
    Depth32Float,
}

impl TextureFormat {
    pub fn bytes_per_pixel(self) -> u32 {
        use TextureFormat::*;
        match self {
            R8Unorm => 1,
            Depth16Unorm => 2,
            Rgba8Unorm | Rgba8UnormSrgb | Bgra8Unorm | Bgra8UnormSrgb | R32Uint | R32Float
            | Depth32Float => 4,
            Rg32Uint | Rg32Float | Rgba16Float => 8,
            Rgba32Uint | Rgba32Float => 16,
        }
    }

    pub fn is_depth(self) -> bool {
        matches!(
            self,
            TextureFormat::Depth16Unorm | TextureFormat::Depth32Float
        )
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TextureDimension {
    /// 2D, `depth_or_layers` is the array layer count.
    D2,
    D3,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct TextureDesc {
    pub format: TextureFormat,
    pub dimension: TextureDimension,
    pub width: u32,
    pub height: u32,
    pub depth_or_layers: u32,
    pub mip_count: u32,
    pub usage: TextureUsage,
}

impl TextureDesc {
    /// A single-mip volume. `depth` is the number of slices, which a 3D texture has instead of
    /// layers.
    pub fn d3(
        format: TextureFormat,
        width: u32,
        height: u32,
        depth: u32,
        usage: TextureUsage,
    ) -> Self {
        TextureDesc {
            format,
            dimension: TextureDimension::D3,
            width,
            height,
            depth_or_layers: depth,
            mip_count: 1,
            usage,
        }
    }

    /// A single-layer, single-mip 2D texture.
    pub fn d2(format: TextureFormat, width: u32, height: u32, usage: TextureUsage) -> Self {
        TextureDesc {
            format,
            dimension: TextureDimension::D2,
            width,
            height,
            depth_or_layers: 1,
            mip_count: 1,
            usage,
        }
    }
}

/// Mips and array layers of a texture. `REMAINING` counts to the end, as in Vulkan.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct TextureRange {
    pub base_mip: u32,
    pub mip_count: u32,
    pub base_layer: u32,
    pub layer_count: u32,
}

impl TextureRange {
    pub const REMAINING: u32 = u32::MAX;
    pub const ALL: TextureRange = TextureRange {
        base_mip: 0,
        mip_count: Self::REMAINING,
        base_layer: 0,
        layer_count: Self::REMAINING,
    };

    pub fn mip(mip: u32) -> Self {
        TextureRange {
            base_mip: mip,
            mip_count: 1,
            ..Self::ALL
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ViewDimension {
    D2,
    D2Array,
    Cube,
    CubeArray,
    D3,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct TextureViewDesc {
    pub texture: TextureHandle,
    pub dimension: ViewDimension,
    pub range: TextureRange,
}

impl TextureViewDesc {
    /// A 2D view of the whole texture.
    pub fn whole(texture: TextureHandle) -> Self {
        TextureViewDesc {
            texture,
            dimension: ViewDimension::D2,
            range: TextureRange::ALL,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Filter {
    #[default]
    Nearest,
    Linear,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum AddressMode {
    #[default]
    ClampToEdge,
    Repeat,
    MirrorRepeat,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CompareFn {
    Never,
    Less,
    Equal,
    LessEqual,
    Greater,
    NotEqual,
    GreaterEqual,
    Always,
}

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct SamplerDesc {
    pub mag_filter: Filter,
    pub min_filter: Filter,
    pub mip_filter: Filter,
    pub address_mode: AddressMode,
    pub compare: Option<CompareFn>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SampleType {
    Float,
    UnfilterableFloat,
    Depth,
    Uint,
    Sint,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum StorageAccess {
    ReadOnly,
    WriteOnly,
    ReadWrite,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SamplerKind {
    Filtering,
    NonFiltering,
    Comparison,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum BindingKind {
    UniformBuffer {
        dynamic_offset: bool,
    },
    StorageBuffer {
        read_only: bool,
        dynamic_offset: bool,
    },
    SampledTexture {
        sample_type: SampleType,
        dimension: ViewDimension,
    },
    StorageTexture {
        format: TextureFormat,
        access: StorageAccess,
        dimension: ViewDimension,
    },
    Sampler(SamplerKind),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct BindGroupLayoutEntry {
    pub binding: u32,
    pub visibility: ShaderStages,
    pub kind: BindingKind,
    /// `Some(n)`: a binding array of up to `n` descriptors, partially bound and updatable after
    /// bind. Needs `Capabilities::bindless`; not for uniform buffers or dynamic offsets, and a
    /// layout holding an array holds neither.
    pub count: Option<std::num::NonZeroU32>,
}

/// A buffer range; `size: None` binds to the end of the buffer.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct BufferBinding {
    pub buffer: BufferHandle,
    pub offset: u64,
    pub size: Option<u64>,
}

impl BufferBinding {
    pub fn whole(buffer: BufferHandle) -> Self {
        BufferBinding {
            buffer,
            offset: 0,
            size: None,
        }
    }
}

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub enum BindingResource {
    /// `size: None` binds to the end of the buffer.
    Buffer {
        buffer: BufferHandle,
        offset: u64,
        size: Option<u64>,
    },
    TextureView(TextureViewHandle),
    Sampler(SamplerHandle),
    /// Consecutive slots of a binding array, from slot 0 in a bind group or from
    /// `BindGroupWrite::array_index` in a write. Slots not written stay unbound.
    BufferArray(Vec<BufferBinding>),
    TextureViewArray(Vec<TextureViewHandle>),
    SamplerArray(Vec<SamplerHandle>),
}

impl BindingResource {
    pub fn whole(buffer: BufferHandle) -> Self {
        BindingResource::Buffer {
            buffer,
            offset: 0,
            size: None,
        }
    }

    /// The number of descriptors: the array length, or 1.
    pub(crate) fn len(&self) -> usize {
        match self {
            BindingResource::BufferArray(a) => a.len(),
            BindingResource::TextureViewArray(a) => a.len(),
            BindingResource::SamplerArray(a) => a.len(),
            _ => 1,
        }
    }
}

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct BindGroupEntry {
    pub binding: u32,
    pub resource: BindingResource,
}

/// Writes `resource` into slots `array_index..` of the binding array at `binding`.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct BindGroupWrite {
    pub binding: u32,
    pub array_index: u32,
    pub resource: BindingResource,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct BindGroupDesc {
    pub layout: BindGroupLayoutHandle,
    pub entries: Vec<BindGroupEntry>,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ShaderEntry {
    pub shader: ShaderHandle,
    pub entry: String,
}

impl ShaderEntry {
    pub fn new(shader: ShaderHandle, entry: &str) -> Self {
        ShaderEntry {
            shader,
            entry: entry.to_owned(),
        }
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ComputePipelineDesc {
    pub layout: PipelineLayoutHandle,
    pub compute: ShaderEntry,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum VertexFormat {
    Float32,
    Float32x2,
    Float32x3,
    Float32x4,
    Uint32,
    Uint32x2,
    Uint32x3,
    Uint32x4,
    Unorm8x4,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct VertexAttribute {
    pub location: u32,
    pub format: VertexFormat,
    pub offset: u64,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum StepMode {
    #[default]
    Vertex,
    Instance,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct VertexBufferLayout {
    pub stride: u64,
    pub step: StepMode,
    pub attributes: Vec<VertexAttribute>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum BlendMode {
    #[default]
    Replace,
    Alpha,
    PremultipliedAlpha,
    Additive,
    /// Target minus source, in colour and alpha.
    Subtract,
    /// Target times source, in colour and alpha.
    Multiply,
    /// Colour: source × the pass's blend constant + target × (1 − source colour); alpha:
    /// premultiplied over. Per-channel coverage, as subpixel text needs.
    Constant,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct ColorTarget {
    pub format: TextureFormat,
    pub blend: BlendMode,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Topology {
    PointList,
    LineList,
    #[default]
    TriangleList,
    TriangleStrip,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum CullMode {
    #[default]
    None,
    Front,
    Back,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum FrontFace {
    #[default]
    Ccw,
    Cw,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct PrimitiveState {
    pub topology: Topology,
    pub cull: CullMode,
    pub front_face: FrontFace,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct DepthState {
    pub format: TextureFormat,
    pub write: bool,
    pub compare: CompareFn,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct RenderPipelineDesc {
    pub layout: PipelineLayoutHandle,
    pub vertex: ShaderEntry,
    pub vertex_buffers: Vec<VertexBufferLayout>,
    /// `None` for depth-only pipelines.
    pub fragment: Option<ShaderEntry>,
    pub color_targets: Vec<ColorTarget>,
    pub primitive: PrimitiveState,
    pub depth: Option<DepthState>,
}

/// A mip-level box of a texture, used by host writes and buffer/texture copies.
/// For 2D array textures `origin[2]` is the first layer and `size[2]` the layer count.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct TextureRegion {
    pub texture: TextureHandle,
    pub mip: u32,
    pub origin: [u32; 3],
    pub size: [u32; 3],
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct SurfaceConfig {
    pub width: u32,
    pub height: u32,
    pub vsync: bool,
}

/// The texture to render into this frame; valid until `present`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct SurfaceFrame {
    pub texture: TextureHandle,
    pub view: TextureViewHandle,
}

/// A window that a surface can be created on: any `raw-window-handle` window and display
/// (for example `Arc<winit::window::Window>`).
pub trait SurfaceWindow:
    raw_window_handle::HasWindowHandle + raw_window_handle::HasDisplayHandle + Send + Sync + 'static
{
}

impl<
    T: raw_window_handle::HasWindowHandle
        + raw_window_handle::HasDisplayHandle
        + Send
        + Sync
        + 'static,
> SurfaceWindow for T
{
}
