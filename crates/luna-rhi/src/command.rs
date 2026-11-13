//! Backend-agnostic recorded commands.

use crate::*;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum LoadOp<T> {
    Load,
    Clear(T),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum StoreOp {
    Store,
    Discard,
}

/// Clear values are given as `f64` for every format; integer targets take the integral value.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct ColorAttachment {
    pub view: TextureViewHandle,
    pub load: LoadOp<[f64; 4]>,
    pub store: StoreOp,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct DepthAttachment {
    pub view: TextureViewHandle,
    pub load: LoadOp<f32>,
    pub store: StoreOp,
}

/// Timestamps written at the start and/or end of a pass.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct PassTimestamps {
    pub query_set: QuerySetHandle,
    pub begin: Option<u32>,
    pub end: Option<u32>,
}

#[derive(Clone, PartialEq, Debug, Default)]
pub struct RenderPassDesc {
    pub color: Vec<ColorAttachment>,
    pub depth: Option<DepthAttachment>,
    pub timestamps: Option<PassTimestamps>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct ComputePassDesc {
    pub timestamps: Option<PassTimestamps>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum IndexFormat {
    U16,
    U32,
}

/// What a resource is used for between two barriers.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ResourceState {
    Undefined,
    CopySrc,
    CopyDst,
    VertexBuffer,
    IndexBuffer,
    IndirectArgs,
    /// Uniform reads, read-only storage buffers, sampled textures.
    ShaderRead(ShaderStages),
    /// Writable storage buffers and any storage texture.
    ShaderReadWrite(ShaderStages),
    ColorTarget,
    DepthWrite,
    DepthRead,
    Present,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct BufferBarrier {
    pub buffer: BufferHandle,
    pub before: ResourceState,
    pub after: ResourceState,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct TextureBarrier {
    pub texture: TextureHandle,
    pub range: TextureRange,
    pub before: ResourceState,
    pub after: ResourceState,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Command {
    BeginRenderPass(RenderPassDesc),
    EndRenderPass,
    BeginComputePass(ComputePassDesc),
    EndComputePass,

    SetRenderPipeline(RenderPipelineHandle),
    SetComputePipeline(ComputePipelineHandle),
    SetBindGroup {
        index: u32,
        group: BindGroupHandle,
        dynamic_offsets: Vec<u32>,
    },
    SetVertexBuffer {
        slot: u32,
        buffer: BufferHandle,
        offset: u64,
    },
    SetIndexBuffer {
        buffer: BufferHandle,
        offset: u64,
        format: IndexFormat,
    },
    /// The constant `BlendMode::Constant` weighs the source by; zero at the start of every
    /// render pass.
    SetBlendConstant([f32; 4]),
    /// The rectangle of texels that clip space maps onto, with depth 0 to 1: `x`, `y` is its
    /// top-left texel, `y` counted down from the top row, and clip-space y points up inside it.
    /// Triangles are clipped to it. It is not empty and lies inside the pass's attachments;
    /// every render pass starts with the whole of them.
    SetViewport {
        x: u32,
        y: u32,
        width: u32,
        height: u32,
    },
    /// The rectangle of texels that draws may change, given as for `SetViewport`. It lies inside
    /// the pass's attachments and may be empty, which lets draws change nothing; every render
    /// pass starts with the whole of them.
    SetScissor {
        x: u32,
        y: u32,
        width: u32,
        height: u32,
    },

    Draw {
        vertex_count: u32,
        instance_count: u32,
        first_vertex: u32,
        first_instance: u32,
    },
    DrawIndexed {
        index_count: u32,
        instance_count: u32,
        first_index: u32,
        base_vertex: i32,
        first_instance: u32,
    },
    /// `count` tightly packed 16-byte argument blocks.
    DrawIndirect {
        buffer: BufferHandle,
        offset: u64,
        count: u32,
    },
    /// `count` tightly packed 20-byte argument blocks.
    DrawIndexedIndirect {
        buffer: BufferHandle,
        offset: u64,
        count: u32,
    },
    /// Up to `max_count` tightly packed 16-byte argument blocks; the GPU reads how many from the
    /// `u32` at `count_offset` in `count_buffer`. Needs `Capabilities::draw_indirect_count`.
    DrawIndirectCount {
        buffer: BufferHandle,
        offset: u64,
        count_buffer: BufferHandle,
        count_offset: u64,
        max_count: u32,
    },
    Dispatch {
        x: u32,
        y: u32,
        z: u32,
    },
    DispatchIndirect {
        buffer: BufferHandle,
        offset: u64,
    },

    CopyBufferToBuffer {
        src: BufferHandle,
        src_offset: u64,
        dst: BufferHandle,
        dst_offset: u64,
        size: u64,
    },
    CopyBufferToTexture {
        src: BufferHandle,
        src_offset: u64,
        bytes_per_row: u32,
        dst: TextureRegion,
    },
    CopyTextureToBuffer {
        src: TextureRegion,
        dst: BufferHandle,
        dst_offset: u64,
        bytes_per_row: u32,
    },
    /// Both regions have the same size; the textures have the same format and are in `CopySrc`
    /// and `CopyDst`.
    CopyTextureToTexture {
        src: TextureRegion,
        dst: TextureRegion,
    },
    ClearBuffer {
        buffer: BufferHandle,
        offset: u64,
        size: u64,
    },

    Barrier {
        buffers: Vec<BufferBarrier>,
        textures: Vec<TextureBarrier>,
    },

    WriteTimestamp {
        query_set: QuerySetHandle,
        index: u32,
    },
    ResolveQuerySet {
        query_set: QuerySetHandle,
        first: u32,
        count: u32,
        dst: BufferHandle,
        dst_offset: u64,
    },
}

/// Commands recorded for one `submit`.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct CommandList {
    pub commands: Vec<Command>,
}

impl CommandList {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&mut self, command: Command) -> &mut Self {
        self.commands.push(command);
        self
    }
}
