//! Render slots: GPU buffers, textures, readbacks and passes any module describes as entities.
//! The renderer creates their GPU objects, uploads their blobs when they change, compiles each
//! pass's WGSL once per shader version and records the pass at its slot of the frame. RHI
//! handles never leave the renderer.

use std::collections::{HashMap, HashSet, VecDeque};

use luna_ecs::{
    BlobId, ChangeFeed, ChangeLogKey, Entity, Poll, QueryState, Registry, Symbol, component,
};
use luna_platform::log;
use luna_render_graph::{Access, BufferId, Name, PassKind, RenderGraph, TextureId};
use luna_rhi::*;

use crate::bindless::{Binder, Layout};
use crate::gpu::OUTPUT_FORMAT;

/// Optional blob of a [`GpuBuffer`]: bytes uploaded from offset 0 whenever the blob is set.
pub const DATA_BLOB: &str = "luna-renderer::data";
/// Blob of a [`RenderPass`]'s shader entity: the pass's WGSL source.
pub const WGSL_BLOB: &str = "luna-renderer::wgsl";
/// Blob of a [`RenderPass`]: what each binding of the shader's group 0 binds, one little-endian
/// `u64` per binding number (see [`Binding`]).
pub const BINDINGS_BLOB: &str = "luna-renderer::bindings";
/// Blob the renderer sets on a [`GpuReadback`]: the bytes of a recent frame.
pub const READBACK_BLOB: &str = "luna-renderer::readback";
/// Blob the renderer sets on a [`RenderPass`] that is not recorded: why, as UTF-8. Emptied when
/// the pass records again.
pub const ERROR_BLOB: &str = "luna-renderer::error";

component! {
    /// A GPU buffer of `size` bytes that passes bind as `usage`: [`GpuBuffer::STORAGE`],
    /// [`GpuBuffer::UNIFORM`] and [`GpuBuffer::INDIRECT`] (dispatch or draw arguments), or-ed.
    /// Starts zeroed; its optional [`DATA_BLOB`] is uploaded from offset 0 whenever it is set
    /// (bytes past `size` are dropped). Changing `size` or `usage` makes a new, zeroed buffer.
    pub struct GpuBuffer {
        pub size: u32,
        pub usage: u32,
    }
}

impl GpuBuffer {
    pub const STORAGE: u32 = 1;
    pub const UNIFORM: u32 = 2;
    pub const INDIRECT: u32 = 4;
}

component! {
    /// A `width` x `height` GPU texture of `format` ([`GpuTexture::RGBA8`], ...) that passes use
    /// as `usage`: [`GpuTexture::SAMPLED`], [`GpuTexture::STORAGE`] and
    /// [`GpuTexture::RENDER_TARGET`], or-ed. Its optional `luna-renderer::pixels` blob (texels
    /// rows top to bottom, exactly `width * height` of them) is uploaded whenever it is set.
    pub struct GpuTexture {
        pub width: u32,
        pub height: u32,
        pub format: u32,
        pub usage: u32,
    }
}

impl GpuTexture {
    /// `rgba8unorm`; sampled as `texture_2d<f32>`.
    pub const RGBA8: u32 = 0;
    /// `rgba16float`; sampled as `texture_2d<f32>`.
    pub const RGBA16F: u32 = 1;
    /// `r32float`; written and read as a storage texture, not sampled.
    pub const R32F: u32 = 2;
    /// `r32uint`; sampled as `texture_2d<u32>`.
    pub const R32U: u32 = 3;
    /// `depth32float`; sampled as `texture_depth_2d`, which is what a copy of the frame's own
    /// depth is, since a pass may not sample the depth it attaches.
    pub const DEPTH32: u32 = 4;
    pub const SAMPLED: u32 = 1;
    pub const STORAGE: u32 = 2;
    pub const RENDER_TARGET: u32 = 4;
}

component! {
    /// Copies `size` bytes (a multiple of 4) from byte `offset` of [`GpuBuffer`] entity `source`
    /// back every frame, after the frame's passes ran. Each copy lands in this entity's
    /// [`READBACK_BLOB`] some frames later; the newest that arrived replaces the blob.
    pub struct GpuReadback {
        pub source: Option<Entity>,
        pub offset: u32,
        pub size: u32,
    }
}

component! {
    /// GPU work recorded every frame at slot `slot` (the symbol of a [`Slot`] name), in `order`
    /// among the slot's passes (then by entity). `shader` names an entity whose [`WGSL_BLOB`]
    /// holds the WGSL; the pass's [`BINDINGS_BLOB`] says what its group 0 bindings bind.
    ///
    /// `kind` is [`RenderPass::COMPUTE`] (entry `main`, dispatching `groups` workgroups, or the
    /// arguments at `args_offset` of [`GpuBuffer`] `args` when set), [`RenderPass::FULLSCREEN`]
    /// (entry `fs_main` drawn over every pixel of the target) or [`RenderPass::INDIRECT_DRAW`]
    /// (entries `vs_main` and `fs_main`, one indirect draw with the arguments at `args_offset`
    /// of `args`). Draws go into [`GpuTexture`] `target`, or without one into the slot's frame
    /// image ([`Slot::target`]). A pass that samples the frame image it draws into sees the image
    /// as it was before the pass.
    pub struct RenderPass {
        pub shader: Option<Entity>,
        pub args: Option<Entity>,
        pub target: Option<Entity>,
        pub slot: u32,
        pub kind: u32,
        pub order: i32,
        pub groups: [u32; 3],
        pub args_offset: u32,
    }
}

impl RenderPass {
    pub const COMPUTE: u32 = 0;
    pub const FULLSCREEN: u32 = 1;
    pub const INDIRECT_DRAW: u32 = 2;
}

impl Default for RenderPass {
    fn default() -> Self {
        RenderPass {
            shader: None,
            args: None,
            target: None,
            slot: 0,
            kind: RenderPass::COMPUTE,
            order: 0,
            groups: [1, 1, 1],
            args_offset: 0,
        }
    }
}

/// The named points of the frame passes run at.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Slot {
    /// Compute before culling (simulation: hair, particles).
    Simulate,
    /// After the G-buffer is written (decals, extra G-buffer writes).
    AfterGbuffer,
    /// Right after lighting, into the HDR image.
    AfterLighting,
    /// Just before tonemapping, into the HDR image.
    PostProcess,
    /// After tonemapping and debug lines, into the output image: at the size the frame is drawn
    /// at, or at the target's in a frame the temporal resolve scaled up, where the other frame
    /// images stay the frame's size.
    Overlay,
    /// After the UI, into the output image.
    Ui,
}

