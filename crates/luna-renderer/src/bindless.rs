//! How passes bind resources. The portable path gives each pass a bind group of its own. The
//! bindless path puts resources into the global binding arrays of group 0 and gives each pass a
//! slot table (group 1, a dynamic offset into one uniform buffer) that tells its shader which
//! slots to read.
//!
//! On Vulkan group 0 is one bind group for the whole renderer: a resource takes a slot the first
//! time a pass binds it, written with `update_bind_group`, and keeps it while frames keep binding
//! it. A resource no frame bound (a resized target, a replaced buffer) gives its slot back; slots
//! given back are reused only after waiting for the GPU, so no frame in flight still reads them.
//! wgpu checks usage per bound group over every resource in it (a storage-written texture and a
//! sampled one conflict even in different slots), so there each pass gets a group 0 of the same
//! layout holding just its own resources, numbered from 0 in each array. Such a group is kept
//! while frames keep binding the same resources, so a settled frame creates none.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use luna_render_graph::PassContext;
use luna_rhi::*;

use crate::shaders::{self, PASS_SLOTS};

/// Bytes between the slot tables of two passes (the uniform offset alignment).
const PASS_STRIDE: u64 = 256;
/// Slot tables per frame.
const MAX_PASSES: u64 = 512;
/// Free slots to keep available before a frame; below it, given-back slots are recycled.
const RESERVE: u32 = 32;
/// The entry of `Layout::arrays` for a binding that is not in a global array (the view).
const NO_ARRAY: u8 = u8::MAX;

/// A pipeline's group 0 layout and, for the bindless variant, the global array each binding of
/// its portable form moved to.
#[derive(Clone, Copy)]
pub(crate) struct Layout {
    pub group: BindGroupLayoutHandle,
    pub arrays: [u8; PASS_SLOTS],
}

impl Layout {
    pub fn portable(group: BindGroupLayoutHandle) -> Self {
        Layout {
            group,
            arrays: [NO_ARRAY; PASS_SLOTS],
        }
    }

    pub fn bindless(group: BindGroupLayoutHandle, arrays: &[Option<u32>]) -> Self {
        let mut layout = Layout::portable(group);
        for (slot, array) in layout.arrays.iter_mut().zip(arrays) {
            *slot = array.map_or(NO_ARRAY, |a| a as u8);
        }
        layout
    }
}

/// How the passes of a frame bind their resources.
#[derive(Clone)]
pub(crate) enum Binder {
    Portable,
    Bindless(Arc<Mutex<Bindless>>),
}

impl Binder {
    /// Binds `resources`, given in the binding order of the portable shader, for the next draw
    /// or dispatch.
    pub fn bind(
        &self,
        ctx: &mut PassContext,
        layout: Layout,
        resources: &[BindingResource],
    ) -> Result<()> {
        for command in self.binding(ctx, layout, resources)? {
            ctx.push(command);
        }
        Ok(())
    }

    /// The commands `bind` pushes, for a pass that switches between pipelines and binds each one's
    /// resources again by pushing them again.
    pub fn binding(
        &self,
        ctx: &mut PassContext,
        layout: Layout,
        resources: &[BindingResource],
    ) -> Result<Vec<Command>> {
        match self {
            Binder::Portable => {
                let entries = resources
                    .iter()
                    .enumerate()
                    .map(|(i, resource)| BindGroupEntry {
                        binding: i as u32,
                        resource: resource.clone(),
                    })
                    .collect();
                let group = ctx.bind_group(&BindGroupDesc {
                    layout: layout.group,
                    entries,
                })?;
                Ok(vec![Command::SetBindGroup {
                    index: 0,
                    group,
                    dynamic_offsets: vec![],
                }])
            }
            Binder::Bindless(b) => b.lock().unwrap().bind(ctx, layout, resources),
        }
    }
}

/// Slots of one index space (buffers, or texture views) in the global arrays.
#[derive(Default)]
struct Slots {
    /// Handle → its slot, the arrays it was written to (a bit per binding) and the last frame
    /// that bound it.
    live: HashMap<AnyHandle, (u32, u64, u64)>,
    free: Vec<u32>,
    /// Given back while frames that read them may still run; free once the GPU is idle.
    given_back: Vec<u32>,
    next: u32,
    capacity: u32,
}

impl Slots {
    fn new(capacity: u32) -> Self {
        Slots {
            capacity,
            ..Slots::default()
        }
    }

