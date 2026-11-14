//! Transient allocation, recording and submission.

use crate::*;

struct Pooled<D, H> {
    desc: D,
    handle: H,
    used: bool,
}

/// Transient buffers and textures kept across frames. A transient reuses a pooled object with an
/// identical descriptor that no other transient of the same frame took; objects a frame leaves
/// unused are destroyed at its end. No memory aliasing.
#[derive(Default)]
pub struct TransientPool {
    buffers: Vec<Pooled<BufferDesc, BufferHandle>>,
    textures: Vec<Pooled<TextureDesc, TextureHandle>>,
    /// (texture, dimension, range, view, used this frame); a handful per frame, so a linear
    /// search.
    views: Vec<(
        TextureHandle,
        ViewDimension,
        TextureRange,
        TextureViewHandle,
        bool,
    )>,
    /// The arrays of the last executed graph, for the next one.
    storage: Storage,
}

impl TransientPool {
    /// An empty graph that reuses the storage of the last graph this pool executed.
    pub fn graph<'a>(&mut self) -> RenderGraph<'a> {
        RenderGraph::with_storage(std::mem::take(&mut self.storage))
    }

    fn buffer(&mut self, device: &mut Device, desc: &BufferDesc) -> Result<BufferHandle> {
        if let Some(p) = self.buffers.iter_mut().find(|p| !p.used && p.desc == *desc) {
            p.used = true;
            return Ok(p.handle);
        }
        let handle = device.create_buffer(desc)?;
        self.buffers.push(Pooled {
            desc: *desc,
            handle,
            used: true,
        });
        Ok(handle)
    }

    fn texture(&mut self, device: &mut Device, desc: &TextureDesc) -> Result<TextureHandle> {
        if let Some(p) = self
            .textures
            .iter_mut()
            .find(|p| !p.used && p.desc == *desc)
        {
            p.used = true;
            return Ok(p.handle);
        }
        let handle = device.create_texture(desc)?;
        self.textures.push(Pooled {
            desc: *desc,
            handle,
            used: true,
        });
        Ok(handle)
    }

    fn view(
        &mut self,
        device: &mut Device,
        texture: TextureHandle,
        dimension: ViewDimension,
        range: TextureRange,
    ) -> Result<TextureViewHandle> {
        let key = (texture, dimension, range);
        if let Some(v) = self.views.iter_mut().find(|v| (v.0, v.1, v.2) == key) {
            v.4 = true;
            return Ok(v.3);
        }
        let view = device.create_texture_view(&TextureViewDesc {
            texture,
            dimension,
            range,
        })?;
        self.views.push((texture, dimension, range, view, true));
        Ok(view)
    }

    /// Destroys what this frame left unused. A view of a texture the pool does not own (an
    /// imported one) is kept while frames ask for it: one whose texture its owner destroyed is
    /// never asked for again (handles are not reused), so it goes at the end of the next frame.
    fn end_frame(&mut self, device: &mut Device) {
        // Destroy errors only mean the object is already gone, e.g. an imported texture.
        self.buffers.retain_mut(|p| {
            if !p.used {
                device.destroy(p.handle).ok();
            }
            std::mem::take(&mut p.used)
        });
        self.textures.retain_mut(|p| {
            if !p.used {
                device.destroy(p.handle).ok();
            }
            std::mem::take(&mut p.used)
        });
        let owned = &self.textures;
        self.views.retain_mut(|(texture, _, _, view, used)| {
            let keep = std::mem::take(used) || owned.iter().any(|p| p.handle == *texture);
            if !keep {
                device.destroy(*view).ok();
            }
            keep
        });
    }

    /// Destroys every pooled object, e.g. before dropping the device.
    pub fn clear(&mut self, device: &mut Device) {
        // The first call releases this frame's objects, the second destroys them.
        self.end_frame(device);
        self.end_frame(device);
    }
}

/// What a pass's recording function gets: the device, the command list, and the RHI handles of
/// the resources the pass declared.
pub struct PassContext<'r> {
    device: &'r mut Device,
    pool: &'r mut TransientPool,
    list: &'r mut CommandList,
    resources: &'r [Resource],
    handles: &'r [Option<Handle>],
    declared: &'r [Use],
    pass: Name,
    frame_objects: &'r mut Vec<AnyHandle>,
}