impl Slot {
    pub const ALL: [Slot; 6] = [
        Slot::Simulate,
        Slot::AfterGbuffer,
        Slot::AfterLighting,
        Slot::PostProcess,
        Slot::Overlay,
        Slot::Ui,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Slot::Simulate => "simulate",
            Slot::AfterGbuffer => "after_gbuffer",
            Slot::AfterLighting => "after_lighting",
            Slot::PostProcess => "post_process",
            Slot::Overlay => "overlay",
            Slot::Ui => "ui",
        }
    }

    /// The start of the names of this slot's passes, which end in the pass entity's bits.
    fn prefix(self) -> &'static str {
        match self {
            Slot::Simulate => "simulate.",
            Slot::AfterGbuffer => "after_gbuffer.",
            Slot::AfterLighting => "after_lighting.",
            Slot::PostProcess => "post_process.",
            Slot::Overlay => "overlay.",
            Slot::Ui => "ui.",
        }
    }

    pub fn from_name(name: &str) -> Option<Slot> {
        Slot::ALL.into_iter().find(|s| s.name() == name)
    }

    /// The symbol [`RenderPass::slot`] holds for this slot.
    pub fn symbol(self, registry: &mut Registry) -> u32 {
        registry.intern(self.name()).0
    }

    /// The frame image draws without a `target` go into.
    pub fn target(self) -> Option<FrameTarget> {
        match self {
            Slot::Simulate | Slot::AfterGbuffer => None,
            Slot::AfterLighting | Slot::PostProcess => Some(FrameTarget::Hdr),
            Slot::Overlay | Slot::Ui => Some(FrameTarget::Output),
        }
    }

    /// Whether the frame image exists by the time this slot runs.
    fn has(self, t: FrameTarget) -> bool {
        match t {
            FrameTarget::Hdr => self >= Slot::AfterLighting,
            FrameTarget::Output => self >= Slot::Overlay,
            _ => self >= Slot::AfterGbuffer,
        }
    }
}

/// The frame's own images, which passes sample (and draw into, see [`Slot::target`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum FrameTarget {
    /// Reverse-Z depth, `texture_depth_2d`.
    Depth = 0,
    /// Albedo and metalness, `rgba8unorm`.
    AlbedoMetal = 1,
    /// World normal and roughness (1 for an unlit surface), `rgba16float`.
    NormalRough = 2,
    /// Emitted radiance in rgb, and in alpha how the surface is shaded (0 lit, 1 unlit, 2
    /// transmitting), `rgba16float`.
    Emissive = 3,
    /// Lit linear HDR color, `rgba16float`.
    Hdr = 4,
    /// The tonemapped image, sRGB-encoded values in `rgba8unorm`.
    Output = 5,
}

impl FrameTarget {
    pub const ALL: [FrameTarget; 6] = [
        FrameTarget::Depth,
        FrameTarget::AlbedoMetal,
        FrameTarget::NormalRough,
        FrameTarget::Emissive,
        FrameTarget::Hdr,
        FrameTarget::Output,
    ];

    pub fn name(self) -> &'static str {
        match self {
            FrameTarget::Depth => "depth",
            FrameTarget::AlbedoMetal => "albedo_metal",
            FrameTarget::NormalRough => "normal_rough",
            FrameTarget::Emissive => "emissive",
            FrameTarget::Hdr => "hdr",
            FrameTarget::Output => "output",
        }
    }

    fn format(self) -> TextureFormat {
        match self {
            FrameTarget::Depth => TextureFormat::Depth32Float,
            FrameTarget::AlbedoMetal => TextureFormat::Rgba8Unorm,
            FrameTarget::Output => OUTPUT_FORMAT,
            _ => TextureFormat::Rgba16Float,
        }
    }
}

/// Marks a [`BINDINGS_BLOB`] entry as a [`FrameTarget`] (its value in the low bits) rather than
/// an entity; entity bits never reach it.
pub const FRAME_TARGET: u64 = 1 << 63;

/// What one shader binding binds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Binding {
    /// A [`GpuBuffer`] or [`GpuTexture`] entity.
    Resource(Entity),
    /// One of the frame's images.
    Target(FrameTarget),
    /// Nothing: samplers are the renderer's (linear filtering, clamped).
    Sampler,
}

impl Binding {
    pub fn to_bits(self) -> u64 {
        match self {
            Binding::Resource(e) => e.to_bits(),
            Binding::Target(t) => FRAME_TARGET | t as u64,
            Binding::Sampler => 0,
        }
    }

    pub fn from_bits(bits: u64) -> Option<Binding> {
        if bits == 0 {
            return Some(Binding::Sampler);
        }
        if bits & FRAME_TARGET != 0 {
            let t = FrameTarget::ALL.get((bits & !FRAME_TARGET) as usize)?;
            return Some(Binding::Target(*t));
        }
        Entity::from_bits(bits).map(Binding::Resource)
    }
}

/// Spawns an entity holding `wgsl` as its [`WGSL_BLOB`], for [`RenderPass::shader`].
pub fn spawn_shader(registry: &mut Registry, wgsl: &str) -> Entity {
    let blob = registry.register_blob(WGSL_BLOB);
    let e = registry.spawn_empty();
    registry.set_blob(e, blob, wgsl.as_bytes());
    e
}

/// Sets `pass`'s [`BINDINGS_BLOB`]: `bindings[i]` for binding `i`.
pub fn set_pass_bindings(registry: &mut Registry, pass: Entity, bindings: &[Binding]) {
    let blob = registry.register_blob(BINDINGS_BLOB);
    let bytes: Vec<u8> = bindings
        .iter()
        .flat_map(|b| b.to_bits().to_le_bytes())
        .collect();
    registry.set_blob(pass, blob, bytes);
}

/// The state GPU data rests in between frames.
const REST: ResourceState = ResourceState::ShaderRead(ShaderStages::all());

fn texture_format(code: u32) -> Option<TextureFormat> {
    Some(match code {
        GpuTexture::RGBA8 => TextureFormat::Rgba8Unorm,
        GpuTexture::RGBA16F => TextureFormat::Rgba16Float,
        GpuTexture::R32F => TextureFormat::R32Float,
        GpuTexture::R32U => TextureFormat::R32Uint,
        GpuTexture::DEPTH32 => TextureFormat::Depth32Float,
        _ => return None,
    })
}

#[derive(Clone, Copy)]
struct Buffer {
    handle: BufferHandle,
    desc: BufferDesc,
    usage: u32,
    /// For a buffer whose contents are kept for a frame: the buffer it takes turns with, which
    /// holds them as they were before the last frame that wrote them.
    spare: Option<BufferHandle>,
}

#[derive(Clone, Copy)]
struct Texture {
    handle: TextureHandle,
    desc: TextureDesc,
    usage: u32,
    /// The state the next frame finds it in.
    state: ResourceState,
}

#[derive(Clone, Copy)]
enum Pipe {
    Compute(ComputePipelineHandle),
    Render(RenderPipelineHandle),
}

