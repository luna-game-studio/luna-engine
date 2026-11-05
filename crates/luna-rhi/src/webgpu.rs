//! wgpu backend: the browser's WebGPU on wasm32, Vulkan natively. The device is restricted to
//! WebGPU-standard features and default limits so native runs see what a browser allows.

use std::future::Future;
use std::task::{Context, Poll, Waker};

use crate::pool::Pool;
use crate::*;

struct Surface {
    surface: wgpu::Surface<'static>,
    configured: bool,
    frame: Option<(wgpu::SurfaceTexture, SurfaceFrame)>,
}

pub struct WgpuBackend {
    caps: Capabilities,
    instance: wgpu::Instance,
    adapter: wgpu::Adapter,
    device: wgpu::Device,
    queue: wgpu::Queue,
    buffers: Pool<wgpu::Buffer>,
    textures: Pool<wgpu::Texture>,
    views: Pool<wgpu::TextureView>,
    samplers: Pool<wgpu::Sampler>,
    shaders: Pool<wgpu::ShaderModule>,
    bind_group_layouts: Pool<wgpu::BindGroupLayout>,
    pipeline_layouts: Pool<wgpu::PipelineLayout>,
    bind_groups: Pool<wgpu::BindGroup>,
    compute_pipelines: Pool<wgpu::ComputePipeline>,
    render_pipelines: Pool<wgpu::RenderPipeline>,
    query_sets: Pool<wgpu::QuerySet>,
    surfaces: Pool<Surface>,
}

/// The output of a future that is already complete (wgpu-core error scopes resolve immediately).
fn ready<F: Future>(f: F) -> Option<F::Output> {
    match std::pin::pin!(f).poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(v) => Some(v),
        Poll::Pending => None,
    }
}

fn open<T>(pass: &mut Option<T>) -> Result<&mut T> {
    pass.as_mut()
        .ok_or(RhiError::Validation("command needs an open pass".into()))
}