impl PassContext<'_> {
    fn handle(&self, res: usize) -> Handle {
        assert!(
            self.declared.iter().any(|u| u.res == res),
            "pass '{}' did not declare '{}'",
            self.pass,
            self.resources[res].name
        );
        self.handles[res].expect("declared resources of live passes are allocated")
    }

    /// Panics if the pass did not declare the buffer.
    pub fn buffer(&self, id: BufferId) -> BufferHandle {
        match self.handle(id.0) {
            Handle::Buffer(b) => b,
            Handle::Texture(_) => unreachable!("a BufferId names a buffer"),
        }
    }

    /// Panics if the pass did not declare the texture.
    pub fn texture(&self, id: TextureId) -> TextureHandle {
        match self.handle(id.0) {
            Handle::Texture(t) => t,
            Handle::Buffer(_) => unreachable!("a TextureId names a texture"),
        }
    }

    /// A view of a declared texture, cached by the graph.
    pub fn texture_view(
        &mut self,
        id: TextureId,
        dimension: ViewDimension,
        range: TextureRange,
    ) -> Result<TextureViewHandle> {
        let texture = self.texture(id);
        self.pool.view(self.device, texture, dimension, range)
    }

    /// A bind group destroyed after this frame's submit.
    pub fn bind_group(&mut self, desc: &BindGroupDesc) -> Result<BindGroupHandle> {
        let group = self.device.create_bind_group(desc)?;
        self.frame_objects.push(group.into());
        Ok(group)
    }

    pub fn push(&mut self, command: Command) -> &mut Self {
        self.list.push(command);
        self
    }

    pub fn device(&mut self) -> &mut Device {
        self.device
    }
}

impl CompiledGraph<'_> {
    /// Allocates transients, records every live pass with its barriers into one command list,
    /// submits it and returns it. The pool keeps the graph's storage for the next one.
    pub fn execute(mut self, device: &mut Device, pool: &mut TransientPool) -> Result<CommandList> {
        let mut frame_objects = vec![];
        let result = self.record(device, pool, &mut frame_objects);
        let result = result.and_then(|list| device.submit(&list).map(|()| list));
        for object in frame_objects {
            device.destroy(object).ok();
        }
        pool.end_frame(device);
        self.s.clear();
        pool.storage = self.s;
        result
    }

    fn record(
        &mut self,
        device: &mut Device,
        pool: &mut TransientPool,
        frame_objects: &mut Vec<AnyHandle>,
    ) -> Result<CommandList> {
        let s = &mut self.s;
        s.handles.clear();
        for (r, life) in s.resources.iter().zip(&s.lifetimes) {
            s.handles.push(match (&r.import, r.desc) {
                (Some(import), _) => Some(import.handle),
                (None, _) if life.is_none() => None,
                (None, Desc::Buffer(d)) => Some(Handle::Buffer(pool.buffer(device, &d)?)),
                (None, Desc::Texture(d)) => Some(Handle::Texture(pool.texture(device, &d)?)),
            });
        }

        let mut list = CommandList::new();
        for p in 0..s.passes.len() {
            let pass = s.passes[p].clone();
            if !pass.live {
                continue;
            }
            push_barriers(&mut list, &s.barriers[pass.barriers.clone()], &s.handles);
            let handles = &s.handles;
            let mut attach = |id: TextureId| {
                let Some(Handle::Texture(t)) = handles[id.0] else {
                    unreachable!("attachments are textures")
                };
                pool.view(device, t, ViewDimension::D2, FIRST)
            };
            match pass.kind {
                PassKind::Render => {
                    let mut desc = RenderPassDesc::default();
                    for &(id, load, store) in &s.colors[pass.color.clone()] {
                        desc.color.push(ColorAttachment {
                            view: attach(id)?,
                            load,
                            store,
                        });
                    }
                    if let Some((id, load, store)) = pass.depth {
                        desc.depth = Some(DepthAttachment {
                            view: attach(id)?,
                            load,
                            store,
                        });
                    }
                    list.push(Command::BeginRenderPass(desc));
                }
                PassKind::Compute => {
                    list.push(Command::BeginComputePass(ComputePassDesc::default()));
                }
                PassKind::Transfer => {}
            }
            if let Some(record) = pass.record {
                s.records.run(
                    record,
                    &mut PassContext {
                        device,
                        pool,
                        list: &mut list,
                        resources: &s.resources,
                        handles: &s.handles,
                        declared: &s.uses[pass.uses.clone()],
                        pass: pass.name,
                        frame_objects,
                    },
                )?;
            }
            match pass.kind {
                PassKind::Render => list.push(Command::EndRenderPass),
                PassKind::Compute => list.push(Command::EndComputePass),
                PassKind::Transfer => &mut list,
            };
        }
        push_barriers(&mut list, &s.barriers[s.final_barriers.clone()], &s.handles);
        Ok(list)
    }
}

fn push_barriers(list: &mut CommandList, barriers: &[Barrier], handles: &[Option<Handle>]) {
    if barriers.is_empty() {
        return;
    }
    let (mut buffers, mut textures) = (vec![], vec![]);
    for b in barriers {
        match handles[b.res] {
            Some(Handle::Buffer(buffer)) => buffers.push(BufferBarrier {
                buffer,
                before: b.before,
                after: b.after,
            }),
            Some(Handle::Texture(texture)) => textures.push(TextureBarrier {
                texture,
                range: b.range,
                before: b.before,
                after: b.after,
            }),
            None => unreachable!("barriers only name used resources"),
        }
    }
    list.push(Command::Barrier { buffers, textures });
}
