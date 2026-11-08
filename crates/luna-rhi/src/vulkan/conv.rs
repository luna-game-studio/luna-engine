//! RHI descriptors and states as Vulkan enums and flags.

use ash::vk;

use crate::*;

pub(super) const FORMATS: &[(TextureFormat, vk::Format)] = &[
    (TextureFormat::R8Unorm, vk::Format::R8_UNORM),
    (TextureFormat::Rgba8Unorm, vk::Format::R8G8B8A8_UNORM),
    (TextureFormat::Rgba8UnormSrgb, vk::Format::R8G8B8A8_SRGB),
    (TextureFormat::Bgra8Unorm, vk::Format::B8G8R8A8_UNORM),
    (TextureFormat::Bgra8UnormSrgb, vk::Format::B8G8R8A8_SRGB),
    (TextureFormat::R32Uint, vk::Format::R32_UINT),
    (TextureFormat::Rg32Uint, vk::Format::R32G32_UINT),
    (TextureFormat::Rgba32Uint, vk::Format::R32G32B32A32_UINT),
    (TextureFormat::R32Float, vk::Format::R32_SFLOAT),
    (TextureFormat::Rg32Float, vk::Format::R32G32_SFLOAT),
    (TextureFormat::Rgba16Float, vk::Format::R16G16B16A16_SFLOAT),
    (TextureFormat::Rgba32Float, vk::Format::R32G32B32A32_SFLOAT),
    (TextureFormat::Depth16Unorm, vk::Format::D16_UNORM),
    (TextureFormat::Depth32Float, vk::Format::D32_SFLOAT),
];

pub(super) fn format(f: TextureFormat) -> vk::Format {
    FORMATS.iter().find(|(ours, _)| *ours == f).unwrap().1
}

pub(super) fn aspect(f: TextureFormat) -> vk::ImageAspectFlags {
    if f.is_depth() {
        vk::ImageAspectFlags::DEPTH
    } else {
        vk::ImageAspectFlags::COLOR
    }
}

pub(super) fn clear_color(f: TextureFormat, v: [f64; 4]) -> vk::ClearValue {
    use TextureFormat::*;
    vk::ClearValue {
        color: match f {
            R32Uint | Rg32Uint | Rgba32Uint => vk::ClearColorValue {
                uint32: v.map(|c| c as u32),
            },
            _ => vk::ClearColorValue {
                float32: v.map(|c| c as f32),
            },
        },
    }
}

pub(super) fn buffer_usage(u: BufferUsage) -> vk::BufferUsageFlags {
    use vk::BufferUsageFlags as V;
    [
        (BufferUsage::VERTEX, V::VERTEX_BUFFER),
        (BufferUsage::INDEX, V::INDEX_BUFFER),
        (BufferUsage::UNIFORM, V::UNIFORM_BUFFER),
        (BufferUsage::STORAGE, V::STORAGE_BUFFER),
        (BufferUsage::INDIRECT, V::INDIRECT_BUFFER),
        (BufferUsage::COPY_SRC, V::TRANSFER_SRC),
        (BufferUsage::COPY_DST, V::TRANSFER_DST),
        // Query results are copied into the buffer.
        (BufferUsage::QUERY_RESOLVE, V::TRANSFER_DST),
    ]
    .iter()
    .filter(|(ours, _)| u.contains(*ours))
    .fold(V::empty(), |acc, (_, v)| acc | *v)
}

pub(super) fn texture_usage(u: TextureUsage, f: TextureFormat) -> vk::ImageUsageFlags {
    use vk::ImageUsageFlags as V;
    let target = if f.is_depth() {
        V::DEPTH_STENCIL_ATTACHMENT
    } else {
        V::COLOR_ATTACHMENT
    };
    [
        (TextureUsage::COPY_SRC, V::TRANSFER_SRC),
        (TextureUsage::COPY_DST, V::TRANSFER_DST),
        (TextureUsage::SAMPLED, V::SAMPLED),
        (TextureUsage::STORAGE, V::STORAGE),
        (TextureUsage::RENDER_TARGET, target),
    ]
    .iter()
    .filter(|(ours, _)| u.contains(*ours))
    .fold(V::empty(), |acc, (_, v)| acc | *v)
}

pub(super) fn shader_stages(s: ShaderStages) -> vk::ShaderStageFlags {
    [
        (ShaderStages::VERTEX, vk::ShaderStageFlags::VERTEX),
        (ShaderStages::FRAGMENT, vk::ShaderStageFlags::FRAGMENT),
        (ShaderStages::COMPUTE, vk::ShaderStageFlags::COMPUTE),
    ]
    .iter()
    .filter(|(ours, _)| s.contains(*ours))
    .fold(vk::ShaderStageFlags::empty(), |acc, (_, v)| acc | *v)
}