impl WgpuBackend {
    pub async fn new() -> Result<Self> {
        let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
        desc.backends = if cfg!(target_arch = "wasm32") {
            wgpu::Backends::BROWSER_WEBGPU
        } else {
            wgpu::Backends::VULKAN
        };
        let instance = wgpu::Instance::new(desc);
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                ..Default::default()
            })
            .await
            .map_err(|_| RhiError::NoAdapter)?;
        let features = adapter.features() & wgpu::Features::all_webgpu_mask();
        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                required_features: features,
                required_limits: wgpu::Limits::default(),
                ..Default::default()
            })
            .await
            .map_err(|e| RhiError::Backend(e.to_string()))?;

        let l = device.limits();
        let caps = Capabilities {
            indirect_first_instance: features.contains(wgpu::Features::INDIRECT_FIRST_INSTANCE),
            timestamps: if features.contains(wgpu::Features::TIMESTAMP_QUERY) {
                Timestamps::PassBoundaries
            } else {
                Timestamps::None
            },
            timestamp_period_ns: queue.get_timestamp_period(),
            shader_f16: features.contains(wgpu::Features::SHADER_F16),
            limits: Limits {
                max_bind_groups: l.max_bind_groups,
                max_buffer_size: l.max_buffer_size,
                max_storage_buffer_binding_size: l.max_storage_buffer_binding_size,
                max_storage_buffers_per_stage: l.max_storage_buffers_per_shader_stage,
                max_compute_workgroup_storage_size: l.max_compute_workgroup_storage_size,
                max_compute_invocations_per_workgroup: l.max_compute_invocations_per_workgroup,
                max_compute_workgroups_per_dimension: l.max_compute_workgroups_per_dimension,
                max_texture_dimension_2d: l.max_texture_dimension_2d,
                max_color_attachments: l.max_color_attachments,
            },
            ..Capabilities::baseline(BackendKind::WebGpu, &adapter.get_info().name)
        };

        Ok(WgpuBackend {
            caps,
            instance,
            adapter,
            device,
            queue,
            buffers: Pool::new("buffer"),
            textures: Pool::new("texture"),
            views: Pool::new("texture view"),
            samplers: Pool::new("sampler"),
            shaders: Pool::new("shader"),
            bind_group_layouts: Pool::new("bind group layout"),
            pipeline_layouts: Pool::new("pipeline layout"),
            bind_groups: Pool::new("bind group"),
            compute_pipelines: Pool::new("compute pipeline"),
            render_pipelines: Pool::new("render pipeline"),
            query_sets: Pool::new("query set"),
            surfaces: Pool::new("surface"),
        })
    }

    /// Runs `f` inside a validation error scope and returns its error. On the web the scope result
    /// arrives asynchronously, so errors go to the device's uncaptured-error handler instead.
    fn scoped<T>(&self, f: impl FnOnce(&Self) -> T) -> Result<T> {
        if cfg!(target_arch = "wasm32") {
            return Ok(f(self));
        }
        let scope = self.device.push_error_scope(wgpu::ErrorFilter::Validation);
        let out = f(self);
        match ready(scope.pop()) {
            Some(Some(e)) => Err(RhiError::Backend(e.to_string())),
            _ => Ok(out),
        }
    }

    fn record(&self, list: &CommandList) -> Result<wgpu::CommandBuffer> {
        let mut enc = self.device.create_command_encoder(&Default::default());
        let mut render: Option<wgpu::RenderPass<'static>> = None;
        let mut compute: Option<wgpu::ComputePass<'static>> = None;
        let buf = |h: BufferHandle| self.buffers.get(h.0);

        for command in &list.commands {
            match command {
                Command::BeginRenderPass(desc) => {
                    let color = desc
                        .color
                        .iter()
                        .map(|a| {
                            Ok(Some(wgpu::RenderPassColorAttachment {
                                view: self.views.get(a.view.0)?,
                                depth_slice: None,
                                resolve_target: None,
                                ops: wgpu::Operations {
                                    load: load(a.load, |[r, g, b, a]| wgpu::Color { r, g, b, a }),
                                    store: store(a.store),
                                },
                            }))
                        })
                        .collect::<Result<Vec<_>>>()?;
                    let depth = match &desc.depth {
                        Some(d) => Some(wgpu::RenderPassDepthStencilAttachment {
                            view: self.views.get(d.view.0)?,
                            depth_ops: Some(wgpu::Operations {
                                load: load(d.load, |v| v),
                                store: store(d.store),
                            }),
                            stencil_ops: None,
                        }),
                        None => None,
                    };
                    let timestamp_writes = match desc.timestamps {
                        Some(t) => Some(wgpu::RenderPassTimestampWrites {
                            query_set: self.query_sets.get(t.query_set.0)?,
                            beginning_of_pass_write_index: t.begin,
                            end_of_pass_write_index: t.end,
                        }),
                        None => None,
                    };
                    let pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                        label: None,
                        color_attachments: &color,
                        depth_stencil_attachment: depth,
                        timestamp_writes,
                        occlusion_query_set: None,
                        multiview_mask: None,
                    });
                    render = Some(pass.forget_lifetime());
                }
                Command::EndRenderPass => render = None,
                Command::BeginComputePass(desc) => {
                    let timestamp_writes = match desc.timestamps {
                        Some(t) => Some(wgpu::ComputePassTimestampWrites {
                            query_set: self.query_sets.get(t.query_set.0)?,
                            beginning_of_pass_write_index: t.begin,
                            end_of_pass_write_index: t.end,
                        }),
                        None => None,
                    };
                    compute = Some(
                        enc.begin_compute_pass(&wgpu::ComputePassDescriptor {
                            label: None,
                            timestamp_writes,
                        })
                        .forget_lifetime(),
                    );
                }
                Command::EndComputePass => compute = None,
                Command::SetRenderPipeline(p) => {
                    open(&mut render)?.set_pipeline(self.render_pipelines.get(p.0)?)
                }
                Command::SetComputePipeline(p) => {
                    open(&mut compute)?.set_pipeline(self.compute_pipelines.get(p.0)?)
                }
                Command::SetBindGroup {
                    index,
                    group,
                    dynamic_offsets,
                } => {
                    let group = self.bind_groups.get(group.0)?;
                    match (&mut render, &mut compute) {
                        (Some(r), _) => r.set_bind_group(*index, group, dynamic_offsets),
                        (_, Some(c)) => c.set_bind_group(*index, group, dynamic_offsets),
                        _ => {
                            return Err(RhiError::Validation(
                                "set bind group outside a pass".into(),
                            ));
                        }
                    }
                }
                Command::SetVertexBuffer {
                    slot,
                    buffer,
                    offset,
                } => open(&mut render)?.set_vertex_buffer(*slot, buf(*buffer)?.slice(offset..)),
                Command::SetIndexBuffer {
                    buffer,
                    offset,
                    format,
                } => {
                    let format = match format {
                        IndexFormat::U16 => wgpu::IndexFormat::Uint16,
                        IndexFormat::U32 => wgpu::IndexFormat::Uint32,
                    };
                    open(&mut render)?.set_index_buffer(buf(*buffer)?.slice(offset..), format)
                }
                &Command::Draw {
                    vertex_count,
                    instance_count,
                    first_vertex,
                    first_instance,
                } => open(&mut render)?.draw(
                    first_vertex..first_vertex + vertex_count,
                    first_instance..first_instance + instance_count,
                ),
                &Command::DrawIndexed {
                    index_count,
                    instance_count,
                    first_index,
                    base_vertex,
                    first_instance,
                } => open(&mut render)?.draw_indexed(
                    first_index..first_index + index_count,
                    base_vertex,
                    first_instance..first_instance + instance_count,
                ),
                &Command::DrawIndirect {
                    buffer,
                    offset,
                    count,
                } => open(&mut render)?.multi_draw_indirect(buf(buffer)?, offset, count),
                &Command::DrawIndexedIndirect {
                    buffer,
                    offset,
                    count,
                } => open(&mut render)?.multi_draw_indexed_indirect(buf(buffer)?, offset, count),
                &Command::Dispatch { x, y, z } => open(&mut compute)?.dispatch_workgroups(x, y, z),
                &Command::DispatchIndirect { buffer, offset } => {
                    open(&mut compute)?.dispatch_workgroups_indirect(buf(buffer)?, offset)
                }
                &Command::CopyBufferToBuffer {
                    src,
                    src_offset,
                    dst,
                    dst_offset,
                    size,
                } => enc.copy_buffer_to_buffer(buf(src)?, src_offset, buf(dst)?, dst_offset, size),
                &Command::CopyBufferToTexture {
                    src,
                    src_offset,
                    bytes_per_row,
                    dst,
                } => enc.copy_buffer_to_texture(
                    wgpu::TexelCopyBufferInfo {
                        buffer: buf(src)?,
                        layout: texel_layout(src_offset, bytes_per_row, &dst),
                    },
                    self.texel_copy(&dst)?,
                    extent(dst.size),
                ),
                &Command::CopyTextureToBuffer {
                    src,
                    dst,
                    dst_offset,
                    bytes_per_row,
                } => enc.copy_texture_to_buffer(
                    self.texel_copy(&src)?,
                    wgpu::TexelCopyBufferInfo {
                        buffer: buf(dst)?,
                        layout: texel_layout(dst_offset, bytes_per_row, &src),
                    },
                    extent(src.size),
                ),
                &Command::ClearBuffer {
                    buffer,
                    offset,
                    size,
                } => enc.clear_buffer(buf(buffer)?, offset, Some(size)),
                // WebGPU synchronizes implicitly at usage-scope boundaries.
                Command::Barrier { .. } => {}
                &Command::WriteTimestamp { query_set, index } => {
                    enc.write_timestamp(self.query_sets.get(query_set.0)?, index)
                }
                &Command::ResolveQuerySet {
                    query_set,
                    first,
                    count,
                    dst,
                    dst_offset,
                } => enc.resolve_query_set(
                    self.query_sets.get(query_set.0)?,
                    first..first + count,
                    buf(dst)?,
                    dst_offset,
                ),
            }
        }
        drop((render, compute));
        Ok(enc.finish())
    }

    fn texel_copy(&self, region: &TextureRegion) -> Result<wgpu::TexelCopyTextureInfo<'_>> {
        Ok(wgpu::TexelCopyTextureInfo {
            texture: self.textures.get(region.texture.0)?,
            mip_level: region.mip,
            origin: wgpu::Origin3d {
                x: region.origin[0],
                y: region.origin[1],
                z: region.origin[2],
            },
            aspect: wgpu::TextureAspect::All,
        })
    }
}

