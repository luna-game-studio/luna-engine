//! Declarative per-frame render graph over `luna-rhi`.
//!
//! Passes declare the virtual resources they read and write. `compile` culls passes whose results
//! nobody uses and derives every barrier from the declared accesses; `execute` takes transient
//! resources from a `TransientPool`, records all live passes into one `CommandList` and submits it.
//!
//! A graph taken with `TransientPool::graph` reuses the storage of the last executed one: names
//! are static strings with an optional number, recording closures share one reused buffer and
//! compiling works in flat arrays, so building a frame like the last allocates nothing.

mod describe;
mod execute;
mod record;

pub use execute::{PassContext, TransientPool};

use luna_rhi::*;
use record::Records;
use std::fmt;
use std::marker::PhantomData;
use std::ops::Range;

/// A buffer of one `RenderGraph`, transient or imported.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct BufferId(usize);

/// A texture of one `RenderGraph`, transient or imported.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct TextureId(usize);

/// The name of a pass or resource: a static string, optionally followed by a number
/// (`Name::indexed("bvh_", 2)` reads `bvh_2`), so naming allocates nothing.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Name {
    base: &'static str,
    index: Option<u64>,
}

impl Name {
    pub const fn indexed(base: &'static str, index: u64) -> Name {
        Name {
            base,
            index: Some(index),
        }
    }
}

impl From<&'static str> for Name {
    fn from(base: &'static str) -> Name {
        Name { base, index: None }
    }
}

impl fmt::Display for Name {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self.index {
            Some(i) => write!(f, "{}{i}", self.base),
            None => f.write_str(self.base),
        }
    }
}

/// What the graph wraps around a pass's recorded commands.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PassKind {
    /// `BeginRenderPass` with the declared attachments ... `EndRenderPass`.
    Render,
    /// `BeginComputePass` ... `EndComputePass`.
    Compute,
    /// Copies and clears, recorded outside any pass.
    Transfer,
}

/// How a pass uses a buffer or a texture subresource. Attachments are declared with
/// `PassBuilder::color_attachment` / `depth_attachment` instead.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Access {
    Vertex,
    Index,
    IndirectArgs,
    Uniform(ShaderStages),
    Sampled(ShaderStages),
    StorageRead(ShaderStages),
    /// Read-write storage; also counts as a read of the previous contents.
    StorageWrite(ShaderStages),
    CopySrc,
    CopyDst,
}