/// A compiled pass shader: its pipeline, group 0 layout and what each binding number expects.
struct Program {
    shader: ShaderHandle,
    pipeline_layout: PipelineLayoutHandle,
    layout: BindGroupLayoutHandle,
    pipe: Pipe,
    /// By binding number, with the smallest buffer size the shader needs.
    bindings: Vec<(BindingKind, u64)>,
}

/// A resource one frame's pass touches.
#[derive(Clone, Copy, PartialEq)]
enum Res {
    Buffer(BufferHandle, BufferDesc),
    Texture(TextureHandle, TextureDesc, ResourceState),
    Frame(FrameTarget),
}

#[derive(Clone, Copy)]
enum Bound {
    Res(Res, Access),
    Sampler(SamplerHandle),
}

#[derive(Clone, Copy)]
enum Work {
    Groups([u32; 3]),
    DispatchIndirect(Res, u64),
    Fullscreen,
    DrawIndirect(Res, u64),
}

/// One pass as one frame records it.
#[derive(Clone)]
struct FramePass {
    name: Name,
    slot: Slot,
    pipe: Pipe,
    layout: BindGroupLayoutHandle,
    bindings: Vec<Bound>,
    work: Work,
    target: Option<Res>,
}

impl FramePass {
    /// Whether the pass writes buffer `h`: it binds it writable and has groups to dispatch.
    fn writes(&self, h: BufferHandle) -> bool {
        let idle = matches!(self.work, Work::Groups(g) if g.contains(&0));
        !idle
            && (self.bindings.iter()).any(|b| {
                matches!(b, Bound::Res(Res::Buffer(x, _), Access::StorageWrite(_)) if *x == h)
            })
    }

    /// Binds buffer `to` wherever the pass binds `from`.
    fn rebind(&mut self, from: BufferHandle, to: BufferHandle) {
        let swap = |r: &mut Res| {
            if let Res::Buffer(h, _) = r
                && *h == from
            {
                *h = to;
            }
        };
        for b in &mut self.bindings {
            if let Bound::Res(r, _) = b {
                swap(r);
            }
        }
        if let Work::DispatchIndirect(r, _) | Work::DrawIndirect(r, _) = &mut self.work {
            swap(r);
        }
    }
}

/// The passes of one frame, sorted by slot and order; describes the graph of `describe_frame`.
#[derive(Clone, Default)]
pub(crate) struct SlotFrame {
    passes: Vec<FramePass>,
    /// The textures the frame's passes use.
    textures: Vec<TextureHandle>,
    /// Kept buffers the frame's passes write: the one they write, and the one holding the
    /// contents as the frame before left them.
    kept: Vec<(BufferHandle, BufferHandle)>,
}