fn load<T, W>(op: LoadOp<T>, f: impl FnOnce(T) -> W) -> wgpu::LoadOp<W> {
    match op {
        LoadOp::Load => wgpu::LoadOp::Load,
        LoadOp::Clear(v) => wgpu::LoadOp::Clear(f(v)),
    }
}

fn store(op: StoreOp) -> wgpu::StoreOp {
    match op {
        StoreOp::Store => wgpu::StoreOp::Store,
        StoreOp::Discard => wgpu::StoreOp::Discard,
    }
}

fn extent(size: [u32; 3]) -> wgpu::Extent3d {
    wgpu::Extent3d {
        width: size[0],
        height: size[1],
        depth_or_array_layers: size[2],
    }
}

fn texel_layout(
    offset: u64,
    bytes_per_row: u32,
    region: &TextureRegion,
) -> wgpu::TexelCopyBufferLayout {
    wgpu::TexelCopyBufferLayout {
        offset,
        bytes_per_row: Some(bytes_per_row),
        rows_per_image: Some(region.size[1]),
    }
}

const FORMATS: &[(TextureFormat, wgpu::TextureFormat)] = &[
    (TextureFormat::R8Unorm, wgpu::TextureFormat::R8Unorm),
    (TextureFormat::Rgba8Unorm, wgpu::TextureFormat::Rgba8Unorm),
    (
        TextureFormat::Rgba8UnormSrgb,
        wgpu::TextureFormat::Rgba8UnormSrgb,
    ),
    (TextureFormat::Bgra8Unorm, wgpu::TextureFormat::Bgra8Unorm),
    (
        TextureFormat::Bgra8UnormSrgb,
        wgpu::TextureFormat::Bgra8UnormSrgb,
    ),
    (TextureFormat::R32Uint, wgpu::TextureFormat::R32Uint),
    (TextureFormat::Rg32Uint, wgpu::TextureFormat::Rg32Uint),
    (TextureFormat::Rgba32Uint, wgpu::TextureFormat::Rgba32Uint),
    (TextureFormat::R32Float, wgpu::TextureFormat::R32Float),
    (TextureFormat::Rg32Float, wgpu::TextureFormat::Rg32Float),
    (TextureFormat::Rgba16Float, wgpu::TextureFormat::Rgba16Float),
    (TextureFormat::Rgba32Float, wgpu::TextureFormat::Rgba32Float),
    (
        TextureFormat::Depth16Unorm,
        wgpu::TextureFormat::Depth16Unorm,
    ),
    (
        TextureFormat::Depth32Float,
        wgpu::TextureFormat::Depth32Float,
    ),
];