fn pipeline_stages(s: ShaderStages) -> vk::PipelineStageFlags2 {
    use vk::PipelineStageFlags2 as P;
    let out = [
        (ShaderStages::VERTEX, P::VERTEX_SHADER),
        (ShaderStages::FRAGMENT, P::FRAGMENT_SHADER),
        (ShaderStages::COMPUTE, P::COMPUTE_SHADER),
    ]
    .iter()
    .filter(|(ours, _)| s.contains(*ours))
    .fold(P::empty(), |acc, (_, v)| acc | *v);
    if out.is_empty() { P::ALL_COMMANDS } else { out }
}

/// The image layout a texture has while in `state`.
pub(super) fn layout(state: ResourceState) -> vk::ImageLayout {
    use vk::ImageLayout as L;
    match state {
        ResourceState::Undefined => L::UNDEFINED,
        ResourceState::CopySrc => L::TRANSFER_SRC_OPTIMAL,
        ResourceState::CopyDst => L::TRANSFER_DST_OPTIMAL,
        ResourceState::ShaderRead(_) => L::SHADER_READ_ONLY_OPTIMAL,
        ResourceState::ColorTarget => L::COLOR_ATTACHMENT_OPTIMAL,
        ResourceState::DepthWrite => L::DEPTH_ATTACHMENT_OPTIMAL,
        ResourceState::DepthRead => L::DEPTH_READ_ONLY_OPTIMAL,
        ResourceState::Present => L::PRESENT_SRC_KHR,
        ResourceState::ShaderReadWrite(_)
        | ResourceState::VertexBuffer
        | ResourceState::IndexBuffer
        | ResourceState::IndirectArgs => L::GENERAL,
    }
}

/// The pipeline stages and memory accesses of `state`, for one side of a barrier.
pub(super) fn scope(state: ResourceState) -> (vk::PipelineStageFlags2, vk::AccessFlags2) {
    use vk::AccessFlags2 as A;
    use vk::PipelineStageFlags2 as P;
    match state {
        ResourceState::Undefined | ResourceState::Present => (P::NONE, A::NONE),
        ResourceState::CopySrc => (P::ALL_TRANSFER, A::TRANSFER_READ),
        ResourceState::CopyDst => (P::ALL_TRANSFER, A::TRANSFER_WRITE),
        ResourceState::VertexBuffer => (P::VERTEX_ATTRIBUTE_INPUT, A::VERTEX_ATTRIBUTE_READ),
        ResourceState::IndexBuffer => (P::INDEX_INPUT, A::INDEX_READ),
        ResourceState::IndirectArgs => (P::DRAW_INDIRECT, A::INDIRECT_COMMAND_READ),
        ResourceState::ShaderRead(s) => (pipeline_stages(s), A::SHADER_READ | A::UNIFORM_READ),
        ResourceState::ShaderReadWrite(s) => (pipeline_stages(s), A::SHADER_READ | A::SHADER_WRITE),
        ResourceState::ColorTarget => (
            P::COLOR_ATTACHMENT_OUTPUT,
            A::COLOR_ATTACHMENT_READ | A::COLOR_ATTACHMENT_WRITE,
        ),
        ResourceState::DepthWrite => (
            P::EARLY_FRAGMENT_TESTS | P::LATE_FRAGMENT_TESTS,
            A::DEPTH_STENCIL_ATTACHMENT_READ | A::DEPTH_STENCIL_ATTACHMENT_WRITE,
        ),
        ResourceState::DepthRead => (
            P::EARLY_FRAGMENT_TESTS | P::LATE_FRAGMENT_TESTS,
            A::DEPTH_STENCIL_ATTACHMENT_READ,
        ),
    }
}

pub(super) fn descriptor_type(kind: BindingKind) -> vk::DescriptorType {
    use vk::DescriptorType as D;
    match kind {
        BindingKind::UniformBuffer {
            dynamic_offset: false,
        } => D::UNIFORM_BUFFER,
        BindingKind::UniformBuffer {
            dynamic_offset: true,
        } => D::UNIFORM_BUFFER_DYNAMIC,
        BindingKind::StorageBuffer {
            dynamic_offset: false,
            ..
        } => D::STORAGE_BUFFER,
        BindingKind::StorageBuffer {
            dynamic_offset: true,
            ..
        } => D::STORAGE_BUFFER_DYNAMIC,
        BindingKind::SampledTexture { .. } => D::SAMPLED_IMAGE,
        BindingKind::StorageTexture { .. } => D::STORAGE_IMAGE,
        BindingKind::Sampler(_) => D::SAMPLER,
    }
}