/// The renderer's GPU objects for render-slot entities, and its compiled pass shaders.
pub(crate) struct Slots {
    buffers: HashMap<Entity, Buffer>,
    textures: HashMap<Entity, Texture>,
    /// By shader entity, pass kind and target format; `Err` for shaders that do not compile.
    programs: HashMap<(Entity, u32, Option<TextureFormat>), Result<Program, String>>,
    buffer_logs: ChangeFeed,
    texture_logs: ChangeFeed,
    shader_logs: ChangeFeed,
    passes: Option<QueryState<(Entity, &'static RenderPass)>>,
    readback_query: Option<QueryState<(Entity, &'static GpuReadback)>>,
    /// Copies on their way back, oldest first, by readback entity.
    readbacks: HashMap<Entity, VecDeque<PendingRead>>,
    /// The error each pass last reported in its blob.
    errors: HashMap<Entity, String>,
    sampler: SamplerHandle,
    /// Pass shaders compiled during the last frame.
    pub compiled: u32,
}

/// Blob ids the renderer reads and writes for slot entities.
#[derive(Clone, Copy)]
struct Blobs {
    data: BlobId,
    pixels: BlobId,
    wgsl: BlobId,
    bindings: BlobId,
    readback: BlobId,
    error: BlobId,
}

impl Blobs {
    fn new(registry: &mut Registry) -> Self {
        Blobs {
            data: registry.register_blob(DATA_BLOB),
            pixels: registry.register_blob(crate::PIXELS_BLOB),
            wgsl: registry.register_blob(WGSL_BLOB),
            bindings: registry.register_blob(BINDINGS_BLOB),
            readback: registry.register_blob(READBACK_BLOB),
            error: registry.register_blob(ERROR_BLOB),
        }
    }
}

impl Slots {
    pub fn new(device: &mut Device) -> Result<Self> {
        let sampler = device.create_sampler(&SamplerDesc {
            mag_filter: Filter::Linear,
            min_filter: Filter::Linear,
            mip_filter: Filter::Linear,
            address_mode: AddressMode::ClampToEdge,
            compare: None,
        })?;
        Ok(Slots {
            buffers: HashMap::new(),
            textures: HashMap::new(),
            programs: HashMap::new(),
            buffer_logs: ChangeFeed::default(),
            texture_logs: ChangeFeed::default(),
            shader_logs: ChangeFeed::default(),
            passes: None,
            readback_query: None,
            readbacks: HashMap::new(),
            errors: HashMap::new(),
            sampler,
            compiled: 0,
        })
    }

    /// The texture of `GpuTexture` entity `e` when it is an `RGBA8` or `RGBA16F` render target
    /// (what UI roots draw into), with the state the frame finds it in.
    pub fn render_target(&self, e: Entity) -> Option<crate::ui::SlotTexture> {
        let t = self.textures.get(&e)?;
        let format = matches!(
            t.desc.format,
            TextureFormat::Rgba8Unorm | TextureFormat::Rgba16Float
        );
        (format && t.usage & GpuTexture::RENDER_TARGET != 0).then_some((t.handle, t.desc, t.state))
    }

    /// Follows the Registry's slot entities: creates, uploads and frees GPU data, drops the
    /// programs of changed shaders, and resolves every pass for this frame. The contents of the
    /// `GpuBuffer` entities of `kept` are kept for a frame (see [`Slots::keep`]).
    pub fn prepare(
        &mut self,
        device: &mut Device,
        registry: &mut Registry,
        kept: &[Entity],
    ) -> Result<SlotFrame> {
        let blobs = Blobs::new(registry);
        self.sync_buffers(device, registry, blobs)?;
        self.sync_textures(device, registry, blobs)?;
        self.sync_shaders(device, registry, blobs)?;
        self.compiled = 0;

        let query = self.passes.get_or_insert_with(|| registry.query());
        let mut passes = vec![];
        query.for_each(registry, |(e, p)| passes.push((e, *p)));
        let slot_of = |p: &RenderPass| {
            registry
                .symbol_name(Symbol(p.slot))
                .and_then(Slot::from_name)
        };
        passes.sort_by_key(|(e, p)| (slot_of(p), p.order, *e));
        let mut frame = SlotFrame::default();
        let mut errors = vec![];
        for (e, p) in passes {
            match self.resolve(device, registry, blobs, e, &p) {
                Ok(pass) => {
                    for b in &pass.bindings {
                        if let Bound::Res(Res::Texture(t, ..), _) = b {
                            frame.textures.push(*t);
                        }
                    }
                    if let Some(Res::Texture(t, ..)) = pass.target {
                        frame.textures.push(t);
                    }
                    frame.passes.push(pass);
                    errors.push((e, String::new()));
                }
                Err(why) => errors.push((e, why)),
            }
        }
        let live: HashSet<Entity> = errors.iter().map(|(e, _)| *e).collect();
        self.errors.retain(|e, _| live.contains(e));
        for (e, why) in errors {
            if self.errors.get(&e).map_or(why.is_empty(), |w| *w == why) {
                continue;
            }
            if !why.is_empty() {
                log::warn!("render pass {} is not recorded: {why}", e.to_bits());
            }
            registry.set_blob(e, blobs.error, why.as_bytes());
            self.errors.insert(e, why);
        }
        self.keep(device, kept, &mut frame)?;
        Ok(frame)
    }

    /// Swaps each buffer of `kept` that a pass of `frame` writes with its spare, so the passes
    /// write over what the frame before last left and what the frame before left stays: they
    /// bind the spare, and `frame` tells which buffer holds the contents as they were. A pass
    /// writing a kept buffer therefore writes all of it and does not read it. Spares of buffers
    /// no longer kept are freed.
    fn keep(&mut self, device: &mut Device, kept: &[Entity], frame: &mut SlotFrame) -> Result<()> {
        for (e, b) in &mut self.buffers {
            if !kept.contains(e)
                && let Some(spare) = b.spare.take()
            {
                device.destroy(spare)?;
            }
        }
        for e in kept {
            let Some(b) = self.buffers.get_mut(e) else {
                continue;
            };
            let old = b.handle;
            // Two strand sets may read one buffer: it swaps once.
            let swapped = frame.kept.iter().any(|&(now, _)| now == old);
            if swapped || !frame.passes.iter().any(|p| p.writes(old)) {
                continue;
            }
            let new = match b.spare {
                Some(spare) => spare,
                None => {
                    let spare = device.create_buffer(&b.desc)?;
                    device.write_buffer(spare, 0, &vec![0; b.desc.size as usize])?;
                    spare
                }
            };
            (b.handle, b.spare) = (new, Some(old));
            for p in &mut frame.passes {
                p.rebind(old, new);
            }
            frame.kept.push((new, old));
        }
        Ok(())
    }

    /// After a frame ran: its textures rest in shader-read state, and readbacks start (at most
    /// three in flight each) and land.
    pub fn finish(&mut self, device: &mut Device, registry: &mut Registry, frame: &SlotFrame) {
        for t in self.textures.values_mut() {
            if frame.textures.contains(&t.handle) {
                t.state = REST;
            }
        }
        let blob = Blobs::new(registry).readback;
        let query = self.readback_query.get_or_insert_with(|| registry.query());
        let mut wanted = vec![];
        query.for_each(registry, |(e, r)| wanted.push((e, *r)));
        self.readbacks
            .retain(|e, _| wanted.iter().any(|(w, _)| w == e));
        if wanted.is_empty() {
            return;
        }
        device.poll();
        for (e, r) in wanted {
            let reads = self.readbacks.entry(e).or_default();
            let mut newest = None;
            while let Some(result) = reads.front().and_then(PendingRead::take) {
                reads.pop_front();
                newest = Some(result);
            }
            match newest {
                Some(Ok(bytes)) => {
                    registry.set_blob(e, blob, bytes);
                }
                Some(Err(err)) => log::warn!("readback {} failed: {err}", e.to_bits()),
                None => {}
            }
            let source = r.source.and_then(|s| self.buffers.get(&s));
            let fits = |b: &&Buffer| u64::from(r.offset) + u64::from(r.size) <= b.desc.size;
            let Some(buffer) = source.filter(fits) else {
                continue;
            };
            if reads.len() < 3
                && r.size > 0
                && r.size.is_multiple_of(4)
                && r.offset.is_multiple_of(4)
                && let Ok(read) =
                    device.read_buffer_async(buffer.handle, u64::from(r.offset), u64::from(r.size))
            {
                reads.push_back(read);
            }
        }
    }

    /// The buffer of `GpuBuffer` entity `e` and its size, when it has `STORAGE` usage; it rests
    /// in shader-read state between frames.
    pub fn storage_buffer(&self, e: Entity) -> Option<(BufferHandle, u64)> {
        let b = self.buffers.get(&e)?;
        (b.usage & GpuBuffer::STORAGE != 0).then_some((b.handle, b.desc.size))
    }

    fn sync_buffers(
        &mut self,
        device: &mut Device,
        registry: &mut Registry,
        b: Blobs,
    ) -> Result<()> {
        let id = registry.register::<GpuBuffer>();
        let changed = match self.buffer_logs.poll(registry, |_| {
            vec![ChangeLogKey::Component(id), ChangeLogKey::Blob(b.data)]
        }) {
            Poll::Changed(changed) => changed,
            Poll::Nothing => Vec::new(),
            Poll::Missed => {
                let mut all: Vec<Entity> = self.buffers.keys().copied().collect();
                registry
                    .query::<(Entity, &GpuBuffer)>()
                    .for_each(registry, |(e, _)| all.push(e));
                all.sort_unstable();
                all.dedup();
                all
            }
        };
        for e in changed {
            let want = registry.get::<GpuBuffer>(e).copied().filter(|g| g.size > 0);
            let held = self.buffers.get(&e).copied();
            let same = matches!((held, want), (Some(h), Some(w)) if h.usage == w.usage && h.desc.size == u64::from(w.size));
            if !same {
                if let Some(h) = self.buffers.remove(&e) {
                    device.destroy(h.handle)?;
                    if let Some(spare) = h.spare {
                        device.destroy(spare)?;
                    }
                }
                let Some(w) = want else { continue };
                let mut usage = BufferUsage::COPY_DST | BufferUsage::COPY_SRC;
                for (bit, u) in [
                    (GpuBuffer::STORAGE, BufferUsage::STORAGE),
                    (GpuBuffer::UNIFORM, BufferUsage::UNIFORM),
                    (GpuBuffer::INDIRECT, BufferUsage::INDIRECT),
                ] {
                    if w.usage & bit != 0 {
                        usage |= u;
                    }
                }
                let desc = BufferDesc {
                    // Copies and readbacks move whole words.
                    size: u64::from(w.size).next_multiple_of(4),
                    usage,
                };
                let handle = device.create_buffer(&desc)?;
                device.write_buffer(handle, 0, &vec![0; desc.size as usize])?;
                let usage = w.usage;
                self.buffers.insert(
                    e,
                    Buffer {
                        handle,
                        desc,
                        usage,
                        spare: None,
                    },
                );
            }
            let (Some(buffer), Some(data)) = (self.buffers.get(&e), registry.blob(e, b.data))
            else {
                continue;
            };
            let len = data.len().min(buffer.desc.size as usize) & !3;
            if len > 0 {
                device.write_buffer(buffer.handle, 0, &data[..len])?;
            }
        }
        Ok(())
    }

    fn sync_textures(
        &mut self,
        device: &mut Device,
        registry: &mut Registry,
        b: Blobs,
    ) -> Result<()> {
        let id = registry.register::<GpuTexture>();
        let changed = match self.texture_logs.poll(registry, |_| {
            vec![ChangeLogKey::Component(id), ChangeLogKey::Blob(b.pixels)]
        }) {
            Poll::Changed(changed) => changed,
            Poll::Nothing => Vec::new(),
            Poll::Missed => {
                let mut all: Vec<Entity> = self.textures.keys().copied().collect();
                registry
                    .query::<(Entity, &GpuTexture)>()
                    .for_each(registry, |(e, _)| all.push(e));
                all.sort_unstable();
                all.dedup();
                all
            }
        };
        let mut uploaded = vec![];
        for e in changed {
            let want = registry.get::<GpuTexture>(e).copied().and_then(|t| {
                let format = texture_format(t.format)?;
                (t.width > 0 && t.height > 0).then_some((t, format))
            });
            let held = self.textures.get(&e).copied();
            let same = matches!((held, want), (Some(h), Some((w, f))) if h.usage == w.usage
                && (h.desc.width, h.desc.height, h.desc.format) == (w.width, w.height, f));
            if !same {
                if let Some(h) = self.textures.remove(&e) {
                    device.destroy(h.handle)?;
                }
                let Some((w, format)) = want else { continue };
                let mut usage = TextureUsage::COPY_DST | TextureUsage::COPY_SRC;
                for (bit, u) in [
                    (GpuTexture::SAMPLED, TextureUsage::SAMPLED),
                    (GpuTexture::STORAGE, TextureUsage::STORAGE),
                    (GpuTexture::RENDER_TARGET, TextureUsage::RENDER_TARGET),
                ] {
                    if w.usage & bit != 0 {
                        usage |= u;
                    }
                }
                let desc = TextureDesc::d2(format, w.width, w.height, usage);
                let handle = device.create_texture(&desc)?;
                let state = ResourceState::Undefined;
                let usage = w.usage;
                self.textures.insert(
                    e,
                    Texture {
                        handle,
                        desc,
                        usage,
                        state,
                    },
                );
            }
            let Some(t) = self.textures.get_mut(&e) else {
                continue;
            };
            let bpp = t.desc.format.bytes_per_pixel();
            let row = t.desc.width * bpp;
            let Some(texels) = registry
                .blob(e, b.pixels)
                .filter(|p| p.len() == (row * t.desc.height) as usize)
            else {
                continue;
            };
            let region = TextureRegion {
                texture: t.handle,
                mip: 0,
                origin: [0; 3],
                size: [t.desc.width, t.desc.height, 1],
            };
            device.write_texture(region, texels, row)?;
            t.state = REST;
            uploaded.push(t.handle);
        }
        if !uploaded.is_empty() {
            let textures = uploaded
                .into_iter()
                .map(|texture| TextureBarrier {
                    texture,
                    range: TextureRange::ALL,
                    before: ResourceState::CopyDst,
                    after: REST,
                })
                .collect();
            device.submit(&CommandList {
                commands: vec![Command::Barrier {
                    buffers: vec![],
                    textures,
                }],
            })?;
        }
        Ok(())
    }

    /// Drops the programs of shader entities whose WGSL was set or that were despawned.
    fn sync_shaders(
        &mut self,
        device: &mut Device,
        registry: &mut Registry,
        b: Blobs,
    ) -> Result<()> {
        let logged = self
            .shader_logs
            .poll(registry, |_| vec![ChangeLogKey::Blob(b.wgsl)]);
        let stale: Vec<_> = match logged {
            Poll::Nothing => Vec::new(),
            Poll::Changed(changed) => {
                let changed: HashSet<Entity> = changed.into_iter().collect();
                self.programs
                    .keys()
                    .filter(|k| changed.contains(&k.0))
                    .copied()
                    .collect()
            }
            Poll::Missed => self.programs.keys().copied().collect(),
        };
        for key in stale {
            if let Some(Ok(p)) = self.programs.remove(&key) {
                match p.pipe {
                    Pipe::Compute(h) => device.destroy(h)?,
                    Pipe::Render(h) => device.destroy(h)?,
                }
                device.destroy(p.pipeline_layout)?;
                device.destroy(p.layout)?;
                device.destroy(p.shader)?;
            }
        }
        Ok(())
    }

    /// What pass `e` records this frame, or why it records nothing.
    fn resolve(
        &mut self,
        device: &mut Device,
        registry: &Registry,
        blobs: Blobs,
        e: Entity,
        p: &RenderPass,
    ) -> std::result::Result<FramePass, String> {
        let slot_name = registry.symbol_name(Symbol(p.slot)).unwrap_or("");
        let slot = Slot::from_name(slot_name).ok_or_else(|| {
            format!("slot `{slot_name}` is none of simulate, after_gbuffer, after_lighting, post_process, overlay, ui")
        })?;
        let render = match p.kind {
            RenderPass::COMPUTE => false,
            RenderPass::FULLSCREEN | RenderPass::INDIRECT_DRAW => true,
            k => {
                return Err(format!(
                    "kind {k} is none of compute (0), fullscreen (1), indirect_draw (2)"
                ));
            }
        };
        let target = if !render {
            None
        } else if let Some(t) = p.target {
            let tex = self
                .textures
                .get(&t)
                .filter(|t| t.usage & GpuTexture::RENDER_TARGET != 0)
                .ok_or("`target` is no GpuTexture with RENDER_TARGET usage")?;
            Some(Res::Texture(tex.handle, tex.desc, tex.state))
        } else {
            let t = slot.target().ok_or_else(|| {
                format!(
                    "slot {} has no frame image to draw into; set `target`",
                    slot.name()
                )
            })?;
            Some(Res::Frame(t))
        };
        let format = target.map(|t| match t {
            Res::Texture(_, d, _) => d.format,
            Res::Frame(f) => f.format(),
            Res::Buffer(..) => unreachable!(),
        });
        let shader = p.shader.ok_or("`shader` is not set")?;
        let key = (shader, p.kind, format);
        let program = match self.programs.entry(key) {
            std::collections::hash_map::Entry::Occupied(o) => o.into_mut(),
            std::collections::hash_map::Entry::Vacant(v) => {
                let source = registry
                    .blob(shader, blobs.wgsl)
                    .ok_or("the shader entity has no WGSL blob")?;
                let source =
                    std::str::from_utf8(source).map_err(|_| "the WGSL blob is not UTF-8")?;
                self.compiled += 1;
                v.insert(compile(device, source, p.kind, format))
            }
        };
        let program = program.as_ref().map_err(Clone::clone)?;
        let (pipe, layout, wanted) = (program.pipe, program.layout, program.bindings.clone());

        let entries: Vec<u64> = registry
            .blob(e, blobs.bindings)
            .unwrap_or(&[])
            .as_chunks::<8>()
            .0
            .iter()
            .map(|c| u64::from_le_bytes(*c))
            .collect();
        let stages = if render {
            ShaderStages::VERTEX | ShaderStages::FRAGMENT
        } else {
            ShaderStages::COMPUTE
        };
        let mut bindings = vec![];
        for (i, &(kind, min_size)) in wanted.iter().enumerate() {
            let entry = entries.get(i).copied().unwrap_or(0);
            let binding = Binding::from_bits(entry)
                .ok_or_else(|| format!("binding {i}: {entry:#x} is no entity or frame image"))?;
            let bound = self
                .bind(slot, kind, min_size, binding, stages)
                .map_err(|why| format!("binding {i}: {why}"))?;
            bindings.push(bound);
        }

        let args = |usage_bit: u32| -> std::result::Result<Res, String> {
            let b = p
                .args
                .and_then(|a| self.buffers.get(&a))
                .filter(|b| b.usage & usage_bit != 0)
                .ok_or("`args` is no GpuBuffer with INDIRECT usage")?;
            let need = if render { 16 } else { 12 };
            if !p.args_offset.is_multiple_of(4) || u64::from(p.args_offset) + need > b.desc.size {
                return Err(format!(
                    "`args_offset` {} leaves no {need} bytes of arguments",
                    p.args_offset
                ));
            }
            Ok(Res::Buffer(b.handle, b.desc))
        };
        let offset = u64::from(p.args_offset);
        let work = match p.kind {
            RenderPass::COMPUTE if p.args.is_some() => {
                Work::DispatchIndirect(args(GpuBuffer::INDIRECT)?, offset)
            }
            RenderPass::COMPUTE => Work::Groups(p.groups),
            RenderPass::FULLSCREEN => Work::Fullscreen,
            _ => Work::DrawIndirect(args(GpuBuffer::INDIRECT)?, offset),
        };

        // One use per resource in a pass; a frame image drawn into may also be sampled.
        let mut uses: Vec<(Res, Option<Access>)> = vec![];
        let mut add = |r: Res, a: Option<Access>| match uses.iter().find(|u| u.0 == r) {
            Some(u) if u.1 != a => Err("a resource is used in two ways by one pass".to_string()),
            Some(_) => Ok(()),
            None => {
                uses.push((r, a));
                Ok(())
            }
        };
        for b in &bindings {
            if let Bound::Res(r, a) = b {
                add(*r, Some(*a))?;
            }
        }
        if let Work::DispatchIndirect(r, _) | Work::DrawIndirect(r, _) = work {
            add(r, Some(Access::IndirectArgs))?;
        }
        match target {
            Some(Res::Frame(t)) if t != FrameTarget::Output => {}
            Some(r) => add(r, None)?,
            None => {}
        }

        Ok(FramePass {
            name: Name::indexed(slot.prefix(), e.to_bits()),
            slot,
            pipe,
            layout,
            bindings,
            work,
            target,
        })
    }

    /// What `binding` binds for a shader binding of `kind`, or why it does not fit.
    fn bind(
        &self,
        slot: Slot,
        kind: BindingKind,
        min_size: u64,
        binding: Binding,
        stages: ShaderStages,
    ) -> std::result::Result<Bound, String> {
        let buffer = |e: Entity, bit: u32, what: &str| -> std::result::Result<Res, String> {
            let b = self
                .buffers
                .get(&e)
                .filter(|b| b.usage & bit != 0)
                .ok_or_else(|| format!("expects a GpuBuffer with {what} usage"))?;
            if b.desc.size < min_size {
                return Err(format!("the shader needs at least {min_size} bytes"));
            }
            Ok(Res::Buffer(b.handle, b.desc))
        };
        let texture = |e: Entity, bit: u32, what: &str| {
            self.textures
                .get(&e)
                .filter(|t| t.usage & bit != 0)
                .copied()
                .ok_or_else(|| format!("expects a GpuTexture with {what} usage"))
        };
        Ok(match (kind, binding) {
            (BindingKind::Sampler(_), _) => Bound::Sampler(self.sampler),
            (BindingKind::UniformBuffer { .. }, Binding::Resource(e)) => Bound::Res(
                buffer(e, GpuBuffer::UNIFORM, "UNIFORM")?,
                Access::Uniform(stages),
            ),
            (BindingKind::StorageBuffer { read_only, .. }, Binding::Resource(e)) => {
                let r = buffer(e, GpuBuffer::STORAGE, "STORAGE")?;
                let access = if read_only {
                    Access::StorageRead(stages)
                } else {
                    Access::StorageWrite(stages)
                };
                Bound::Res(r, access)
            }
            (BindingKind::SampledTexture { sample_type, .. }, Binding::Target(t)) => {
                if !slot.has(t) {
                    return Err(format!("{t:?} is not drawn yet at slot {}", slot.name()));
                }
                if (t == FrameTarget::Depth) != (sample_type == SampleType::Depth) {
                    return Err(format!(
                        "{t:?} does not fit a texture of sample type {sample_type:?}"
                    ));
                }
                Bound::Res(Res::Frame(t), Access::Sampled(stages))
            }
            (BindingKind::SampledTexture { sample_type, .. }, Binding::Resource(e)) => {
                let t = texture(e, GpuTexture::SAMPLED, "SAMPLED")?;
                let fits = match t.desc.format {
                    TextureFormat::Rgba8Unorm | TextureFormat::Rgba16Float => {
                        sample_type == SampleType::Float
                    }
                    TextureFormat::R32Uint => sample_type == SampleType::Uint,
                    TextureFormat::Depth32Float => sample_type == SampleType::Depth,
                    _ => false,
                };
                if !fits {
                    return Err(format!(
                        "{:?} does not fit a texture of sample type {sample_type:?}",
                        t.desc.format
                    ));
                }
                Bound::Res(
                    Res::Texture(t.handle, t.desc, t.state),
                    Access::Sampled(stages),
                )
            }
            (BindingKind::StorageTexture { format, .. }, Binding::Resource(e)) => {
                let t = texture(e, GpuTexture::STORAGE, "STORAGE")?;
                if t.desc.format != format {
                    return Err(format!(
                        "the shader writes {format:?}, the texture is {:?}",
                        t.desc.format
                    ));
                }
                Bound::Res(
                    Res::Texture(t.handle, t.desc, t.state),
                    Access::StorageWrite(stages),
                )
            }
            (_, Binding::Sampler) => return Err("nothing is bound".into()),
            (kind, _) => return Err(format!("does not fit a {kind:?} binding")),
        })
    }
}

/// A fullscreen triangle; fullscreen passes bring only their fragment entry.
const FULLSCREEN_VS: &str = "
@vertex
fn luna_fullscreen_vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
    let p = vec2f(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4f(p * 2.0 - 1.0, 0.0, 1.0);
}
";

/// Validates `source`, reads its group 0 bindings and builds its pipeline.
fn compile(
    device: &mut Device,
    source: &str,
    kind: u32,
    format: Option<TextureFormat>,
) -> std::result::Result<Program, String> {
    let source = if kind == RenderPass::FULLSCREEN {
        format!("{source}\n{FULLSCREEN_VS}")
    } else {
        source.to_string()
    };
    // Checked here first: backends report errors differently, the browser only later.
    let module = naga::front::wgsl::parse_str(&source).map_err(|e| e.emit_to_string(&source))?;
    naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::default(),
    )
    .validate(&module)
    .map_err(|e| e.emit_to_string(&source))?;
    let bindings = reflect(&module)?;
    let stages = if kind == RenderPass::COMPUTE {
        ShaderStages::COMPUTE
    } else {
        ShaderStages::VERTEX | ShaderStages::FRAGMENT
    };
    let entries: Vec<_> = bindings
        .iter()
        .enumerate()
        .map(|(i, &(kind, _))| BindGroupLayoutEntry {
            binding: i as u32,
            visibility: stages,
            kind,
            count: None,
        })
        .collect();
    let e = |e: RhiError| e.to_string();
    let shader = device.create_shader(&source).map_err(e)?;
    let layout = device.create_bind_group_layout(&entries).map_err(e)?;
    let pipeline_layout = device.create_pipeline_layout(&[layout]).map_err(e)?;
    let pipe = match (kind, format) {
        (RenderPass::COMPUTE, _) => device
            .create_compute_pipeline(&ComputePipelineDesc {
                layout: pipeline_layout,
                compute: ShaderEntry::new(shader, "main"),
            })
            .map(Pipe::Compute),
        (_, Some(format)) => {
            let vertex = if kind == RenderPass::FULLSCREEN {
                "luna_fullscreen_vs"
            } else {
                "vs_main"
            };
            device
                .create_render_pipeline(&RenderPipelineDesc {
                    layout: pipeline_layout,
                    vertex: ShaderEntry::new(shader, vertex),
                    vertex_buffers: vec![],
                    fragment: Some(ShaderEntry::new(shader, "fs_main")),
                    color_targets: vec![ColorTarget {
                        format,
                        blend: BlendMode::Replace,
                    }],
                    primitive: PrimitiveState {
                        cull: CullMode::None,
                        ..PrimitiveState::default()
                    },
                    depth: None,
                })
                .map(Pipe::Render)
        }
        _ => unreachable!("draws have a target format"),
    }
    .map_err(e)?;
    Ok(Program {
        shader,
        pipeline_layout,
        layout,
        pipe,
        bindings,
    })
}

/// The binding kinds of `module`'s group 0, numbered from 0 without gaps, with each buffer's
/// smallest size.
fn reflect(module: &naga::Module) -> std::result::Result<Vec<(BindingKind, u64)>, String> {
    use naga::{AddressSpace, ImageClass, ImageDimension, ScalarKind, TypeInner};
    let mut found: Vec<(u32, BindingKind, u64)> = vec![];
    for (_, var) in module.global_variables.iter() {
        let Some(rb) = &var.binding else { continue };
        if rb.group != 0 {
            return Err(format!(
                "binding {} is in group {}; passes use group 0 only",
                rb.binding, rb.group
            ));
        }
        let ty = &module.types[var.ty].inner;
        let size = u64::from(ty.size(module.to_ctx()));
        let unsupported = || format!("binding {} has a type passes cannot bind", rb.binding);
        let kind = match (var.space, ty) {
            (AddressSpace::Uniform, _) => BindingKind::UniformBuffer {
                dynamic_offset: false,
            },
            (AddressSpace::Storage { access }, _) => BindingKind::StorageBuffer {
                read_only: !access.contains(naga::StorageAccess::STORE),
                dynamic_offset: false,
            },
            (AddressSpace::Handle, TypeInner::Sampler { comparison: false }) => {
                BindingKind::Sampler(SamplerKind::Filtering)
            }
            (
                AddressSpace::Handle,
                TypeInner::Image {
                    dim: ImageDimension::D2,
                    arrayed: false,
                    class,
                },
            ) => match class {
                ImageClass::Sampled { kind, multi: false } => BindingKind::SampledTexture {
                    sample_type: match kind {
                        ScalarKind::Float => SampleType::Float,
                        ScalarKind::Uint => SampleType::Uint,
                        ScalarKind::Sint => SampleType::Sint,
                        _ => return Err(unsupported()),
                    },
                    dimension: ViewDimension::D2,
                },
                ImageClass::Depth { multi: false } => BindingKind::SampledTexture {
                    sample_type: SampleType::Depth,
                    dimension: ViewDimension::D2,
                },
                ImageClass::Storage { format, access } if *access == naga::StorageAccess::STORE => {
                    let format = match format {
                        naga::StorageFormat::Rgba8Unorm => TextureFormat::Rgba8Unorm,
                        naga::StorageFormat::Rgba16Float => TextureFormat::Rgba16Float,
                        naga::StorageFormat::R32Float => TextureFormat::R32Float,
                        naga::StorageFormat::R32Uint => TextureFormat::R32Uint,
                        _ => return Err(unsupported()),
                    };
                    BindingKind::StorageTexture {
                        format,
                        access: StorageAccess::WriteOnly,
                        dimension: ViewDimension::D2,
                    }
                }
                _ => return Err(unsupported()),
            },
            _ => return Err(unsupported()),
        };
        found.push((rb.binding, kind, size));
    }
    found.sort_by_key(|f| f.0);
    for (i, f) in found.iter().enumerate() {
        if f.0 != i as u32 {
            return Err(format!(
                "bindings are numbered 0, 1, ... without gaps; {i} is missing"
            ));
        }
    }
    Ok(found.into_iter().map(|(_, k, s)| (k, s)).collect())
}

/// The graph resources of GPU data, imported once per frame graph.
#[derive(Default)]
pub(crate) struct Imports {
    buffers: HashMap<BufferHandle, BufferId>,
    textures: HashMap<TextureHandle, TextureId>,
}

impl Imports {
    /// Buffer `handle` in `g`, imported once per frame, coming in and leaving in `state`.
    pub fn buffer(
        &mut self,
        g: &mut RenderGraph<'static>,
        name: &'static str,
        handle: BufferHandle,
        desc: BufferDesc,
        state: ResourceState,
    ) -> BufferId {
        *self
            .buffers
            .entry(handle)
            .or_insert_with(|| g.import_buffer(name, handle, desc, state, state))
    }
}

/// A frame image as the graph has it so far, with how to make a fresh one.
pub(crate) type Targets = [Option<(TextureId, TextureDesc)>; 6];

impl Imports {
    /// Render-slot texture `t`, imported into `g` once.
    pub fn texture(
        &mut self,
        g: &mut RenderGraph<'static>,
        (handle, desc, state): crate::ui::SlotTexture,
    ) -> TextureId {
        *self
            .textures
            .entry(handle)
            .or_insert_with(|| g.import_texture("gpu_texture", handle, desc, state, REST))
    }
}

impl SlotFrame {
    pub fn passes(&self) -> u32 {
        self.passes.len() as u32
    }

