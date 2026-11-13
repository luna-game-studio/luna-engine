//! Backend-independent rules every command list must follow.

use crate::*;

#[derive(PartialEq, Clone, Copy, Debug)]
enum Pass {
    None,
    Render,
    Compute,
}

fn fail<T>(index: usize, msg: &str) -> Result<T> {
    Err(RhiError::Validation(format!("command {index}: {msg}")))
}

fn invalid<T>(msg: String) -> Result<T> {
    Err(RhiError::Validation(msg))
}

/// The size rule every backend checks when creating a texture, so one that is too large fails
/// the same way everywhere instead of reaching a driver.
pub(crate) fn check_texture(caps: &Capabilities, desc: &TextureDesc) -> Result<()> {
    let limit = caps.limits.max_texture_dimension_2d;
    if desc.dimension == TextureDimension::D2 && desc.width.max(desc.height) > limit {
        return invalid(format!(
            "a {} x {} texture exceeds the limit of {limit} texels per side",
            desc.width, desc.height
        ));
    }
    Ok(())
}

/// Binding array rules every backend checks when creating a bind group layout.
pub(crate) fn check_layout(caps: &Capabilities, entries: &[BindGroupLayoutEntry]) -> Result<()> {
    let has_array = entries.iter().any(|e| e.count.is_some());
    for e in entries {
        let (uniform, dynamic) = match e.kind {
            BindingKind::UniformBuffer { dynamic_offset } => (true, dynamic_offset),
            BindingKind::StorageBuffer { dynamic_offset, .. } => (false, dynamic_offset),
            _ => (false, false),
        };
        if has_array && (uniform || dynamic) {
            return invalid(format!(
                "binding {}: a layout with a binding array holds no uniform buffers or dynamic offsets",
                e.binding
            ));
        }
        let Some(count) = e.count else { continue };
        if !caps.bindless {
            return invalid(format!(
                "binding {}: binding arrays need the bindless capability",
                e.binding
            ));
        }
        let limit = match e.kind {
            BindingKind::Sampler(_) => caps.limits.max_binding_array_sampler_elements,
            _ => caps.limits.max_binding_array_elements,
        };
        if count.get() > limit {
            return invalid(format!(
                "binding {}: array of {count} exceeds the limit of {limit}",
                e.binding
            ));
        }
    }
    Ok(())
}

/// The layout entry that `resource` is written to at slot `first`, after checking that the
/// resource kind matches it and that slots `first..first + len` fit (only slot 0 for a binding
/// that is not an array).
pub(crate) fn check_binding<'l>(
    layout: &'l [BindGroupLayoutEntry],
    binding: u32,
    first: u32,
    resource: &BindingResource,
) -> Result<&'l BindGroupLayoutEntry> {
    let Some(entry) = layout.iter().find(|e| e.binding == binding) else {
        return invalid(format!("binding {binding} is not in the layout"));
    };
    use BindingResource as R;
    let matches = match entry.kind {
        BindingKind::UniformBuffer { .. } | BindingKind::StorageBuffer { .. } => {
            matches!(resource, R::Buffer { .. } | R::BufferArray(_))
        }
        BindingKind::SampledTexture { .. } | BindingKind::StorageTexture { .. } => {
            matches!(resource, R::TextureView(_) | R::TextureViewArray(_))
        }
        BindingKind::Sampler(_) => matches!(resource, R::Sampler(_) | R::SamplerArray(_)),
    };
    if !matches {
        return invalid(format!(
            "binding {binding}: resource does not match the layout entry"
        ));
    }
    let is_array = matches!(
        resource,
        R::BufferArray(_) | R::TextureViewArray(_) | R::SamplerArray(_)
    );
    let slots = match entry.count {
        Some(n) => n.get() as u64,
        None if is_array => return invalid(format!("binding {binding} is not an array")),
        None => 1,
    };
    if first as u64 + resource.len() as u64 > slots {
        return invalid(format!(
            "binding {binding}: slots {first}..{} exceed its {slots} slots",
            first as u64 + resource.len() as u64
        ));
    }
    Ok(entry)
}

/// `check_binding` for `update_bind_group`, which only writes binding arrays.
pub(crate) fn check_write<'l>(
    layout: &'l [BindGroupLayoutEntry],
    write: &BindGroupWrite,
) -> Result<&'l BindGroupLayoutEntry> {
    let entry = check_binding(layout, write.binding, write.array_index, &write.resource)?;
    if entry.count.is_none() {
        return invalid(format!(
            "binding {} is not an array and cannot be updated",
            write.binding
        ));
    }
    Ok(entry)
}

/// The width and height of mip `mip` of a `width` x `height` texture.
pub(crate) fn mip_size(width: u32, height: u32, mip: u32) -> [u32; 2] {
    [width, height].map(|size| size.checked_shr(mip).unwrap_or(0).max(1))
}