impl Access {
    /// The RHI state and whether it writes. Storage textures are always `ShaderReadWrite` (layout `GENERAL`).
    fn state(self, texture: bool) -> (ResourceState, bool) {
        use ResourceState as S;
        match self {
            Access::Vertex => (S::VertexBuffer, false),
            Access::Index => (S::IndexBuffer, false),
            Access::IndirectArgs => (S::IndirectArgs, false),
            Access::Uniform(s) | Access::Sampled(s) => (S::ShaderRead(s), false),
            Access::StorageRead(s) if texture => (S::ShaderReadWrite(s), false),
            Access::StorageRead(s) => (S::ShaderRead(s), false),
            Access::StorageWrite(s) => (S::ShaderReadWrite(s), true),
            Access::CopySrc => (S::CopySrc, false),
            Access::CopyDst => (S::CopyDst, true),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Handle {
    Buffer(BufferHandle),
    Texture(TextureHandle),
}

#[derive(Clone, Copy, Debug)]
enum Desc {
    Buffer(BufferDesc),
    Texture(TextureDesc),
}

#[derive(Clone, Copy)]
struct Import {
    handle: Handle,
    initial: ResourceState,
    final_state: ResourceState,
}

#[derive(Clone, Copy)]
struct Resource {
    name: Name,
    desc: Desc,
    import: Option<Import>,
    /// Index of its first subresource in the graph's flat subresource arrays.
    first_sub: usize,
}

impl Resource {
    /// Mip and layer counts; a buffer is one subresource.
    fn extent(&self) -> (u32, u32) {
        match self.desc {
            Desc::Buffer(_) => (1, 1),
            Desc::Texture(d) if d.dimension == TextureDimension::D2 => {
                (d.mip_count, d.depth_or_layers)
            }
            Desc::Texture(d) => (d.mip_count, 1),
        }
    }

    fn initial(&self) -> ResourceState {
        self.import
            .as_ref()
            .map_or(ResourceState::Undefined, |i| i.initial)
    }

    fn sub(&self, mip: u32, layer: u32) -> usize {
        self.first_sub + (mip * self.extent().1 + layer) as usize
    }
}

/// One declared use of a resource by a pass.
#[derive(Clone, Copy, Debug)]
struct Use {
    res: usize,
    range: TextureRange,
    state: ResourceState,
    write: bool,
    /// Depends on the previous contents. Every use but a cleared attachment does.
    reads: bool,
}

#[derive(Clone)]
struct Pass {
    name: Name,
    kind: PassKind,
    side_effect: bool,
    /// In `Storage::uses`.
    uses: Range<usize>,
    /// In `Storage::colors`.
    color: Range<usize>,
    depth: Option<(TextureId, LoadOp<f32>, StoreOp)>,
    /// In `Storage::records`.
    record: Option<usize>,
    /// Filled by `compile`: in `Storage::subs` and `Storage::barriers`.
    subs: Range<usize>,
    barriers: Range<usize>,
    live: bool,
}

/// (resource, mip, layer).
type Sub = (usize, u32, u32);

/// Everything a graph keeps, as flat arrays reused from frame to frame.
#[derive(Default)]
struct Storage {
    resources: Vec<Resource>,
    passes: Vec<Pass>,
    uses: Vec<Use>,
    colors: Vec<(TextureId, LoadOp<[f64; 4]>, StoreOp)>,
    records: Records,
    /// Per pass, its uses merged per subresource, sorted.
    subs: Vec<(Sub, Use)>,
    /// Subresources still to be produced, while culling.
    needed: Vec<bool>,
    /// Per subresource: state, written by its last use, and whether any live pass used it.
    track: Vec<(ResourceState, bool, bool)>,
    raw: Vec<(Sub, ResourceState, ResourceState)>,
    barriers: Vec<Barrier>,
    final_barriers: Range<usize>,
    /// Per resource, the first and last live pass using it.
    lifetimes: Vec<Option<(usize, usize)>>,
    handles: Vec<Option<Handle>>,
    subresources: usize,
}

impl Storage {
    /// Empties the arrays and drops closures not run; keeps the capacity.
    fn clear(&mut self) {
        self.resources.clear();
        self.passes.clear();
        self.uses.clear();
        self.colors.clear();
        self.records.clear();
        self.subs.clear();
        self.barriers.clear();
        self.lifetimes.clear();
        self.handles.clear();
        self.subresources = 0;
    }
}

/// One frame's passes and resources. Build it, `compile` it, `execute` it.
pub struct RenderGraph<'a> {
    s: Storage,
    /// Closures borrowing for `'a` live in `s`; they may not be `Send`.
    _closures: PhantomData<(&'a (), *const ())>,
}

impl Default for RenderGraph<'_> {
    fn default() -> Self {
        Self::new()
    }
}

impl<'a> RenderGraph<'a> {
    pub fn new() -> Self {
        Self::with_storage(Storage::default())
    }

    fn with_storage(s: Storage) -> Self {
        RenderGraph {
            s,
            _closures: PhantomData,
        }
    }

    fn add(&mut self, name: Name, desc: Desc, import: Option<Import>) -> usize {
        let r = Resource {
            name,
            desc,
            import,
            first_sub: self.s.subresources,
        };
        let (mips, layers) = r.extent();
        self.s.subresources += (mips * layers) as usize;
        self.s.resources.push(r);
        self.s.resources.len() - 1
    }

    /// A buffer the graph allocates for this frame; its contents start undefined.
    pub fn create_buffer(&mut self, name: impl Into<Name>, desc: BufferDesc) -> BufferId {
        BufferId(self.add(name.into(), Desc::Buffer(desc), None))
    }

    /// A texture the graph allocates for this frame; its contents start undefined.
    pub fn create_texture(&mut self, name: impl Into<Name>, desc: TextureDesc) -> TextureId {
        TextureId(self.add(name.into(), Desc::Texture(desc), None))
    }

    /// An existing buffer in state `initial`; the graph leaves it in `final_state`. Writing it
    /// keeps a pass alive.
    pub fn import_buffer(
        &mut self,
        name: impl Into<Name>,
        handle: BufferHandle,
        desc: BufferDesc,
        initial: ResourceState,
        final_state: ResourceState,
    ) -> BufferId {
        let import = Import {
            handle: Handle::Buffer(handle),
            initial,
            final_state,
        };
        BufferId(self.add(name.into(), Desc::Buffer(desc), Some(import)))
    }

    /// An existing texture (every subresource in state `initial`), such as the swapchain image;
    /// the graph leaves every subresource in `final_state`. Writing it keeps a pass alive.
    pub fn import_texture(
        &mut self,
        name: impl Into<Name>,
        handle: TextureHandle,
        desc: TextureDesc,
        initial: ResourceState,
        final_state: ResourceState,
    ) -> TextureId {
        let import = Import {
            handle: Handle::Texture(handle),
            initial,
            final_state,
        };
        TextureId(self.add(name.into(), Desc::Texture(desc), Some(import)))
    }

    /// Passes run in the order they are added.
    pub fn add_pass(&mut self, name: impl Into<Name>, kind: PassKind) -> PassBuilder<'_, 'a> {
        let (uses, colors) = (self.s.uses.len(), self.s.colors.len());
        self.s.passes.push(Pass {
            name: name.into(),
            kind,
            side_effect: false,
            uses: uses..uses,
            color: colors..colors,
            depth: None,
            record: None,
            subs: 0..0,
            barriers: 0..0,
            live: false,
        });
        PassBuilder {
            s: &mut self.s,
            _closures: PhantomData,
        }
    }

    /// Validates the declarations, culls unused passes and derives barriers.
    pub fn compile(self) -> Result<CompiledGraph<'a>> {
        let mut s = self.s;
        s.compile()?;
        Ok(CompiledGraph {
            s,
            _closures: PhantomData,
        })
    }
}

impl Storage {
    fn compile(&mut self) -> Result<()> {
        // Normalize ranges and merge each pass's uses per subresource.
        self.subs.clear();
        for p in 0..self.passes.len() {
            let pass = self.passes[p].clone();
            if pass.kind != PassKind::Render && (!pass.color.is_empty() || pass.depth.is_some()) {
                return Err(RhiError::Validation(format!(
                    "pass '{}' has attachments but is not a render pass",
                    pass.name
                )));
            }
            let start = self.subs.len();
            for u in &mut self.uses[pass.uses.clone()] {
                let r = &self.resources[u.res];
                u.range = normalize(u.range, r.extent()).ok_or_else(|| {
                    RhiError::Validation(format!(
                        "pass '{}' uses subresources {:?} outside '{}'",
                        pass.name, u.range, r.name
                    ))
                })?;
                for (mip, layer) in subresources(u.range) {
                    self.subs.push(((u.res, mip, layer), *u));
                }
            }
            let subs = &mut self.subs[start..];
            subs.sort_unstable_by_key(|(k, _)| *k);
            // Merge runs of the same subresource in place.
            let mut n = 0;
            for i in 0..subs.len() {
                if n > 0 && subs[n - 1].0 == subs[i].0 {
                    let (merged, u) = (subs[n - 1].1, subs[i].1);
                    if merged.state != u.state {
                        return Err(RhiError::Validation(format!(
                            "pass '{}' uses '{}' as both {:?} and {:?}",
                            pass.name, self.resources[u.res].name, merged.state, u.state
                        )));
                    }
                    subs[n - 1].1.write |= u.write;
                    subs[n - 1].1.reads |= u.reads;
                } else {
                    subs[n] = subs[i];
                    n += 1;
                }
            }
            self.subs.truncate(start + n);
            self.passes[p].subs = start..start + n;
        }

        // Walk backwards: a pass lives if it has side effects, writes an imported resource, or
        // writes a subresource a later live pass reads.
        let Storage {
            resources,
            passes,
            subs,
            needed,
            track,
            raw,
            barriers,
            final_barriers,
            lifetimes,
            subresources: total,
            ..
        } = self;
        let flat = |(res, mip, layer): Sub| resources[res].sub(mip, layer);
        needed.clear();
        needed.resize(*total, false);
        for pass in passes.iter_mut().rev() {
            let subs = &subs[pass.subs.clone()];
            pass.live = pass.side_effect
                || subs
                    .iter()
                    .any(|(k, u)| u.write && (resources[k.0].import.is_some() || needed[flat(*k)]));
            if pass.live {
                for (k, u) in subs {
                    if u.write {
                        needed[flat(*k)] = false;
                    }
                }
                for (k, u) in subs {
                    if u.reads {
                        needed[flat(*k)] = true;
                    }
                }
            }
        }

        // Walk forwards: transition on a state change, and after any write so the next use sees it.
        track.clear();
        for r in resources.iter() {
            let (mips, layers) = r.extent();
            track.extend((0..mips * layers).map(|_| (r.initial(), false, false)));
        }
        barriers.clear();
        lifetimes.clear();
        lifetimes.resize(resources.len(), None);
        for (p, pass) in passes.iter_mut().enumerate() {
            if !pass.live {
                continue;
            }
            raw.clear();
            for (k, u) in &subs[pass.subs.clone()] {
                let t = &mut track[flat(*k)];
                if t.0 != u.state || t.1 {
                    raw.push((*k, t.0, u.state));
                }
                *t = (u.state, u.write, true);
                let life = &mut lifetimes[k.0];
                *life = Some((life.map_or(p, |l| l.0), p));
            }
            let start = barriers.len();
            merge(raw, barriers);
            pass.barriers = start..barriers.len();
        }
        raw.clear();
        for (res, r) in resources.iter().enumerate() {
            let Some(import) = &r.import else { continue };
            for (mip, layer) in subresources(normalize(TextureRange::ALL, r.extent()).unwrap()) {
                let t = track[r.sub(mip, layer)];
                if t.0 != import.final_state || t.1 {
                    raw.push(((res, mip, layer), t.0, import.final_state));
                }
            }
        }
        let start = barriers.len();
        merge(raw, barriers);
        *final_barriers = start..barriers.len();
        Ok(())
    }
}

/// Declares one pass's resource uses and its recording function.
pub struct PassBuilder<'g, 'a> {
    s: &'g mut Storage,
    _closures: PhantomData<&'a ()>,
}

const FIRST: TextureRange = TextureRange {
    base_mip: 0,
    mip_count: 1,
    base_layer: 0,
    layer_count: 1,
};

impl<'a> PassBuilder<'_, 'a> {
    fn pass(&mut self) -> &mut Pass {
        self.s.passes.last_mut().unwrap()
    }