fn format(f: TextureFormat) -> wgpu::TextureFormat {
    FORMATS.iter().find(|(ours, _)| *ours == f).unwrap().1
}

fn buffer_usage(u: BufferUsage) -> wgpu::BufferUsages {
    use wgpu::BufferUsages as W;
    let map = [
        (BufferUsage::VERTEX, W::VERTEX),
        (BufferUsage::INDEX, W::INDEX),
        (BufferUsage::UNIFORM, W::UNIFORM),
        (BufferUsage::STORAGE, W::STORAGE),
        (BufferUsage::INDIRECT, W::INDIRECT),
        (BufferUsage::COPY_SRC, W::COPY_SRC),
        (BufferUsage::COPY_DST, W::COPY_DST),
        (BufferUsage::QUERY_RESOLVE, W::QUERY_RESOLVE),
    ];
    map.iter()
        .filter(|(ours, _)| u.contains(*ours))
        .fold(W::empty(), |acc, (_, w)| acc | *w)
}

fn texture_usage(u: TextureUsage) -> wgpu::TextureUsages {
    use wgpu::TextureUsages as W;
    let map = [
        (TextureUsage::COPY_SRC, W::COPY_SRC),
        (TextureUsage::COPY_DST, W::COPY_DST),
        (TextureUsage::SAMPLED, W::TEXTURE_BINDING),
        (TextureUsage::STORAGE, W::STORAGE_BINDING),
        (TextureUsage::RENDER_TARGET, W::RENDER_ATTACHMENT),
    ];
    map.iter()
        .filter(|(ours, _)| u.contains(*ours))
        .fold(W::empty(), |acc, (_, w)| acc | *w)
}

fn stages(s: ShaderStages) -> wgpu::ShaderStages {
    let mut out = wgpu::ShaderStages::empty();
    out.set(wgpu::ShaderStages::VERTEX, s.contains(ShaderStages::VERTEX));
    out.set(
        wgpu::ShaderStages::FRAGMENT,
        s.contains(ShaderStages::FRAGMENT),
    );
    out.set(
        wgpu::ShaderStages::COMPUTE,
        s.contains(ShaderStages::COMPUTE),
    );
    out
}

fn view_dimension(d: ViewDimension) -> wgpu::TextureViewDimension {
    match d {
        ViewDimension::D2 => wgpu::TextureViewDimension::D2,
        ViewDimension::D2Array => wgpu::TextureViewDimension::D2Array,
        ViewDimension::Cube => wgpu::TextureViewDimension::Cube,
        ViewDimension::CubeArray => wgpu::TextureViewDimension::CubeArray,
        ViewDimension::D3 => wgpu::TextureViewDimension::D3,
    }
}

fn compare(c: CompareFn) -> wgpu::CompareFunction {
    use wgpu::CompareFunction as W;
    match c {
        CompareFn::Never => W::Never,
        CompareFn::Less => W::Less,
        CompareFn::Equal => W::Equal,
        CompareFn::LessEqual => W::LessEqual,
        CompareFn::Greater => W::Greater,
        CompareFn::NotEqual => W::NotEqual,
        CompareFn::GreaterEqual => W::GreaterEqual,
        CompareFn::Always => W::Always,
    }
}