pub(super) fn view_type(d: ViewDimension) -> vk::ImageViewType {
    match d {
        ViewDimension::D2 => vk::ImageViewType::TYPE_2D,
        ViewDimension::D2Array => vk::ImageViewType::TYPE_2D_ARRAY,
        ViewDimension::Cube => vk::ImageViewType::CUBE,
        ViewDimension::CubeArray => vk::ImageViewType::CUBE_ARRAY,
        ViewDimension::D3 => vk::ImageViewType::TYPE_3D,
    }
}

pub(super) fn compare(c: CompareFn) -> vk::CompareOp {
    use vk::CompareOp as C;
    match c {
        CompareFn::Never => C::NEVER,
        CompareFn::Less => C::LESS,
        CompareFn::Equal => C::EQUAL,
        CompareFn::LessEqual => C::LESS_OR_EQUAL,
        CompareFn::Greater => C::GREATER,
        CompareFn::NotEqual => C::NOT_EQUAL,
        CompareFn::GreaterEqual => C::GREATER_OR_EQUAL,
        CompareFn::Always => C::ALWAYS,
    }
}

pub(super) fn filter(f: Filter) -> vk::Filter {
    match f {
        Filter::Nearest => vk::Filter::NEAREST,
        Filter::Linear => vk::Filter::LINEAR,
    }
}

pub(super) fn address(a: AddressMode) -> vk::SamplerAddressMode {
    match a {
        AddressMode::ClampToEdge => vk::SamplerAddressMode::CLAMP_TO_EDGE,
        AddressMode::Repeat => vk::SamplerAddressMode::REPEAT,
        AddressMode::MirrorRepeat => vk::SamplerAddressMode::MIRRORED_REPEAT,
    }
}

pub(super) fn vertex_format(f: VertexFormat) -> vk::Format {
    use vk::Format as F;
    match f {
        VertexFormat::Float32 => F::R32_SFLOAT,
        VertexFormat::Float32x2 => F::R32G32_SFLOAT,
        VertexFormat::Float32x3 => F::R32G32B32_SFLOAT,
        VertexFormat::Float32x4 => F::R32G32B32A32_SFLOAT,
        VertexFormat::Uint32 => F::R32_UINT,
        VertexFormat::Uint32x2 => F::R32G32_UINT,
        VertexFormat::Uint32x3 => F::R32G32B32_UINT,
        VertexFormat::Uint32x4 => F::R32G32B32A32_UINT,
        VertexFormat::Unorm8x4 => F::R8G8B8A8_UNORM,
    }
}

pub(super) fn topology(t: Topology) -> vk::PrimitiveTopology {
    match t {
        Topology::PointList => vk::PrimitiveTopology::POINT_LIST,
        Topology::LineList => vk::PrimitiveTopology::LINE_LIST,
        Topology::TriangleList => vk::PrimitiveTopology::TRIANGLE_LIST,
        Topology::TriangleStrip => vk::PrimitiveTopology::TRIANGLE_STRIP,
    }
}

pub(super) fn blend(mode: BlendMode) -> vk::PipelineColorBlendAttachmentState {
    use vk::BlendFactor as F;
    let state = vk::PipelineColorBlendAttachmentState::default()
        .color_write_mask(vk::ColorComponentFlags::RGBA);
    let (src_color, dst_color, src_alpha, dst_alpha, op) = match mode {
        BlendMode::Replace => return state,
        BlendMode::Alpha => (
            F::SRC_ALPHA,
            F::ONE_MINUS_SRC_ALPHA,
            F::ONE,
            F::ONE_MINUS_SRC_ALPHA,
            vk::BlendOp::ADD,
        ),
        BlendMode::PremultipliedAlpha => (
            F::ONE,
            F::ONE_MINUS_SRC_ALPHA,
            F::ONE,
            F::ONE_MINUS_SRC_ALPHA,
            vk::BlendOp::ADD,
        ),
        BlendMode::Additive => (F::ONE, F::ONE, F::ONE, F::ONE, vk::BlendOp::ADD),
        BlendMode::Subtract => (
            F::ONE,
            F::ONE,
            F::ONE,
            F::ONE,
            vk::BlendOp::REVERSE_SUBTRACT,
        ),
        BlendMode::Multiply => (
            F::DST_COLOR,
            F::ZERO,
            F::DST_ALPHA,
            F::ZERO,
            vk::BlendOp::ADD,
        ),
        BlendMode::Constant => (
            F::CONSTANT_COLOR,
            F::ONE_MINUS_SRC_COLOR,
            F::ONE,
            F::ONE_MINUS_SRC_ALPHA,
            vk::BlendOp::ADD,
        ),
    };
    state
        .blend_enable(true)
        .src_color_blend_factor(src_color)
        .dst_color_blend_factor(dst_color)
        .color_blend_op(op)
        .src_alpha_blend_factor(src_alpha)
        .dst_alpha_blend_factor(dst_alpha)
        .alpha_blend_op(op)
}