    /// The handle's slot and its written-arrays mask, taking a free slot on first use.
    fn get(&mut self, handle: AnyHandle, frame: u64) -> Result<(u32, &mut u64)> {
        if !self.live.contains_key(&handle) {
            let slot = match self.free.pop() {
                Some(slot) => slot,
                None if self.next < self.capacity => {
                    self.next += 1;
                    self.next - 1
                }
                None => {
                    return Err(RhiError::Validation(format!(
                        "all {} bindless slots are in use",
                        self.capacity
                    )));
                }
            };
            self.live.insert(handle, (slot, 0, frame));
        }
        let entry = self.live.get_mut(&handle).unwrap();
        entry.2 = frame;
        Ok((entry.0, &mut entry.1))
    }

    /// Gives back the slots of handles `frame` did not bind.
    fn sweep(&mut self, frame: u64) {
        let given_back = &mut self.given_back;
        self.live.retain(|_, (slot, _, last)| {
            let keep = *last == frame;
            if !keep {
                given_back.push(*slot);
            }
            keep
        });
    }

    fn running_low(&self) -> bool {
        !self.given_back.is_empty()
            && self.free.len() as u32 + (self.capacity - self.next) < RESERVE
    }
}

/// Placeholders for the arrays a pass's own group 0 does not use (wgpu binds no empty arrays).
struct Placeholders {
    read: BufferHandle,
    read_write: BufferHandle,
    sampled: TextureViewHandle,
    /// A sampled array: one layer, because a partially bound array is legal and nothing reads a
    /// placeholder. Its own view because a `D2` one cannot bind where a `D2Array` is declared.
    sampled_array: TextureViewHandle,
    uint: TextureViewHandle,
    depth: TextureViewHandle,
    storage: Vec<(TextureFormat, ViewDimension, TextureViewHandle)>,
}

impl Placeholders {
    fn new(device: &mut Device, layout: &[BindGroupLayoutEntry]) -> Result<Self> {
        let mut buffer = || {
            device.create_buffer(&BufferDesc {
                size: 512,
                usage: BufferUsage::STORAGE,
            })
        };
        let (read, read_write) = (buffer()?, buffer()?);
        let mut view = |format, usage, dimension| -> Result<TextureViewHandle> {
            // A storage array and a storage image of one format are two global arrays, so each
            // needs its own placeholder: an array one needs a layer to be an array at all, which is
            // enough because a partially bound array is legal and nothing reads a placeholder.
            let desc = match dimension {
                ViewDimension::D2Array => TextureDesc {
                    depth_or_layers: 1,
                    ..TextureDesc::d2(format, 1, 1, usage)
                },
                _ => TextureDesc::d2(format, 1, 1, usage),
            };
            let texture = device.create_texture(&desc)?;
            device.create_texture_view(&TextureViewDesc {
                texture,
                dimension,
                range: TextureRange::ALL,
            })
        };
        let sampled = view(
            TextureFormat::Rgba8Unorm,
            TextureUsage::SAMPLED,
            ViewDimension::D2,
        )?;
        let sampled_array = view(
            TextureFormat::Rgba8Unorm,
            TextureUsage::SAMPLED,
            ViewDimension::D2Array,
        )?;
        let uint = view(
            TextureFormat::R32Uint,
            TextureUsage::SAMPLED,
            ViewDimension::D2,
        )?;
        let depth = view(
            TextureFormat::Depth32Float,
            TextureUsage::SAMPLED | TextureUsage::RENDER_TARGET,
            ViewDimension::D2,
        )?;
        let mut storage = vec![];
        for e in layout {
            if let BindingKind::StorageTexture {
                format, dimension, ..
            } = e.kind
            {
                storage.push((
                    format,
                    dimension,
                    view(format, TextureUsage::STORAGE, dimension)?,
                ));
            }
        }
        Ok(Placeholders {
            read,
            read_write,
            sampled,
            sampled_array,
            uint,
            depth,
            storage,
        })
    }

