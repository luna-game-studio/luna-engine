//! A backend without a GPU: checks handles, usages and ranges, and keeps buffer bytes in host
//! memory so transfers can be observed. Shaders never run.

use crate::pool::Pool;
use crate::*;

struct Buffer {
    usage: BufferUsage,
    data: Vec<u8>,
}

pub struct NullBackend {
    caps: Capabilities,
    buffers: Pool<Buffer>,
    textures: Pool<TextureDesc>,
    views: Pool<TextureViewDesc>,
    samplers: Pool<()>,
    shaders: Pool<()>,
    bind_group_layouts: Pool<Vec<BindGroupLayoutEntry>>,
    pipeline_layouts: Pool<()>,
    /// The layout entries of each group.
    bind_groups: Pool<Vec<BindGroupLayoutEntry>>,
    compute_pipelines: Pool<()>,
    render_pipelines: Pool<()>,
    query_sets: Pool<u32>,
    surfaces: Pool<Surface>,
}

impl NullBackend {
    pub fn new() -> Self {
        Self::with_capabilities(Capabilities::baseline(BackendKind::Null, "null"))
    }

    /// A null backend that reports and validates against `caps`.
    pub fn with_capabilities(caps: Capabilities) -> Self {
        NullBackend {
            caps,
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
        }
    }

    /// The byte range `offset..offset + size` of a buffer that has `usage`.
    fn range(
        &self,
        buffer: BufferHandle,
        offset: u64,
        size: u64,
        usage: BufferUsage,
    ) -> Result<std::ops::Range<usize>> {
        let b = self.buffers.get(buffer.0)?;
        if !b.usage.contains(usage) {
            return Err(RhiError::Validation(format!(
                "buffer lacks usage {usage:?}"
            )));
        }
        if !offset.is_multiple_of(4) || !size.is_multiple_of(4) {
            return Err(RhiError::Validation(
                "buffer offset and size must be multiples of 4".into(),
            ));
        }
        match offset.checked_add(size) {
            Some(end) if end <= b.data.len() as u64 => Ok(offset as usize..end as usize),
            _ => Err(RhiError::Validation(format!(
                "range {offset}+{size} is outside a {}-byte buffer",
                b.data.len()
            ))),
        }
    }
}

impl Default for NullBackend {
    fn default() -> Self {
        Self::new()
    }
}

impl Backend for NullBackend {
    fn capabilities(&self) -> &Capabilities {
        &self.caps
    }

    fn create_buffer(&mut self, desc: &BufferDesc) -> Result<BufferHandle> {
        if desc.size > self.caps.limits.max_buffer_size {
            return Err(RhiError::Validation(format!(
                "buffer size {} exceeds the limit",
                desc.size
            )));
        }
        Ok(BufferHandle(self.buffers.insert(Buffer {
            usage: desc.usage,
            data: vec![0; desc.size as usize],
        })))
    }

    fn create_texture(&mut self, desc: &TextureDesc) -> Result<TextureHandle> {
        validate::check_texture(&self.caps, desc)?;
        Ok(TextureHandle(self.textures.insert(*desc)))
    }

    fn create_texture_view(&mut self, desc: &TextureViewDesc) -> Result<TextureViewHandle> {
        self.textures.get(desc.texture.0)?;
        Ok(TextureViewHandle(self.views.insert(*desc)))
    }

    fn create_sampler(&mut self, _desc: &SamplerDesc) -> Result<SamplerHandle> {
        Ok(SamplerHandle(self.samplers.insert(())))
    }

    fn create_shader(&mut self, _wgsl: &str) -> Result<ShaderHandle> {
        Ok(ShaderHandle(self.shaders.insert(())))
    }

    fn create_bind_group_layout(
        &mut self,
        entries: &[BindGroupLayoutEntry],
    ) -> Result<BindGroupLayoutHandle> {
        validate::check_layout(&self.caps, entries)?;
        Ok(BindGroupLayoutHandle(
            self.bind_group_layouts.insert(entries.to_vec()),
        ))
    }