    fn push(
        mut self,
        res: usize,
        range: TextureRange,
        state: ResourceState,
        write: bool,
        reads: bool,
    ) -> Self {
        self.s.uses.push(Use {
            res,
            range,
            state,
            write,
            reads,
        });
        self.pass().uses.end += 1;
        self
    }

    pub fn buffer(self, id: BufferId, access: Access) -> Self {
        let (state, write) = access.state(false);
        self.push(id.0, FIRST, state, write, true)
    }

    /// Every mip and layer of a texture.
    pub fn texture(self, id: TextureId, access: Access) -> Self {
        self.subresource(id, TextureRange::ALL, access)
    }

    /// Some mips and layers of a texture, such as one level of a mip chain.
    pub fn subresource(self, id: TextureId, range: TextureRange, access: Access) -> Self {
        let (state, write) = access.state(true);
        self.push(id.0, range, state, write, true)
    }

    /// Renders into mip 0, layer 0 of `id`. Only render passes have attachments.
    pub fn color_attachment(
        mut self,
        id: TextureId,
        load: LoadOp<[f64; 4]>,
        store: StoreOp,
    ) -> Self {
        self.s.colors.push((id, load, store));
        self.pass().color.end += 1;
        let reads = matches!(load, LoadOp::Load);
        self.push(id.0, FIRST, ResourceState::ColorTarget, true, reads)
    }