fn binding_type(kind: BindingKind) -> wgpu::BindingType {
    match kind {
        BindingKind::UniformBuffer { dynamic_offset } => wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: dynamic_offset,
            min_binding_size: None,
        },
        BindingKind::StorageBuffer {
            read_only,
            dynamic_offset,
        } => wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Storage { read_only },
            has_dynamic_offset: dynamic_offset,
            min_binding_size: None,
        },
        BindingKind::SampledTexture {
            sample_type,
            dimension,
        } => wgpu::BindingType::Texture {
            sample_type: match sample_type {
                SampleType::Float => wgpu::TextureSampleType::Float { filterable: true },
                SampleType::UnfilterableFloat => {
                    wgpu::TextureSampleType::Float { filterable: false }
                }
                SampleType::Depth => wgpu::TextureSampleType::Depth,
                SampleType::Uint => wgpu::TextureSampleType::Uint,
                SampleType::Sint => wgpu::TextureSampleType::Sint,
            },
            view_dimension: view_dimension(dimension),
            multisampled: false,
        },
        BindingKind::StorageTexture {
            format: f,
            access,
            dimension,
        } => wgpu::BindingType::StorageTexture {
            access: match access {
                StorageAccess::ReadOnly => wgpu::StorageTextureAccess::ReadOnly,
                StorageAccess::WriteOnly => wgpu::StorageTextureAccess::WriteOnly,
                StorageAccess::ReadWrite => wgpu::StorageTextureAccess::ReadWrite,
            },
            format: format(f),
            view_dimension: view_dimension(dimension),
        },
        BindingKind::Sampler(kind) => wgpu::BindingType::Sampler(match kind {
            SamplerKind::Filtering => wgpu::SamplerBindingType::Filtering,
            SamplerKind::NonFiltering => wgpu::SamplerBindingType::NonFiltering,
            SamplerKind::Comparison => wgpu::SamplerBindingType::Comparison,
        }),
    }
}

fn blend(mode: BlendMode) -> Option<wgpu::BlendState> {
    match mode {
        BlendMode::Replace => None,
        BlendMode::Alpha => Some(wgpu::BlendState::ALPHA_BLENDING),
        BlendMode::PremultipliedAlpha => Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
        BlendMode::Additive => {
            let add = wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::One,
                dst_factor: wgpu::BlendFactor::One,
                operation: wgpu::BlendOperation::Add,
            };
            Some(wgpu::BlendState {
                color: add,
                alpha: add,
            })
        }
    }
}

fn vertex_format(f: VertexFormat) -> wgpu::VertexFormat {
    use wgpu::VertexFormat as W;
    match f {
        VertexFormat::Float32 => W::Float32,
        VertexFormat::Float32x2 => W::Float32x2,
        VertexFormat::Float32x3 => W::Float32x3,
        VertexFormat::Float32x4 => W::Float32x4,
        VertexFormat::Uint32 => W::Uint32,
        VertexFormat::Uint32x2 => W::Uint32x2,
        VertexFormat::Uint32x3 => W::Uint32x3,
        VertexFormat::Uint32x4 => W::Uint32x4,
        VertexFormat::Unorm8x4 => W::Unorm8x4,
    }
}

fn filter(f: Filter) -> wgpu::FilterMode {
    match f {
        Filter::Nearest => wgpu::FilterMode::Nearest,
        Filter::Linear => wgpu::FilterMode::Linear,
    }
}

impl Backend for WgpuBackend {
    fn capabilities(&self) -> &Capabilities {
        &self.caps
    }

