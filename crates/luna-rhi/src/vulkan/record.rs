//! Translates a `CommandList` into a Vulkan command buffer.

use std::collections::HashMap;

use ash::vk;

use super::{Buffer, Pipeline, Texture, VulkanBackend, conv, invalid};
use crate::*;

/// Texture layouts a recorded list leaves behind, by texture handle; committed after submit.
pub(super) type Layouts = HashMap<u64, Vec<vk::ImageLayout>>;

/// Records `list` into the begun `cb`.
pub(super) fn record(
    b: &VulkanBackend,
    cb: vk::CommandBuffer,
    list: &CommandList,
) -> Result<Layouts> {
    let mut r = Recorder {
        b,
        cb,
        layouts: HashMap::new(),
        bind_point: vk::PipelineBindPoint::GRAPHICS,
        pipeline: None,
        groups: Vec::new(),
        end_timestamp: None,
    };
    for command in &list.commands {
        r.command(command)?;
    }
    Ok(r.layouts)
}

/// Whether `count` argument blocks are one indirect draw command on a device that takes up
/// to `multi_draw` blocks in one (none without multi-draw). Otherwise each block is a draw
/// of its own.
fn one_draw_command(count: u32, multi_draw: Option<u32>) -> bool {
    multi_draw.is_some_and(|max| count <= max)
}

/// The viewport over a rectangle of texels whose top-left texel is (`x`, `y`). Its negative
/// height makes clip-space y point up, as in WebGPU.
fn viewport(x: u32, y: u32, width: u32, height: u32) -> vk::Viewport {
    vk::Viewport {
        x: x as f32,
        y: (y + height) as f32,
        width: width as f32,
        height: -(height as f32),
        min_depth: 0.0,
        max_depth: 1.0,
    }
}

struct BoundGroup<'a> {
    set: vk::DescriptorSet,
    offsets: &'a [u32],
    dirty: bool,
}

struct Recorder<'a> {
    b: &'a VulkanBackend,
    cb: vk::CommandBuffer,
    layouts: Layouts,
    bind_point: vk::PipelineBindPoint,
    /// Layout and set count of the bound pipeline.
    pipeline: Option<(vk::PipelineLayout, u32)>,
    groups: Vec<Option<BoundGroup<'a>>>,
    end_timestamp: Option<(vk::QueryPool, u32)>,
}