    fn for_kind(&self, kind: BindingKind) -> BindingResource {
        let buffer = |b| BindingResource::BufferArray(vec![BufferBinding::whole(b)]);
        let view = |v| BindingResource::TextureViewArray(vec![v]);
        match kind {
            BindingKind::StorageBuffer {
                read_only: true, ..
            } => buffer(self.read),
            BindingKind::StorageBuffer { .. } | BindingKind::UniformBuffer { .. } => {
                buffer(self.read_write)
            }
            BindingKind::SampledTexture {
                sample_type,
                dimension,
            } => match (sample_type, dimension) {
                (_, ViewDimension::D2Array) => view(self.sampled_array),
                (SampleType::Uint | SampleType::Sint, _) => view(self.uint),
                (SampleType::Depth, _) => view(self.depth),
                _ => view(self.sampled),
            },
            BindingKind::StorageTexture {
                format, dimension, ..
            } => view(
                self.storage
                    .iter()
                    .find(|s| s.0 == format && s.1 == dimension)
                    .expect("a placeholder per storage format and dimension")
                    .2,
            ),
            BindingKind::Sampler(_) => unreachable!("the sampler array is always filled"),
        }
    }
}

/// The bindless path's layouts and per-frame state.
pub(crate) struct Bindless {
    /// Group 0: the global arrays.
    pub layout: BindGroupLayoutHandle,
    /// Groups 0 and 1, shared by every bindless pipeline.
    pub pipeline_layout: PipelineLayoutHandle,
    entries: Vec<BindGroupLayoutEntry>,
    /// The one group 0 of every frame (Vulkan); `None` builds one per pass (wgpu).
    global: Option<BindGroupHandle>,
    /// wgpu: each pass's group 0 by its entries, with the last frame that bound it.
    pass_groups_0: HashMap<Vec<BindGroupEntry>, (BindGroupHandle, u64)>,
    placeholders: Option<Placeholders>,
    /// The slot tables, `PASS_STRIDE` apart.
    tables: BufferHandle,
    /// Group 1 per view uniform buffer: the view and a slot table, at a dynamic offset into
    /// `tables`; with the last frame that bound it. The first is the main view's.
    pass_groups: Vec<(BufferHandle, BindGroupHandle, u64)>,
    pass_layout: BindGroupLayoutHandle,
    /// What each slot table holds; a table is written only when it changes.
    written: Vec<[u32; PASS_SLOTS]>,
    passes: u64,
    frame: u64,
    buffers: Slots,
    textures: Slots,
    materials: Vec<TextureViewHandle>,
    sampler: SamplerHandle,
}

impl Bindless {
    /// `view` is the view uniform buffer; `sampler` samples material textures.
    pub fn new(device: &mut Device, view: BufferHandle, sampler: SamplerHandle) -> Result<Self> {
        let entries = shaders::bindless_layout();
        let layout = device.create_bind_group_layout(&entries)?;
        let uniform = |binding, dynamic_offset| BindGroupLayoutEntry {
            binding,
            visibility: ShaderStages::VERTEX | ShaderStages::FRAGMENT | ShaderStages::COMPUTE,
            kind: BindingKind::UniformBuffer { dynamic_offset },
            count: None,
        };
        let pass_layout =
            device.create_bind_group_layout(&[uniform(0, false), uniform(1, true)])?;
        let pipeline_layout = device.create_pipeline_layout(&[layout, pass_layout])?;
        let tables = device.create_buffer(&BufferDesc {
            size: PASS_STRIDE * MAX_PASSES,
            usage: BufferUsage::UNIFORM | BufferUsage::COPY_DST,
        })?;
        let pass_group = pass_group(device, pass_layout, view, tables)?;
        let (global, placeholders) = if device.capabilities().backend == BackendKind::Vulkan {
            let entries = entries
                .iter()
                .map(|e| BindGroupEntry {
                    binding: e.binding,
                    resource: match e.kind {
                        BindingKind::Sampler(_) => BindingResource::SamplerArray(vec![sampler]),
                        BindingKind::StorageBuffer { .. } => BindingResource::BufferArray(vec![]),
                        _ => BindingResource::TextureViewArray(vec![]),
                    },
                })
                .collect();
            let group = device.create_bind_group(&BindGroupDesc { layout, entries })?;
            (Some(group), None)
        } else {
            (None, Some(Placeholders::new(device, &entries)?))
        };
        Ok(Bindless {
            layout,
            pipeline_layout,
            entries,
            global,
            pass_groups_0: HashMap::new(),
            placeholders,
            tables,
            pass_groups: vec![(view, pass_group, 0)],
            pass_layout,
            written: vec![],
            passes: 0,
            frame: 0,
            buffers: Slots::new(shaders::BUFFER_SLOTS),
            textures: Slots::new(shaders::TEXTURE_SLOTS),
            materials: vec![],
            sampler,
        })
    }