/// The rule every backend checks before it records a list: each viewport and scissor is a
/// rectangle inside the attachments of its render pass (inside the smallest, when they differ),
/// and a viewport is not empty. `extent` gives the width and height of a view.
pub(crate) fn check_rects(
    list: &CommandList,
    extent: impl Fn(TextureViewHandle) -> Result<[u32; 2]>,
) -> Result<()> {
    let mut size = [u32::MAX; 2];
    for (i, command) in list.commands.iter().enumerate() {
        let (what, x, y, width, height) = match *command {
            Command::BeginRenderPass(ref desc) => {
                size = [u32::MAX; 2];
                let depth = desc.depth.iter().map(|d| d.view);
                for view in desc.color.iter().map(|c| c.view).chain(depth) {
                    let [w, h] = extent(view)?;
                    size = [size[0].min(w), size[1].min(h)];
                }
                continue;
            }
            Command::SetViewport {
                x,
                y,
                width,
                height,
            } => {
                if width == 0 || height == 0 {
                    return fail(i, &format!("a {width} x {height} viewport is empty"));
                }
                ("viewport", x, y, width, height)
            }
            Command::SetScissor {
                x,
                y,
                width,
                height,
            } => ("scissor", x, y, width, height),
            _ => continue,
        };
        let inside =
            |start: u32, len: u32, size: u32| start.checked_add(len).is_some_and(|end| end <= size);
        if !(inside(x, width, size[0]) && inside(y, height, size[1])) {
            return fail(
                i,
                &format!(
                    "a {width} x {height} {what} at ({x}, {y}) reaches outside the {} x {} attachment",
                    size[0], size[1]
                ),
            );
        }
    }
    Ok(())
}

impl CommandList {
    /// Checks pass structure, pipeline state and capability use. `Device::submit` runs this.
    pub fn validate(&self, caps: &Capabilities) -> Result<()> {
        let mut pass = Pass::None;
        let mut pipeline_set = false;
        for (i, command) in self.commands.iter().enumerate() {
            let needs = |p: Pass, what: &str| {
                if pass == p {
                    Ok(())
                } else {
                    fail(i, &format!("{what} needs {p:?} pass, found {pass:?}"))
                }
            };
            let timestamps = |t: &Option<PassTimestamps>| {
                if t.is_some() && caps.timestamps == Timestamps::None {
                    fail(i, "pass timestamps are not supported")
                } else {
                    Ok(())
                }
            };
            match command {
                Command::BeginRenderPass(desc) => {
                    needs(Pass::None, "begin render pass")?;
                    timestamps(&desc.timestamps)?;
                    (pass, pipeline_set) = (Pass::Render, false);
                }
                Command::BeginComputePass(desc) => {
                    needs(Pass::None, "begin compute pass")?;
                    timestamps(&desc.timestamps)?;
                    (pass, pipeline_set) = (Pass::Compute, false);
                }
                Command::EndRenderPass => {
                    needs(Pass::Render, "end render pass")?;
                    pass = Pass::None;
                }
                Command::EndComputePass => {
                    needs(Pass::Compute, "end compute pass")?;
                    pass = Pass::None;
                }
                Command::SetRenderPipeline(_) => {
                    needs(Pass::Render, "set render pipeline")?;
                    pipeline_set = true;
                }
                Command::SetComputePipeline(_) => {
                    needs(Pass::Compute, "set compute pipeline")?;
                    pipeline_set = true;
                }
                Command::SetBindGroup { index, .. } => {
                    if pass == Pass::None {
                        return fail(i, "set bind group outside a pass");
                    }
                    if *index >= caps.limits.max_bind_groups {
                        return fail(i, "bind group index exceeds max_bind_groups");
                    }
                }
                Command::SetVertexBuffer { .. } | Command::SetIndexBuffer { .. } => {
                    needs(Pass::Render, "set vertex/index buffer")?
                }
                Command::SetBlendConstant(_) => needs(Pass::Render, "set blend constant")?,
                Command::SetViewport { .. } | Command::SetScissor { .. } => {
                    needs(Pass::Render, "set viewport or scissor")?
                }
                Command::Draw { .. }
                | Command::DrawIndexed { .. }
                | Command::DrawIndirect { .. }
                | Command::DrawIndexedIndirect { .. } => {
                    needs(Pass::Render, "draw")?;
                    if !pipeline_set {
                        return fail(i, "draw without a render pipeline");
                    }
                }
                Command::DrawIndirectCount { .. } => {
                    needs(Pass::Render, "draw")?;
                    if !pipeline_set {
                        return fail(i, "draw without a render pipeline");
                    }
                    if !caps.draw_indirect_count {
                        return fail(i, "draw indirect count is not supported");
                    }
                }
                Command::Dispatch { .. } | Command::DispatchIndirect { .. } => {
                    needs(Pass::Compute, "dispatch")?;
                    if !pipeline_set {
                        return fail(i, "dispatch without a compute pipeline");
                    }
                }
                Command::CopyBufferToBuffer { .. }
                | Command::CopyBufferToTexture { .. }
                | Command::CopyTextureToBuffer { .. }
                | Command::ClearBuffer { .. }
                | Command::Barrier { .. }
                | Command::ResolveQuerySet { .. } => {
                    needs(Pass::None, "transfer, barrier or query resolve")?
                }
                Command::CopyTextureToTexture { src, dst } => {
                    needs(Pass::None, "transfer, barrier or query resolve")?;
                    if src.size != dst.size {
                        return fail(i, "texture copy regions differ in size");
                    }
                }
                Command::WriteTimestamp { .. } => {
                    needs(Pass::None, "write timestamp")?;
                    if caps.timestamps != Timestamps::Anywhere {
                        return fail(i, "timestamps between commands are not supported");
                    }
                }
            }
        }
        if pass != Pass::None {
            return fail(self.commands.len(), &format!("{pass:?} pass is not closed"));
        }
        Ok(())
    }
}