    fn create_pipeline_layout(
        &mut self,
        groups: &[BindGroupLayoutHandle],
    ) -> Result<PipelineLayoutHandle> {
        for g in groups {
            self.bind_group_layouts.get(g.0)?;
        }
        Ok(PipelineLayoutHandle(self.pipeline_layouts.insert(())))
    }

    fn create_bind_group(&mut self, desc: &BindGroupDesc) -> Result<BindGroupHandle> {
        let layout = self.bind_group_layouts.get(desc.layout.0)?;
        for e in &desc.entries {
            validate::check_binding(layout, e.binding, 0, &e.resource)?;
            self.check_resource(&e.resource)?;
        }
        let layout = layout.clone();
        Ok(BindGroupHandle(self.bind_groups.insert(layout)))
    }

    fn update_bind_group(
        &mut self,
        group: BindGroupHandle,
        writes: &[BindGroupWrite],
    ) -> Result<()> {
        let layout = self.bind_groups.get(group.0)?;
        for w in writes {
            validate::check_write(layout, w)?;
            self.check_resource(&w.resource)?;
        }
        Ok(())
    }

    fn create_compute_pipeline(
        &mut self,
        desc: &ComputePipelineDesc,
    ) -> Result<ComputePipelineHandle> {
        self.pipeline_layouts.get(desc.layout.0)?;
        self.shaders.get(desc.compute.shader.0)?;
        Ok(ComputePipelineHandle(self.compute_pipelines.insert(())))
    }

    fn create_render_pipeline(
        &mut self,
        desc: &RenderPipelineDesc,
    ) -> Result<RenderPipelineHandle> {
        self.pipeline_layouts.get(desc.layout.0)?;
        for s in std::iter::once(&desc.vertex).chain(&desc.fragment) {
            self.shaders.get(s.shader.0)?;
        }
        Ok(RenderPipelineHandle(self.render_pipelines.insert(())))
    }

    fn create_query_set(&mut self, count: u32) -> Result<QuerySetHandle> {
        Ok(QuerySetHandle(self.query_sets.insert(count)))
    }

    fn destroy(&mut self, handle: AnyHandle) -> Result<()> {
        use AnyHandle::*;
        match handle {
            BufferHandle(h) => self.buffers.remove(h.0).map(drop),
            TextureHandle(h) => self.textures.remove(h.0).map(drop),
            TextureViewHandle(h) => self.views.remove(h.0).map(drop),
            SamplerHandle(h) => self.samplers.remove(h.0),
            ShaderHandle(h) => self.shaders.remove(h.0),
            BindGroupLayoutHandle(h) => self.bind_group_layouts.remove(h.0).map(drop),
            PipelineLayoutHandle(h) => self.pipeline_layouts.remove(h.0),
            BindGroupHandle(h) => self.bind_groups.remove(h.0).map(drop),
            ComputePipelineHandle(h) => self.compute_pipelines.remove(h.0),
            RenderPipelineHandle(h) => self.render_pipelines.remove(h.0),
            QuerySetHandle(h) => self.query_sets.remove(h.0).map(drop),
            SurfaceHandle(h) => self.surfaces.remove(h.0).map(drop),
        }
    }

    fn write_buffer(&mut self, buffer: BufferHandle, offset: u64, data: &[u8]) -> Result<()> {
        let r = self.range(buffer, offset, data.len() as u64, BufferUsage::COPY_DST)?;
        self.buffers.get_mut(buffer.0)?.data[r].copy_from_slice(data);
        Ok(())
    }

    fn write_texture(
        &mut self,
        dst: TextureRegion,
        _data: &[u8],
        _bytes_per_row: u32,
    ) -> Result<()> {
        self.textures.get(dst.texture.0)?;
        Ok(())
    }

    fn read_buffer(&mut self, buffer: BufferHandle, offset: u64, size: u64) -> Result<Vec<u8>> {
        let r = self.range(buffer, offset, size, BufferUsage::COPY_SRC)?;
        Ok(self.buffers.get(buffer.0)?.data[r].to_vec())
    }