    /// Puts material texture `view` at slot `index` of the material array, its texture index.
    pub fn set_material_texture(
        &mut self,
        device: &mut Device,
        index: u32,
        view: TextureViewHandle,
    ) -> Result<()> {
        if index >= shaders::MATERIAL_SLOTS {
            return Err(RhiError::Validation(format!(
                "more than {} material textures",
                shaders::MATERIAL_SLOTS
            )));
        }
        if let Some(global) = self.global {
            device.update_bind_group(
                global,
                &[BindGroupWrite {
                    binding: shaders::material_binding(),
                    array_index: index,
                    resource: BindingResource::TextureView(view),
                }],
            )?;
        }
        if let Some(p) = &self.placeholders {
            // wgpu builds each pass's group from this list. An index below this one may have no
            // view yet (a render target's copy is made later in the frame): a placeholder.
            let i = index as usize;
            if self.materials.len() <= i {
                self.materials.resize(i + 1, p.sampled);
            }
            self.materials[i] = view;
        }
        Ok(())
    }

    /// Takes `view` out of the material array at `index`, before it is destroyed. An index
    /// that already holds another view keeps it.
    pub fn clear_material_texture(&mut self, index: u32, view: TextureViewHandle) {
        // wgpu builds each pass's group from this list, so the index holds a placeholder until
        // it is reused. Vulkan's one group keeps the dead entry: its arrays are partially bound
        // and no material row points at the index.
        if let (Some(p), Some(slot)) = (&self.placeholders, self.materials.get_mut(index as usize))
            && *slot == view
        {
            *slot = p.sampled;
        }
    }

    /// Starts a frame's slot tables; recycles given-back slots when few are left, after waiting
    /// for the frames that may read them.
    pub fn begin_frame(&mut self, device: &mut Device) -> Result<()> {
        self.frame += 1;
        self.passes = 0;
        if self.buffers.running_low() || self.textures.running_low() {
            device.wait_idle()?;
            for slots in [&mut self.buffers, &mut self.textures] {
                let given_back = std::mem::take(&mut slots.given_back);
                slots.free.extend(given_back);
            }
        }
        Ok(())
    }

    /// Gives back the slots of resources this frame did not bind, and drops the pass groups of
    /// views it did not render (the main view's stays) and the groups 0 no pass of it bound.
    pub fn end_frame(&mut self, device: &mut Device) {
        self.buffers.sweep(self.frame);
        self.textures.sweep(self.frame);
        let frame = self.frame;
        self.pass_groups_0.retain(|_, &mut (group, last)| {
            let keep = last == frame;
            if !keep {
                // Destroying an object frames in flight use is deferred by the device.
                device.destroy(group).ok();
            }
            keep
        });
        let mut i = 0;
        self.pass_groups.retain(|&(_, group, last)| {
            i += 1;
            let keep = i == 1 || last == frame;
            if !keep {
                // Destroying an object frames in flight use is deferred by the device.
                device.destroy(group).ok();
            }
            keep
        });
    }

    /// The pass group of the view whose uniform buffer is `view`, made on first use.
    fn pass_group(&mut self, device: &mut Device, view: BufferHandle) -> Result<BindGroupHandle> {
        let frame = self.frame;
        if let Some(g) = self.pass_groups.iter_mut().find(|g| g.0 == view) {
            g.2 = frame;
            return Ok(g.1);
        }
        let group = pass_group(device, self.pass_layout, view, self.tables)?;
        self.pass_groups.push((view, group, frame));
        Ok(group)
    }