impl<'a> Recorder<'a> {
    fn d(&self) -> &'a ash::Device {
        &self.b.device
    }

    fn buffer(&self, h: BufferHandle, usage: BufferUsage) -> Result<&'a Buffer> {
        let b = self.b.buffers.get(h.0)?;
        if b.usage.contains(usage) {
            Ok(b)
        } else {
            Err(invalid(format!("buffer lacks usage {usage:?}")))
        }
    }

    /// The texture and its layouts as recorded so far in this list.
    fn texture(&mut self, h: TextureHandle) -> Result<(&'a Texture, &mut Vec<vk::ImageLayout>)> {
        let t = self.b.textures.get(h.0)?;
        let layouts = self.layouts.entry(h.0).or_insert_with(|| t.layouts.clone());
        Ok((t, layouts))
    }

    /// The layout every subresource of `range` is in, when it is one of `allowed`.
    fn layout_in(
        &mut self,
        h: TextureHandle,
        range: TextureRange,
        allowed: &[vk::ImageLayout],
        state: &str,
    ) -> Result<vk::ImageLayout> {
        let (t, layouts) = self.texture(h)?;
        let mut found = t.subresources(range).map(|s| layouts[s]);
        let first = found.next().unwrap();
        if found.all(|l| l == first) && allowed.contains(&first) {
            Ok(first)
        } else {
            Err(invalid(format!(
                "texture is used as {state} but no barrier moved it to that state (layout {first:?})"
            )))
        }
    }

    fn query_set(&self, h: QuerySetHandle, index: u32) -> Result<vk::QueryPool> {
        let q = self.b.query_sets.get(h.0)?;
        if index < q.count {
            Ok(q.raw)
        } else {
            Err(invalid(format!(
                "query {index} is outside a set of {}",
                q.count
            )))
        }
    }

    fn timestamp(&self, pool: vk::QueryPool, index: u32, stage: vk::PipelineStageFlags2) {
        unsafe {
            self.d().cmd_write_timestamp2(self.cb, stage, pool, index);
        }
    }

    /// Resets the pass's queries (not allowed inside rendering) and writes the begin timestamp.
    fn begin_timestamps(&mut self, t: Option<PassTimestamps>) -> Result<()> {
        let Some(t) = t else { return Ok(()) };
        for index in t.begin.into_iter().chain(t.end) {
            let pool = self.query_set(t.query_set, index)?;
            unsafe { self.d().cmd_reset_query_pool(self.cb, pool, index, 1) };
        }
        if let Some(index) = t.begin {
            let pool = self.query_set(t.query_set, index)?;
            self.timestamp(pool, index, vk::PipelineStageFlags2::TOP_OF_PIPE);
        }
        self.end_timestamp = match t.end {
            Some(index) => Some((self.query_set(t.query_set, index)?, index)),
            None => None,
        };
        Ok(())
    }

    fn start_pass(&mut self, bind_point: vk::PipelineBindPoint) {
        self.bind_point = bind_point;
        self.pipeline = None;
        self.groups.clear();
    }

    fn end_pass(&mut self) {
        if let Some((pool, index)) = self.end_timestamp.take() {
            self.timestamp(pool, index, vk::PipelineStageFlags2::ALL_COMMANDS);
        }
    }

    fn begin_render_pass(&mut self, desc: &RenderPassDesc) -> Result<()> {
        use vk::ImageLayout as L;
        self.begin_timestamps(desc.timestamps)?;
        let mut extent = vk::Extent2D {
            width: u32::MAX,
            height: u32::MAX,
        };
        let mut shrink = |e: vk::Extent2D| {
            extent.width = extent.width.min(e.width);
            extent.height = extent.height.min(e.height);
        };
        let store = |s: StoreOp| match s {
            StoreOp::Store => vk::AttachmentStoreOp::STORE,
            StoreOp::Discard => vk::AttachmentStoreOp::DONT_CARE,
        };
        let mut colors = Vec::new();
        for a in &desc.color {
            let v = self.b.views.get(a.view.0)?;
            let layout = self.layout_in(
                v.texture,
                v.range,
                &[L::COLOR_ATTACHMENT_OPTIMAL, L::GENERAL],
                "ColorTarget",
            )?;
            shrink(v.extent);
            let (load, clear) = match a.load {
                LoadOp::Load => (vk::AttachmentLoadOp::LOAD, vk::ClearValue::default()),
                LoadOp::Clear(c) => (vk::AttachmentLoadOp::CLEAR, conv::clear_color(v.format, c)),
            };
            colors.push(
                vk::RenderingAttachmentInfo::default()
                    .image_view(v.raw)
                    .image_layout(layout)
                    .load_op(load)
                    .store_op(store(a.store))
                    .clear_value(clear),
            );
        }
        let depth = match &desc.depth {
            Some(a) => {
                let v = self.b.views.get(a.view.0)?;
                let layout = self.layout_in(
                    v.texture,
                    v.range,
                    &[
                        L::DEPTH_ATTACHMENT_OPTIMAL,
                        L::DEPTH_READ_ONLY_OPTIMAL,
                        L::GENERAL,
                    ],
                    "DepthWrite or DepthRead",
                )?;
                shrink(v.extent);
                let (load, depth) = match a.load {
                    LoadOp::Load => (vk::AttachmentLoadOp::LOAD, 0.0),
                    LoadOp::Clear(d) => (vk::AttachmentLoadOp::CLEAR, d),
                };
                Some(
                    vk::RenderingAttachmentInfo::default()
                        .image_view(v.raw)
                        .image_layout(layout)
                        .load_op(load)
                        .store_op(store(a.store))
                        .clear_value(vk::ClearValue {
                            depth_stencil: vk::ClearDepthStencilValue { depth, stencil: 0 },
                        }),
                )
            }
            None => None,
        };
        if extent.width == u32::MAX {
            return Err(invalid("render pass has no attachments"));
        }
        let area = vk::Rect2D {
            offset: vk::Offset2D::default(),
            extent,
        };
        let mut info = vk::RenderingInfo::default()
            .render_area(area)
            .layer_count(1)
            .color_attachments(&colors);
        if let Some(depth) = &depth {
            info = info.depth_attachment(depth);
        }
        let viewport = viewport(0, 0, extent.width, extent.height);
        unsafe {
            self.d().cmd_begin_rendering(self.cb, &info);
            self.d().cmd_set_viewport(self.cb, 0, &[viewport]);
            self.d().cmd_set_scissor(self.cb, 0, &[area]);
            self.d().cmd_set_blend_constants(self.cb, &[0.0; 4]);
        }
        self.start_pass(vk::PipelineBindPoint::GRAPHICS);
        Ok(())
    }

    fn bind_pipeline(&mut self, p: &Pipeline) {
        unsafe { self.d().cmd_bind_pipeline(self.cb, self.bind_point, p.raw) };
        self.pipeline = Some((p.layout, p.set_count));
        for g in self.groups.iter_mut().flatten() {
            g.dirty = true;
        }
    }

    /// Binds the bind groups set since the last draw or dispatch with the bound pipeline's layout.
    fn bind_groups(&mut self) {
        let Some((layout, set_count)) = self.pipeline else {
            return;
        };
        let (d, cb, bind_point) = (self.d(), self.cb, self.bind_point);
        for (index, g) in self.groups.iter_mut().enumerate() {
            if let Some(g) = g.as_mut().filter(|g| g.dirty && (index as u32) < set_count) {
                unsafe {
                    d.cmd_bind_descriptor_sets(
                        cb,
                        bind_point,
                        layout,
                        index as u32,
                        &[g.set],
                        g.offsets,
                    )
                };
                g.dirty = false;
            }
        }
    }

    fn barrier(&mut self, buffers: &[BufferBarrier], textures: &[TextureBarrier]) -> Result<()> {
        let mut buffer_barriers = Vec::new();
        for x in buffers {
            let (src_stage, src_access) = conv::scope(x.before);
            let (dst_stage, dst_access) = conv::scope(x.after);
            buffer_barriers.push(
                vk::BufferMemoryBarrier2::default()
                    .src_stage_mask(src_stage)
                    .src_access_mask(src_access)
                    .dst_stage_mask(dst_stage)
                    .dst_access_mask(dst_access)
                    .buffer(self.b.buffers.get(x.buffer.0)?.raw)
                    .size(vk::WHOLE_SIZE),
            );
        }
        let mut image_barriers = Vec::new();
        for x in textures {
            let (t, layouts) = self.texture(x.texture)?;
            let range = t.resolve(x.range)?;
            let new = conv::layout(x.after);
            if new == vk::ImageLayout::UNDEFINED {
                // Moving to Undefined keeps nothing, so there is nothing to order.
                continue;
            }
            let (dst_stage, dst_access) = conv::scope(x.after);
            for s in t.subresources(range) {
                let old = layouts[s];
                // When the tracked layout disagrees with `before`, the earlier use is unknown:
                // wait for all of it.
                let (src_stage, src_access) = if old == conv::layout(x.before) {
                    conv::scope(x.before)
                } else {
                    (
                        vk::PipelineStageFlags2::ALL_COMMANDS,
                        vk::AccessFlags2::MEMORY_WRITE,
                    )
                };
                image_barriers.push(
                    vk::ImageMemoryBarrier2::default()
                        .src_stage_mask(src_stage)
                        .src_access_mask(src_access)
                        .dst_stage_mask(dst_stage)
                        .dst_access_mask(dst_access)
                        .old_layout(old)
                        .new_layout(new)
                        .image(t.raw)
                        .subresource_range(t.subresource(s)),
                );
                layouts[s] = new;
            }
        }
        if !buffer_barriers.is_empty() || !image_barriers.is_empty() {
            unsafe {
                self.d().cmd_pipeline_barrier2(
                    self.cb,
                    &vk::DependencyInfo::default()
                        .buffer_memory_barriers(&buffer_barriers)
                        .image_memory_barriers(&image_barriers),
                )
            };
        }
        Ok(())
    }

    /// Checks that a buffer side of a buffer/texture copy fits in the buffer.
    fn texel_buffer(
        &self,
        h: BufferHandle,
        usage: BufferUsage,
        copy: &vk::BufferImageCopy,
        bpp: u32,
    ) -> Result<vk::Buffer> {
        let b = self.buffer(h, usage)?;
        let row = copy.buffer_row_length as u64 * bpp as u64;
        let rows = copy.image_extent.height as u64
            * (copy.image_extent.depth as u64 * copy.image_subresource.layer_count as u64);
        let end = copy.buffer_offset
            + row * rows.saturating_sub(1)
            + copy.image_extent.width as u64 * bpp as u64;
        if end <= b.size {
            Ok(b.raw)
        } else {
            Err(invalid(format!(
                "texture copy needs {end} bytes of a {}-byte buffer",
                b.size
            )))
        }
    }

    fn command(&mut self, command: &'a Command) -> Result<()> {
        use vk::ImageLayout as L;
        let (d, cb) = (self.d(), self.cb);
        match command {
            Command::BeginRenderPass(desc) => self.begin_render_pass(desc)?,
            Command::EndRenderPass => {
                unsafe { d.cmd_end_rendering(cb) };
                self.end_pass();
            }
            Command::BeginComputePass(desc) => {
                self.begin_timestamps(desc.timestamps)?;
                self.start_pass(vk::PipelineBindPoint::COMPUTE);
            }
            Command::EndComputePass => self.end_pass(),
            Command::SetRenderPipeline(p) => self.bind_pipeline(self.b.render_pipelines.get(p.0)?),
            Command::SetComputePipeline(p) => {
                self.bind_pipeline(self.b.compute_pipelines.get(p.0)?)
            }
            Command::SetBindGroup {
                index,
                group,
                dynamic_offsets,
            } => {
                let set = self.b.bind_groups.get(group.0)?.set;
                let index = *index as usize;
                if self.groups.len() <= index {
                    self.groups.resize_with(index + 1, || None);
                }
                self.groups[index] = Some(BoundGroup {
                    set,
                    offsets: dynamic_offsets,
                    dirty: true,
                });
            }
            &Command::SetVertexBuffer {
                slot,
                buffer,
                offset,
            } => unsafe {
                d.cmd_bind_vertex_buffers(
                    cb,
                    slot,
                    &[self.buffer(buffer, BufferUsage::VERTEX)?.raw],
                    &[offset],
                )
            },
            &Command::SetIndexBuffer {
                buffer,
                offset,
                format,
            } => unsafe {
                d.cmd_bind_index_buffer(
                    cb,
                    self.buffer(buffer, BufferUsage::INDEX)?.raw,
                    offset,
                    match format {
                        IndexFormat::U16 => vk::IndexType::UINT16,
                        IndexFormat::U32 => vk::IndexType::UINT32,
                    },
                )
            },
            Command::SetBlendConstant(c) => unsafe { d.cmd_set_blend_constants(cb, c) },
            &Command::SetViewport {
                x,
                y,
                width,
                height,
            } => unsafe { d.cmd_set_viewport(cb, 0, &[viewport(x, y, width, height)]) },
            &Command::SetScissor {
                x,
                y,
                width,
                height,
            } => {
                // Checked to lie inside the attachment, so the corner fits an `i32`.
                let rect = vk::Rect2D {
                    offset: vk::Offset2D {
                        x: x as i32,
                        y: y as i32,
                    },
                    extent: vk::Extent2D { width, height },
                };
                unsafe { d.cmd_set_scissor(cb, 0, &[rect]) }
            }
            &Command::Draw {
                vertex_count,
                instance_count,
                first_vertex,
                first_instance,
            } => {
                self.bind_groups();
                unsafe {
                    d.cmd_draw(
                        cb,
                        vertex_count,
                        instance_count,
                        first_vertex,
                        first_instance,
                    )
                }
            }
            &Command::DrawIndexed {
                index_count,
                instance_count,
                first_index,
                base_vertex,
                first_instance,
            } => {
                self.bind_groups();
                unsafe {
                    d.cmd_draw_indexed(
                        cb,
                        index_count,
                        instance_count,
                        first_index,
                        base_vertex,
                        first_instance,
                    )
                }
            }
            &Command::DrawIndirect {
                buffer,
                offset,
                count,
            } => {
                self.bind_groups();
                let raw = self.buffer(buffer, BufferUsage::INDIRECT)?.raw;
                if one_draw_command(count, self.b.multi_draw) {
                    unsafe { d.cmd_draw_indirect(cb, raw, offset, count, 16) }
                } else {
                    for i in 0..count as u64 {
                        unsafe { d.cmd_draw_indirect(cb, raw, offset + i * 16, 1, 16) }
                    }
                }
            }
            &Command::DrawIndirectCount {
                buffer,
                offset,
                count_buffer,
                count_offset,
                max_count,
            } => {
                self.bind_groups();
                let raw = self.buffer(buffer, BufferUsage::INDIRECT)?.raw;
                let count_raw = self.buffer(count_buffer, BufferUsage::INDIRECT)?.raw;
                unsafe {
                    d.cmd_draw_indirect_count(
                        cb,
                        raw,
                        offset,
                        count_raw,
                        count_offset,
                        max_count,
                        16,
                    )
                }
            }
            &Command::DrawIndexedIndirect {
                buffer,
                offset,
                count,
            } => {
                self.bind_groups();
                let raw = self.buffer(buffer, BufferUsage::INDIRECT)?.raw;
                if one_draw_command(count, self.b.multi_draw) {
                    unsafe { d.cmd_draw_indexed_indirect(cb, raw, offset, count, 20) }
                } else {
                    for i in 0..count as u64 {
                        unsafe { d.cmd_draw_indexed_indirect(cb, raw, offset + i * 20, 1, 20) }
                    }
                }
            }
            &Command::Dispatch { x, y, z } => {
                self.bind_groups();
                unsafe { d.cmd_dispatch(cb, x, y, z) }
            }
            &Command::DispatchIndirect { buffer, offset } => {
                self.bind_groups();
                let raw = self.buffer(buffer, BufferUsage::INDIRECT)?.raw;
                unsafe { d.cmd_dispatch_indirect(cb, raw, offset) }
            }
            &Command::CopyBufferToBuffer {
                src,
                src_offset,
                dst,
                dst_offset,
                size,
            } => {
                let src = self
                    .b
                    .buffer_range(src, src_offset, size, BufferUsage::COPY_SRC)?;
                let dst = self
                    .b
                    .buffer_range(dst, dst_offset, size, BufferUsage::COPY_DST)?;
                unsafe {
                    d.cmd_copy_buffer(
                        cb,
                        src,
                        dst,
                        &[vk::BufferCopy {
                            src_offset,
                            dst_offset,
                            size,
                        }],
                    )
                }
            }
            &Command::CopyBufferToTexture {
                src,
                src_offset,
                bytes_per_row,
                dst,
            } => {
                let t = self.b.textures.get(dst.texture.0)?;
                let (copy, range) = t.copy_region(&dst, src_offset, bytes_per_row)?;
                let bpp = t.desc.format.bytes_per_pixel();
                let src = self.texel_buffer(src, BufferUsage::COPY_SRC, &copy, bpp)?;
                let layout = self.layout_in(
                    dst.texture,
                    range,
                    &[L::TRANSFER_DST_OPTIMAL, L::GENERAL],
                    "CopyDst",
                )?;
                unsafe { d.cmd_copy_buffer_to_image(cb, src, t.raw, layout, &[copy]) }
            }
            &Command::CopyTextureToBuffer {
                src,
                dst,
                dst_offset,
                bytes_per_row,
            } => {
                let t = self.b.textures.get(src.texture.0)?;
                let (copy, range) = t.copy_region(&src, dst_offset, bytes_per_row)?;
                let bpp = t.desc.format.bytes_per_pixel();
                let dst = self.texel_buffer(dst, BufferUsage::COPY_DST, &copy, bpp)?;
                let layout = self.layout_in(
                    src.texture,
                    range,
                    &[L::TRANSFER_SRC_OPTIMAL, L::GENERAL],
                    "CopySrc",
                )?;
                unsafe { d.cmd_copy_image_to_buffer(cb, t.raw, layout, dst, &[copy]) }
            }
            &Command::CopyTextureToTexture { src, dst } => {
                let (src_tex, dst_tex) = (
                    self.b.textures.get(src.texture.0)?,
                    self.b.textures.get(dst.texture.0)?,
                );
                if src_tex.desc.format != dst_tex.desc.format {
                    return Err(invalid("texture copy between different formats"));
                }
                let row = src.size[0] * src_tex.desc.format.bytes_per_pixel();
                let (from, src_range) = src_tex.copy_region(&src, 0, row)?;
                let (to, dst_range) = dst_tex.copy_region(&dst, 0, row)?;
                let src_layout = self.layout_in(
                    src.texture,
                    src_range,
                    &[L::TRANSFER_SRC_OPTIMAL, L::GENERAL],
                    "CopySrc",
                )?;
                let dst_layout = self.layout_in(
                    dst.texture,
                    dst_range,
                    &[L::TRANSFER_DST_OPTIMAL, L::GENERAL],
                    "CopyDst",
                )?;
                let region = vk::ImageCopy2::default()
                    .src_subresource(from.image_subresource)
                    .src_offset(from.image_offset)
                    .dst_subresource(to.image_subresource)
                    .dst_offset(to.image_offset)
                    .extent(from.image_extent);
                let info = vk::CopyImageInfo2::default()
                    .src_image(src_tex.raw)
                    .src_image_layout(src_layout)
                    .dst_image(dst_tex.raw)
                    .dst_image_layout(dst_layout)
                    .regions(std::slice::from_ref(&region));
                unsafe { d.cmd_copy_image2(cb, &info) }
            }
            &Command::ClearBuffer {
                buffer,
                offset,
                size,
            } => {
                let raw = self
                    .b
                    .buffer_range(buffer, offset, size, BufferUsage::COPY_DST)?;
                if size > 0 {
                    unsafe { d.cmd_fill_buffer(cb, raw, offset, size, 0) }
                }
            }
            Command::Barrier { buffers, textures } => self.barrier(buffers, textures)?,
            &Command::WriteTimestamp { query_set, index } => {
                let pool = self.query_set(query_set, index)?;
                unsafe { d.cmd_reset_query_pool(cb, pool, index, 1) };
                self.timestamp(pool, index, vk::PipelineStageFlags2::ALL_COMMANDS);
            }
            &Command::ResolveQuerySet {
                query_set,
                first,
                count,
                dst,
                dst_offset,
            } => {
                let pool = self.query_set(query_set, (first + count).saturating_sub(1))?;
                if !dst_offset.is_multiple_of(8) {
                    return Err(invalid("query resolve offset must be a multiple of 8"));
                }
                let dst = self.b.buffer_range(
                    dst,
                    dst_offset,
                    count as u64 * 8,
                    BufferUsage::QUERY_RESOLVE,
                )?;
                unsafe {
                    d.cmd_copy_query_pool_results(
                        cb,
                        pool,
                        first,
                        count,
                        dst,
                        dst_offset,
                        8,
                        vk::QueryResultFlags::TYPE_64 | vk::QueryResultFlags::WAIT,
                    )
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::one_draw_command;

    #[test]
    fn argument_blocks_are_one_draw_command_only_when_the_device_takes_that_many() {
        assert!(one_draw_command(2, Some(65535)));
        assert!(one_draw_command(65535, Some(65535)));
        assert!(!one_draw_command(65536, Some(65535)), "above the limit");
        assert!(!one_draw_command(2, None), "no multi-draw");
    }
}