    fn create_buffer(&mut self, desc: &BufferDesc) -> Result<BufferHandle> {
        let b = self.scoped(|s| {
            s.device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size: desc.size,
                usage: buffer_usage(desc.usage),
                mapped_at_creation: false,
            })
        })?;
        Ok(BufferHandle(self.buffers.insert(b)))
    }

    fn create_texture(&mut self, desc: &TextureDesc) -> Result<TextureHandle> {
        let t = self.scoped(|s| {
            s.device.create_texture(&wgpu::TextureDescriptor {
                label: None,
                size: extent([desc.width, desc.height, desc.depth_or_layers]),
                mip_level_count: desc.mip_count,
                sample_count: 1,
                dimension: match desc.dimension {
                    TextureDimension::D2 => wgpu::TextureDimension::D2,
                    TextureDimension::D3 => wgpu::TextureDimension::D3,
                },
                format: format(desc.format),
                usage: texture_usage(desc.usage),
                view_formats: &[],
            })
        })?;
        Ok(TextureHandle(self.textures.insert(t)))
    }

    fn create_texture_view(&mut self, desc: &TextureViewDesc) -> Result<TextureViewHandle> {
        let texture = self.textures.get(desc.texture.0)?;
        let count = |c: u32| (c != TextureRange::REMAINING).then_some(c);
        let v = self.scoped(|_| {
            texture.create_view(&wgpu::TextureViewDescriptor {
                dimension: Some(view_dimension(desc.dimension)),
                base_mip_level: desc.range.base_mip,
                mip_level_count: count(desc.range.mip_count),
                base_array_layer: desc.range.base_layer,
                array_layer_count: count(desc.range.layer_count),
                ..Default::default()
            })
        })?;
        Ok(TextureViewHandle(self.views.insert(v)))
    }

    fn create_sampler(&mut self, desc: &SamplerDesc) -> Result<SamplerHandle> {
        let address = match desc.address_mode {
            AddressMode::ClampToEdge => wgpu::AddressMode::ClampToEdge,
            AddressMode::Repeat => wgpu::AddressMode::Repeat,
            AddressMode::MirrorRepeat => wgpu::AddressMode::MirrorRepeat,
        };
        let s = self.scoped(|s| {
            s.device.create_sampler(&wgpu::SamplerDescriptor {
                address_mode_u: address,
                address_mode_v: address,
                address_mode_w: address,
                mag_filter: filter(desc.mag_filter),
                min_filter: filter(desc.min_filter),
                mipmap_filter: match desc.mip_filter {
                    Filter::Nearest => wgpu::MipmapFilterMode::Nearest,
                    Filter::Linear => wgpu::MipmapFilterMode::Linear,
                },
                compare: desc.compare.map(compare),
                ..Default::default()
            })
        })?;
        Ok(SamplerHandle(self.samplers.insert(s)))
    }

    fn create_shader(&mut self, wgsl: &str) -> Result<ShaderHandle> {
        let m = self.scoped(|s| {
            s.device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: None,
                source: wgpu::ShaderSource::Wgsl(wgsl.into()),
            })
        })?;
        Ok(ShaderHandle(self.shaders.insert(m)))
    }

    fn create_bind_group_layout(
        &mut self,
        entries: &[BindGroupLayoutEntry],
    ) -> Result<BindGroupLayoutHandle> {
        let entries: Vec<_> = entries
            .iter()
            .map(|e| wgpu::BindGroupLayoutEntry {
                binding: e.binding,
                visibility: stages(e.visibility),
                ty: binding_type(e.kind),
                count: None,
            })
            .collect();
        let l = self.scoped(|s| {
            s.device
                .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                    label: None,
                    entries: &entries,
                })
        })?;
        Ok(BindGroupLayoutHandle(self.bind_group_layouts.insert(l)))
    }

    fn create_pipeline_layout(
        &mut self,
        groups: &[BindGroupLayoutHandle],
    ) -> Result<PipelineLayoutHandle> {
        let groups = groups
            .iter()
            .map(|g| self.bind_group_layouts.get(g.0).map(Some))
            .collect::<Result<Vec<_>>>()?;
        let l = self.scoped(|s| {
            s.device
                .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: None,
                    bind_group_layouts: &groups,
                    immediate_size: 0,
                })
        })?;
        Ok(PipelineLayoutHandle(self.pipeline_layouts.insert(l)))
    }

    fn create_bind_group(&mut self, desc: &BindGroupDesc) -> Result<BindGroupHandle> {
        let layout = self.bind_group_layouts.get(desc.layout.0)?;
        let entries = desc
            .entries
            .iter()
            .map(|e| {
                let resource = match e.resource {
                    BindingResource::Buffer {
                        buffer,
                        offset,
                        size,
                    } => wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: self.buffers.get(buffer.0)?,
                        offset,
                        size: size.and_then(std::num::NonZeroU64::new),
                    }),
                    BindingResource::TextureView(v) => {
                        wgpu::BindingResource::TextureView(self.views.get(v.0)?)
                    }
                    BindingResource::Sampler(s) => {
                        wgpu::BindingResource::Sampler(self.samplers.get(s.0)?)
                    }
                };
                Ok(wgpu::BindGroupEntry {
                    binding: e.binding,
                    resource,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let g = self.scoped(|s| {
            s.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: None,
                layout,
                entries: &entries,
            })
        })?;
        Ok(BindGroupHandle(self.bind_groups.insert(g)))
    }

    fn create_compute_pipeline(
        &mut self,
        desc: &ComputePipelineDesc,
    ) -> Result<ComputePipelineHandle> {
        let layout = self.pipeline_layouts.get(desc.layout.0)?;
        let module = self.shaders.get(desc.compute.shader.0)?;
        let p = self.scoped(|s| {
            s.device
                .create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                    label: None,
                    layout: Some(layout),
                    module,
                    entry_point: Some(&desc.compute.entry),
                    compilation_options: Default::default(),
                    cache: None,
                })
        })?;
        Ok(ComputePipelineHandle(self.compute_pipelines.insert(p)))
    }

    fn create_render_pipeline(
        &mut self,
        desc: &RenderPipelineDesc,
    ) -> Result<RenderPipelineHandle> {
        let layout = self.pipeline_layouts.get(desc.layout.0)?;
        let vs = self.shaders.get(desc.vertex.shader.0)?;
        let fs = desc
            .fragment
            .as_ref()
            .map(|f| self.shaders.get(f.shader.0).map(|m| (m, f.entry.as_str())))
            .transpose()?;
        let attributes: Vec<Vec<wgpu::VertexAttribute>> = desc
            .vertex_buffers
            .iter()
            .map(|b| {
                b.attributes
                    .iter()
                    .map(|a| wgpu::VertexAttribute {
                        format: vertex_format(a.format),
                        offset: a.offset,
                        shader_location: a.location,
                    })
                    .collect()
            })
            .collect();
        let buffers: Vec<_> = desc
            .vertex_buffers
            .iter()
            .zip(&attributes)
            .map(|(b, attributes)| {
                Some(wgpu::VertexBufferLayout {
                    array_stride: b.stride,
                    step_mode: match b.step {
                        StepMode::Vertex => wgpu::VertexStepMode::Vertex,
                        StepMode::Instance => wgpu::VertexStepMode::Instance,
                    },
                    attributes,
                })
            })
            .collect();
        let targets: Vec<_> = desc
            .color_targets
            .iter()
            .map(|t| {
                Some(wgpu::ColorTargetState {
                    format: format(t.format),
                    blend: blend(t.blend),
                    write_mask: wgpu::ColorWrites::ALL,
                })
            })
            .collect();
        let p = desc.primitive;
        let p = self.scoped(|s| {
            s.device
                .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                    label: None,
                    layout: Some(layout),
                    vertex: wgpu::VertexState {
                        module: vs,
                        entry_point: Some(&desc.vertex.entry),
                        compilation_options: Default::default(),
                        buffers: &buffers,
                    },
                    primitive: wgpu::PrimitiveState {
                        topology: match p.topology {
                            Topology::PointList => wgpu::PrimitiveTopology::PointList,
                            Topology::LineList => wgpu::PrimitiveTopology::LineList,
                            Topology::TriangleList => wgpu::PrimitiveTopology::TriangleList,
                            Topology::TriangleStrip => wgpu::PrimitiveTopology::TriangleStrip,
                        },
                        front_face: match p.front_face {
                            FrontFace::Ccw => wgpu::FrontFace::Ccw,
                            FrontFace::Cw => wgpu::FrontFace::Cw,
                        },
                        cull_mode: match p.cull {
                            CullMode::None => None,
                            CullMode::Front => Some(wgpu::Face::Front),
                            CullMode::Back => Some(wgpu::Face::Back),
                        },
                        ..Default::default()
                    },
                    depth_stencil: desc.depth.map(|d| wgpu::DepthStencilState {
                        format: format(d.format),
                        depth_write_enabled: Some(d.write),
                        depth_compare: Some(compare(d.compare)),
                        stencil: Default::default(),
                        bias: Default::default(),
                    }),
                    multisample: Default::default(),
                    fragment: fs.map(|(module, entry)| wgpu::FragmentState {
                        module,
                        entry_point: Some(entry),
                        compilation_options: Default::default(),
                        targets: &targets,
                    }),
                    multiview_mask: None,
                    cache: None,
                })
        })?;
        Ok(RenderPipelineHandle(self.render_pipelines.insert(p)))
    }

    fn create_query_set(&mut self, count: u32) -> Result<QuerySetHandle> {
        if self.caps.timestamps == Timestamps::None {
            return Err(RhiError::Unsupported("timestamp queries"));
        }
        let q = self.scoped(|s| {
            s.device.create_query_set(&wgpu::QuerySetDescriptor {
                label: None,
                ty: wgpu::QueryType::Timestamp,
                count,
            })
        })?;
        Ok(QuerySetHandle(self.query_sets.insert(q)))
    }

    fn destroy(&mut self, handle: AnyHandle) -> Result<()> {
        use AnyHandle::*;
        match handle {
            BufferHandle(h) => self.buffers.remove(h.0).map(drop),
            TextureHandle(h) => self.textures.remove(h.0).map(drop),
            TextureViewHandle(h) => self.views.remove(h.0).map(drop),
            SamplerHandle(h) => self.samplers.remove(h.0).map(drop),
            ShaderHandle(h) => self.shaders.remove(h.0).map(drop),
            BindGroupLayoutHandle(h) => self.bind_group_layouts.remove(h.0).map(drop),
            PipelineLayoutHandle(h) => self.pipeline_layouts.remove(h.0).map(drop),
            BindGroupHandle(h) => self.bind_groups.remove(h.0).map(drop),
            ComputePipelineHandle(h) => self.compute_pipelines.remove(h.0).map(drop),
            RenderPipelineHandle(h) => self.render_pipelines.remove(h.0).map(drop),
            QuerySetHandle(h) => self.query_sets.remove(h.0).map(drop),
            SurfaceHandle(h) => self.surfaces.remove(h.0).map(drop),
        }
    }

    fn write_buffer(&mut self, buffer: BufferHandle, offset: u64, data: &[u8]) -> Result<()> {
        let b = self.buffers.get(buffer.0)?;
        self.scoped(|s| s.queue.write_buffer(b, offset, data))
    }

    fn write_texture(&mut self, dst: TextureRegion, data: &[u8], bytes_per_row: u32) -> Result<()> {
        let info = self.texel_copy(&dst)?;
        self.scoped(|s| {
            s.queue.write_texture(
                info,
                data,
                texel_layout(0, bytes_per_row, &dst),
                extent(dst.size),
            )
        })
    }

    #[cfg(target_arch = "wasm32")]
    fn read_buffer(&mut self, _buffer: BufferHandle, _offset: u64, _size: u64) -> Result<Vec<u8>> {
        Err(RhiError::Unsupported("blocking buffer readback on wasm32"))
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn read_buffer(&mut self, buffer: BufferHandle, offset: u64, size: u64) -> Result<Vec<u8>> {
        let src = self.buffers.get(buffer.0)?;
        let staging = self.scoped(|s| {
            let staging = s.device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size,
                usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let mut enc = s.device.create_command_encoder(&Default::default());
            enc.copy_buffer_to_buffer(src, offset, &staging, 0, size);
            s.queue.submit([enc.finish()]);
            staging
        })?;
        let (tx, rx) = std::sync::mpsc::channel();
        staging.map_async(wgpu::MapMode::Read, .., move |r| drop(tx.send(r)));
        self.device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(|e| RhiError::Backend(e.to_string()))?;
        rx.recv()
            .map_err(|e| RhiError::Backend(e.to_string()))?
            .map_err(|e| RhiError::Backend(e.to_string()))?;
        let data = staging
            .get_mapped_range(..)
            .map_err(|e| RhiError::Backend(e.to_string()))?
            .to_vec();
        Ok(data)
    }

    fn submit(&mut self, list: &CommandList) -> Result<()> {
        let commands = self.scoped(|s| s.record(list))??;
        self.scoped(|s| {
            s.queue.submit([commands]);
        })
    }

    fn wait_idle(&mut self) -> Result<()> {
        self.device
            .poll(wgpu::PollType::wait_indefinitely())
            .map(drop)
            .map_err(|e| RhiError::Backend(e.to_string()))
    }

    fn create_surface(&mut self, window: Box<dyn SurfaceWindow>) -> Result<SurfaceHandle> {
        let surface = self
            .instance
            .create_surface(wgpu::SurfaceTarget::DisplayAndWindow(Box::new(window)))
            .map_err(|e| RhiError::Backend(e.to_string()))?;
        Ok(SurfaceHandle(self.surfaces.insert(Surface {
            surface,
            configured: false,
            frame: None,
        })))
    }

    fn configure_surface(
        &mut self,
        surface: SurfaceHandle,
        config: &SurfaceConfig,
    ) -> Result<TextureFormat> {
        let s = self.surfaces.get(surface.0)?;
        let supported = s.surface.get_capabilities(&self.adapter).formats;
        let (ours, theirs) = FORMATS
            .iter()
            .find(|(_, w)| supported.contains(w))
            .copied()
            .ok_or(RhiError::Unsupported("no surface format the RHI knows"))?;
        let mut cfg = s
            .surface
            .get_default_config(&self.adapter, config.width, config.height)
            .ok_or(RhiError::Unsupported("surface on this adapter"))?;
        cfg.format = theirs;
        cfg.present_mode = if config.vsync {
            wgpu::PresentMode::AutoVsync
        } else {
            wgpu::PresentMode::AutoNoVsync
        };
        self.scoped(|_| s.surface.configure(&self.device, &cfg))?;
        self.surfaces.get_mut(surface.0)?.configured = true;
        Ok(ours)
    }

    fn acquire_frame(&mut self, surface: SurfaceHandle) -> Result<SurfaceFrame> {
        let s = self.surfaces.get(surface.0)?;
        if !s.configured || s.frame.is_some() {
            return Err(RhiError::Validation(
                "surface is not configured or a frame is already acquired".into(),
            ));
        }
        let st = match s.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(t)
            | wgpu::CurrentSurfaceTexture::Suboptimal(t) => t,
            other => {
                return Err(RhiError::Backend(format!(
                    "acquiring a surface frame failed: {other:?}"
                )));
            }
        };
        let view = st.texture.create_view(&Default::default());
        let frame = SurfaceFrame {
            texture: TextureHandle(self.textures.insert(st.texture.clone())),
            view: TextureViewHandle(self.views.insert(view)),
        };
        self.surfaces.get_mut(surface.0)?.frame = Some((st, frame));
        Ok(frame)
    }

    fn present(&mut self, surface: SurfaceHandle) -> Result<()> {
        let (st, frame) = self
            .surfaces
            .get_mut(surface.0)?
            .frame
            .take()
            .ok_or(RhiError::Validation("no acquired frame to present".into()))?;
        self.views.remove(frame.view.0)?;
        self.textures.remove(frame.texture.0)?;
        self.queue.present(st);
        Ok(())
    }
}