    fn submit(&mut self, list: &CommandList) -> Result<()> {
        // Check everything first so a rejected list has no effect.
        validate::check_rects(list, |v| {
            let view = self.views.get(v.0)?;
            let texture = self.textures.get(view.texture.0)?;
            let mip = view.range.base_mip;
            Ok(validate::mip_size(texture.width, texture.height, mip))
        })?;
        for command in &list.commands {
            self.check(command)?;
        }
        for command in &list.commands {
            match *command {
                Command::CopyBufferToBuffer {
                    src,
                    src_offset,
                    dst,
                    dst_offset,
                    size,
                } => {
                    let s = self.range(src, src_offset, size, BufferUsage::COPY_SRC)?;
                    let d = self.range(dst, dst_offset, size, BufferUsage::COPY_DST)?;
                    let bytes = self.buffers.get(src.0)?.data[s].to_vec();
                    self.buffers.get_mut(dst.0)?.data[d].copy_from_slice(&bytes);
                }
                Command::ClearBuffer {
                    buffer,
                    offset,
                    size,
                } => {
                    let r = self.range(buffer, offset, size, BufferUsage::COPY_DST)?;
                    self.buffers.get_mut(buffer.0)?.data[r].fill(0);
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn wait_idle(&mut self) -> Result<()> {
        Ok(())
    }

    fn create_surface(&mut self, _window: Box<dyn SurfaceWindow>) -> Result<SurfaceHandle> {
        Ok(SurfaceHandle(self.surfaces.insert(Surface {
            config: None,
            frame: None,
        })))
    }

    fn configure_surface(
        &mut self,
        surface: SurfaceHandle,
        config: &SurfaceConfig,
    ) -> Result<TextureFormat> {
        self.surfaces.get_mut(surface.0)?.config = Some(*config);
        Ok(SURFACE_FORMAT)
    }

    fn acquire_frame(&mut self, surface: SurfaceHandle) -> Result<SurfaceFrame> {
        let s = self.surfaces.get(surface.0)?;
        let (Some(config), None) = (s.config, s.frame) else {
            return Err(RhiError::Validation(
                "surface is not configured or a frame is already acquired".into(),
            ));
        };
        let usage = TextureUsage::RENDER_TARGET;
        let texture = self.create_texture(&TextureDesc::d2(
            SURFACE_FORMAT,
            config.width,
            config.height,
            usage,
        ))?;
        let view = self.create_texture_view(&TextureViewDesc::whole(texture))?;
        let frame = SurfaceFrame { texture, view };
        self.surfaces.get_mut(surface.0)?.frame = Some(frame);
        Ok(frame)
    }

    fn present(&mut self, surface: SurfaceHandle) -> Result<()> {
        let frame = self
            .surfaces
            .get_mut(surface.0)?
            .frame
            .take()
            .ok_or(RhiError::Validation("no acquired frame to present".into()))?;
        self.views.remove(frame.view.0)?;
        self.textures.remove(frame.texture.0)?;
        Ok(())
    }
}

const SURFACE_FORMAT: TextureFormat = TextureFormat::Bgra8UnormSrgb;

struct Surface {
    config: Option<SurfaceConfig>,
    frame: Option<SurfaceFrame>,
}

impl NullBackend {
    /// Every handle the resource names exists.
    fn check_resource(&self, resource: &BindingResource) -> Result<()> {
        let buffer = |b: BufferHandle| self.buffers.get(b.0).map(drop);
        let view = |v: &TextureViewHandle| self.views.get(v.0).map(drop);
        let sampler = |s: &SamplerHandle| self.samplers.get(s.0).map(drop);
        match resource {
            BindingResource::Buffer { buffer: b, .. } => buffer(*b),
            BindingResource::TextureView(v) => view(v),
            BindingResource::Sampler(s) => sampler(s),
            BindingResource::BufferArray(a) => a.iter().try_for_each(|b| buffer(b.buffer)),
            BindingResource::TextureViewArray(a) => a.iter().try_for_each(view),
            BindingResource::SamplerArray(a) => a.iter().try_for_each(sampler),
        }
    }

    /// Every handle a command names exists, and buffers have the usage the command needs.
    fn check(&self, command: &Command) -> Result<()> {
        let view = |v: TextureViewHandle| self.views.get(v.0).map(drop);
        let query_set = |q: QuerySetHandle| self.query_sets.get(q.0).map(drop);
        let texture = |t: TextureHandle| self.textures.get(t.0).map(drop);
        let buffer = |b: BufferHandle, usage: BufferUsage| {
            let found = self.buffers.get(b.0)?;
            if found.usage.contains(usage) {
                Ok(())
            } else {
                Err(RhiError::Validation(format!(
                    "buffer lacks usage {usage:?}"
                )))
            }
        };
        match command {
            Command::BeginRenderPass(desc) => {
                desc.color.iter().try_for_each(|c| view(c.view))?;
                desc.depth.iter().try_for_each(|d| view(d.view))?;
                desc.timestamps
                    .iter()
                    .try_for_each(|t| query_set(t.query_set))
            }
            Command::BeginComputePass(desc) => desc
                .timestamps
                .iter()
                .try_for_each(|t| query_set(t.query_set)),
            Command::EndRenderPass | Command::EndComputePass => Ok(()),
            Command::SetRenderPipeline(p) => self.render_pipelines.get(p.0).map(drop),
            Command::SetComputePipeline(p) => self.compute_pipelines.get(p.0).map(drop),
            Command::SetBindGroup { group, .. } => self.bind_groups.get(group.0).map(drop),
            Command::SetVertexBuffer { buffer: b, .. } => buffer(*b, BufferUsage::VERTEX),
            Command::SetIndexBuffer { buffer: b, .. } => buffer(*b, BufferUsage::INDEX),
            Command::Draw { .. }
            | Command::DrawIndexed { .. }
            | Command::Dispatch { .. }
            | Command::SetBlendConstant(_)
            | Command::SetViewport { .. }
            | Command::SetScissor { .. } => Ok(()),
            Command::DrawIndirect {
                buffer: b,
                offset,
                count,
            } => self
                .range(*b, *offset, 16 * *count as u64, BufferUsage::INDIRECT)
                .map(drop),
            Command::DrawIndexedIndirect {
                buffer: b,
                offset,
                count,
            } => self
                .range(*b, *offset, 20 * *count as u64, BufferUsage::INDIRECT)
                .map(drop),
            Command::DrawIndirectCount {
                buffer: b,
                offset,
                count_buffer,
                count_offset,
                max_count,
            } => {
                self.range(*b, *offset, 16 * *max_count as u64, BufferUsage::INDIRECT)?;
                self.range(*count_buffer, *count_offset, 4, BufferUsage::INDIRECT)
                    .map(drop)
            }
            Command::DispatchIndirect { buffer: b, offset } => {
                self.range(*b, *offset, 12, BufferUsage::INDIRECT).map(drop)
            }
            Command::CopyBufferToBuffer {
                src,
                src_offset,
                dst,
                dst_offset,
                size,
            } => {
                self.range(*src, *src_offset, *size, BufferUsage::COPY_SRC)?;
                self.range(*dst, *dst_offset, *size, BufferUsage::COPY_DST)
                    .map(drop)
            }
            Command::CopyBufferToTexture { src, dst, .. } => {
                buffer(*src, BufferUsage::COPY_SRC)?;
                texture(dst.texture)
            }
            Command::CopyTextureToBuffer { src, dst, .. } => {
                texture(src.texture)?;
                buffer(*dst, BufferUsage::COPY_DST)
            }
            Command::CopyTextureToTexture { src, dst } => {
                texture(src.texture)?;
                texture(dst.texture)
            }
            Command::ClearBuffer {
                buffer: b,
                offset,
                size,
            } => self
                .range(*b, *offset, *size, BufferUsage::COPY_DST)
                .map(drop),
            Command::Barrier { buffers, textures } => {
                buffers
                    .iter()
                    .try_for_each(|b| self.buffers.get(b.buffer.0).map(drop))?;
                textures.iter().try_for_each(|t| texture(t.texture))
            }
            Command::WriteTimestamp { query_set: q, .. } => query_set(*q),
            Command::ResolveQuerySet {
                query_set: q, dst, ..
            } => {
                query_set(*q)?;
                buffer(*dst, BufferUsage::QUERY_RESOLVE)
            }
        }
    }
}