    fn bind(
        &mut self,
        ctx: &mut PassContext,
        layout: Layout,
        resources: &[BindingResource],
    ) -> Result<Vec<Command>> {
        if self.passes == MAX_PASSES {
            return Err(RhiError::Validation(format!(
                "more than {MAX_PASSES} passes in a frame"
            )));
        }
        let mut table = [0u32; PASS_SLOTS];
        let group = match self.global {
            Some(global) => {
                for (i, resource) in resources.iter().enumerate() {
                    let array = layout.arrays[i];
                    if array == NO_ARRAY {
                        continue;
                    }
                    let (slots, handle) = match resource {
                        BindingResource::Buffer { buffer, .. } => {
                            (&mut self.buffers, (*buffer).into())
                        }
                        BindingResource::TextureView(view) => (&mut self.textures, (*view).into()),
                        _ => return Err(RhiError::Unsupported("arrays as pass resources")),
                    };
                    let (slot, written) = slots.get(handle, self.frame)?;
                    if *written & (1 << array) == 0 {
                        ctx.device().update_bind_group(
                            global,
                            &[BindGroupWrite {
                                binding: array as u32,
                                array_index: slot,
                                resource: resource.clone(),
                            }],
                        )?;
                        *written |= 1 << array;
                    }
                    table[i] = slot;
                }
                global
            }
            None => self.pass_group_0(ctx, layout, resources, &mut table)?,
        };
        // The view is the one binding outside the global arrays; passes without one use the
        // main view's group.
        let view = resources
            .iter()
            .zip(layout.arrays)
            .find_map(|(r, array)| match r {
                &BindingResource::Buffer { buffer, .. } if array == NO_ARRAY => Some(buffer),
                _ => None,
            })
            .unwrap_or(self.pass_groups[0].0);
        let pass_group = self.pass_group(ctx.device(), view)?;
        let n = self.passes as usize;
        let offset = self.passes * PASS_STRIDE;
        self.passes += 1;
        if self.written.get(n) != Some(&table) {
            ctx.device()
                .write_buffer(self.tables, offset, bytemuck::cast_slice(&table))?;
            match self.written.get_mut(n) {
                Some(w) => *w = table,
                None => self.written.push(table),
            }
        }
        Ok(vec![
            Command::SetBindGroup {
                index: 0,
                group,
                dynamic_offsets: vec![],
            },
            Command::SetBindGroup {
                index: 1,
                group: pass_group,
                dynamic_offsets: vec![offset as u32],
            },
        ])
    }

    /// A group 0 holding only this pass's resources (and the material textures), each array
    /// numbered from 0; the one an earlier frame made when that holds the same.
    fn pass_group_0(
        &mut self,
        ctx: &mut PassContext,
        layout: Layout,
        resources: &[BindingResource],
        table: &mut [u32; PASS_SLOTS],
    ) -> Result<BindGroupHandle> {
        let mut arrays: Vec<Vec<BindingResource>> = vec![vec![]; self.entries.len()];
        for (i, resource) in resources.iter().enumerate() {
            let array = layout.arrays[i];
            if array != NO_ARRAY {
                table[i] = arrays[array as usize].len() as u32;
                arrays[array as usize].push(resource.clone());
            }
        }
        let placeholders = self.placeholders.as_ref().unwrap();
        let material = shaders::material_binding() as usize;
        let entries = self
            .entries
            .iter()
            .zip(arrays)
            .enumerate()
            .map(|(binding, (entry, list))| {
                let resource = if binding == material && !self.materials.is_empty() {
                    BindingResource::TextureViewArray(self.materials.clone())
                } else if binding == material + 1 {
                    BindingResource::SamplerArray(vec![self.sampler])
                } else if list.is_empty() {
                    placeholders.for_kind(entry.kind)
                } else if matches!(entry.kind, BindingKind::StorageBuffer { .. }) {
                    let buffers = list.iter().map(|r| match r {
                        &BindingResource::Buffer {
                            buffer,
                            offset,
                            size,
                        } => BufferBinding {
                            buffer,
                            offset,
                            size,
                        },
                        _ => unreachable!("a buffer array holds buffers"),
                    });
                    BindingResource::BufferArray(buffers.collect())
                } else {
                    let views = list.iter().map(|r| match r {
                        &BindingResource::TextureView(v) => v,
                        _ => unreachable!("a texture array holds views"),
                    });
                    BindingResource::TextureViewArray(views.collect())
                };
                BindGroupEntry {
                    binding: binding as u32,
                    resource,
                }
            })
            .collect::<Vec<_>>();
        let frame = self.frame;
        if let Some((group, last)) = self.pass_groups_0.get_mut(&entries) {
            *last = frame;
            return Ok(*group);
        }
        let group = ctx.device().create_bind_group(&BindGroupDesc {
            layout: self.layout,
            entries: entries.clone(),
        })?;
        self.pass_groups_0.insert(entries, (group, frame));
        Ok(group)
    }
}

/// Group 1 of the bindless layout: view uniform `view` and a slot table of `tables`.
fn pass_group(
    device: &mut Device,
    layout: BindGroupLayoutHandle,
    view: BufferHandle,
    tables: BufferHandle,
) -> Result<BindGroupHandle> {
    device.create_bind_group(&BindGroupDesc {
        layout,
        entries: vec![
            BindGroupEntry {
                binding: 0,
                resource: BindingResource::whole(view),
            },
            BindGroupEntry {
                binding: 1,
                resource: BindingResource::Buffer {
                    buffer: tables,
                    offset: 0,
                    size: Some(4 * PASS_SLOTS as u64),
                },
            },
        ],
    })
}