    /// Whether a pass of the frame binds buffer `handle`, which it may then write.
    pub fn binds_buffer(&self, handle: BufferHandle) -> bool {
        (self.passes.iter().flat_map(|p| &p.bindings))
            .any(|b| matches!(b, Bound::Res(Res::Buffer(h, _), _) if *h == handle))
    }

    /// For a kept buffer the frame's passes write into `handle`: the buffer holding its contents
    /// as the frame before left them.
    pub fn previous(&self, handle: BufferHandle) -> Option<BufferHandle> {
        (self.kept.iter()).find_map(|&(now, before)| (now == handle).then_some(before))
    }

    /// Marks render-slot texture `t` as used by the frame (it rests in shader-read state after).
    pub fn use_texture(&mut self, t: TextureHandle) {
        self.textures.push(t);
    }

    /// Adds the passes of `slot`. `targets` holds the frame images; a pass that samples the
    /// image it draws into draws into a fresh one, which takes the image's place.
    pub fn add_passes(
        &self,
        g: &mut RenderGraph<'static>,
        slot: Slot,
        targets: &mut Targets,
        imports: &mut Imports,
    ) {
        for p in self.passes.iter().filter(|p| p.slot == slot) {
            let mut id = |g: &mut RenderGraph<'static>, r: Res| -> Option<Id> {
                Some(match r {
                    Res::Buffer(h, desc) => Id::Buffer(
                        *imports
                            .buffers
                            .entry(h)
                            .or_insert_with(|| g.import_buffer("gpu_buffer", h, desc, REST, REST)),
                    ),
                    Res::Texture(h, desc, state) => {
                        Id::Texture(*imports.textures.entry(h).or_insert_with(|| {
                            g.import_texture("gpu_texture", h, desc, state, REST)
                        }))
                    }
                    Res::Frame(t) => Id::Texture(targets[t as usize]?.0),
                })
            };
            let mut ids = vec![];
            for b in &p.bindings {
                ids.push(match *b {
                    Bound::Res(r, a) => match id(g, r) {
                        Some(i) => Ok((i, a)),
                        None => break,
                    },
                    Bound::Sampler(s) => Err(s),
                });
            }
            let args = match p.work {
                Work::DispatchIndirect(r, offset) | Work::DrawIndirect(r, offset) => {
                    match id(g, r) {
                        Some(Id::Buffer(b)) => Some((b, offset)),
                        _ => continue,
                    }
                }
                _ => None,
            };
            let mut fresh = None;
            let target = match p.target {
                Some(Res::Frame(t)) => {
                    let Some((current, desc)) = targets[t as usize] else {
                        continue;
                    };
                    let sampled = p
                        .bindings
                        .iter()
                        .any(|b| matches!(b, Bound::Res(Res::Frame(s), _) if *s == t));
                    if sampled {
                        let new = g.create_texture(t.name(), desc);
                        fresh = Some((t, new, desc));
                        Some((new, LoadOp::Clear([0.0; 4])))
                    } else {
                        Some((current, LoadOp::Load))
                    }
                }
                Some(r) => match id(g, r) {
                    Some(Id::Texture(t)) => Some((t, LoadOp::Load)),
                    _ => continue,
                },
                None => None,
            };
            if ids.len() != p.bindings.len() {
                continue;
            }
            let kind = match p.pipe {
                Pipe::Compute(_) => PassKind::Compute,
                Pipe::Render(_) => PassKind::Render,
            };
            let mut pass = g.add_pass(p.name, kind);
            for (i, a) in ids.iter().filter_map(|i| i.as_ref().ok()) {
                pass = match *i {
                    Id::Buffer(b) => pass.buffer(b, *a),
                    Id::Texture(t) => pass.texture(t, *a),
                };
            }
            if let Some((b, _)) = args {
                pass = pass.buffer(b, Access::IndirectArgs);
            }
            if let Some((t, load)) = target {
                pass = pass.color_attachment(t, load, StoreOp::Store);
            }
            let (layout, pipe, work) = (p.layout, p.pipe, p.work);
            pass.record(move |ctx| {
                let mut res = vec![];
                for i in &ids {
                    res.push(match *i {
                        Ok((Id::Buffer(b), _)) => BindingResource::whole(ctx.buffer(b)),
                        Ok((Id::Texture(t), _)) => BindingResource::TextureView(ctx.texture_view(
                            t,
                            ViewDimension::D2,
                            TextureRange::ALL,
                        )?),
                        Err(s) => BindingResource::Sampler(s),
                    });
                }
                ctx.push(match pipe {
                    Pipe::Compute(h) => Command::SetComputePipeline(h),
                    Pipe::Render(h) => Command::SetRenderPipeline(h),
                });
                if !res.is_empty() {
                    // Pass shaders bind a group 0 of their own, also on the bindless path.
                    Binder::Portable.bind(ctx, Layout::portable(layout), &res)?;
                }
                let args = args.map(|(b, o)| (ctx.buffer(b), o));
                ctx.push(match (work, args) {
                    (Work::Groups([x, y, z]), _) => Command::Dispatch { x, y, z },
                    (Work::DispatchIndirect(..), Some((buffer, offset))) => {
                        Command::DispatchIndirect { buffer, offset }
                    }
                    (Work::DrawIndirect(..), Some((buffer, offset))) => Command::DrawIndirect {
                        buffer,
                        offset,
                        count: 1,
                    },
                    _ => Command::Draw {
                        vertex_count: 3,
                        instance_count: 1,
                        first_vertex: 0,
                        first_instance: 0,
                    },
                });
                Ok(())
            });
            if let Some((t, new, desc)) = fresh {
                targets[t as usize] = Some((new, desc));
            }
        }
    }
}

#[derive(Clone, Copy)]
enum Id {
    Buffer(BufferId),
    Texture(TextureId),
}