    /// Depth-tests against mip 0, layer 0 of `id`; `write: false` makes it read-only.
    pub fn depth_attachment(
        mut self,
        id: TextureId,
        load: LoadOp<f32>,
        store: StoreOp,
        write: bool,
    ) -> Self {
        self.pass().depth = Some((id, load, store));
        let state = if write {
            ResourceState::DepthWrite
        } else {
            ResourceState::DepthRead
        };
        let reads = !write || matches!(load, LoadOp::Load);
        self.push(id.0, FIRST, state, write, reads)
    }

    /// Keeps the pass even if nothing reads its outputs (debug readback, timestamps, ...).
    pub fn side_effect(mut self) -> Self {
        self.pass().side_effect = true;
        self
    }

    /// The function that records the pass's commands; it runs during `execute`.
    pub fn record(mut self, f: impl FnOnce(&mut PassContext) -> Result<()> + 'a) {
        let i = self.s.records.push(f);
        self.pass().record = Some(i);
    }
}

/// A graph with its passes ordered, culled and its barriers derived.
pub struct CompiledGraph<'a> {
    s: Storage,
    _closures: PhantomData<(&'a (), *const ())>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Barrier {
    res: usize,
    range: TextureRange,
    before: ResourceState,
    after: ResourceState,
}

/// Resolves `REMAINING` and checks bounds against `(mips, layers)`.
fn normalize(r: TextureRange, (mips, layers): (u32, u32)) -> Option<TextureRange> {
    let count = |base: u32, count: u32, total: u32| {
        let count = if count == TextureRange::REMAINING {
            total.checked_sub(base)?
        } else {
            count
        };
        (count > 0 && base.checked_add(count)? <= total).then_some(count)
    };
    Some(TextureRange {
        mip_count: count(r.base_mip, r.mip_count, mips)?,
        layer_count: count(r.base_layer, r.layer_count, layers)?,
        ..r
    })
}

fn subresources(r: TextureRange) -> impl Iterator<Item = (u32, u32)> {
    (r.base_mip..r.base_mip + r.mip_count)
        .flat_map(move |m| (r.base_layer..r.base_layer + r.layer_count).map(move |l| (m, l)))
}

/// Appends per-subresource transitions (sorted by resource, mip, layer) to `out` merged into
/// ranges: first runs of layers, then runs of mips with identical layer runs.
fn merge(raw: &[(Sub, ResourceState, ResourceState)], out: &mut Vec<Barrier>) {
    let start = out.len();
    for &((res, mip, layer), before, after) in raw {
        if let Some(b) = out[start..].last_mut()
            && (b.res, b.before, b.after, b.range.base_mip) == (res, before, after, mip)
            && b.range.base_layer + b.range.layer_count == layer
        {
            b.range.layer_count += 1;
            continue;
        }
        out.push(Barrier {
            res,
            range: TextureRange {
                base_mip: mip,
                mip_count: 1,
                base_layer: layer,
                layer_count: 1,
            },
            before,
            after,
        });
    }
    let mut n = start;
    for i in start..out.len() {
        let b = out[i];
        if n > start {
            let m = &mut out[n - 1];
            if (
                m.res,
                m.before,
                m.after,
                m.range.base_layer,
                m.range.layer_count,
            ) == (
                b.res,
                b.before,
                b.after,
                b.range.base_layer,
                b.range.layer_count,
            ) && m.range.base_mip + m.range.mip_count == b.range.base_mip
            {
                m.range.mip_count += 1;
                continue;
            }
        }
        out[n] = b;
        n += 1;
    }
    out.truncate(n);
}
