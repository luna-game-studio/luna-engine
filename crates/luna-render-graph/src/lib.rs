//! Declarative per-frame render graph over `luna-rhi`.
//!
//! Passes declare the virtual resources they read and write. `compile` culls passes whose results
//! nobody uses and derives every barrier from the declared accesses; `execute` takes transient
//! resources from a `TransientPool`, records all live passes into one `CommandList` and submits it.

mod describe;
mod execute;

pub use execute::{PassContext, TransientPool};

use luna_rhi::*;
use std::collections::{BTreeMap, HashMap, HashSet};

/// A buffer of one `RenderGraph`, transient or imported.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct BufferId(usize);

/// A texture of one `RenderGraph`, transient or imported.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct TextureId(usize);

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

struct Import {
    handle: Handle,
    initial: ResourceState,
    final_state: ResourceState,
}

struct Resource {
    name: String,
    desc: Desc,
    import: Option<Import>,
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

type Record<'a> = Box<dyn FnOnce(&mut PassContext) -> Result<()> + 'a>;

struct Pass<'a> {
    name: String,
    kind: PassKind,
    side_effect: bool,
    uses: Vec<Use>,
    color: Vec<(TextureId, LoadOp<[f64; 4]>, StoreOp)>,
    depth: Option<(TextureId, LoadOp<f32>, StoreOp)>,
    record: Option<Record<'a>>,
}

/// One frame's passes and resources. Build it, `compile` it, `execute` it.
#[derive(Default)]
pub struct RenderGraph<'a> {
    resources: Vec<Resource>,
    passes: Vec<Pass<'a>>,
}

impl<'a> RenderGraph<'a> {
    pub fn new() -> Self {
        Self::default()
    }

    fn add(&mut self, name: &str, desc: Desc, import: Option<Import>) -> usize {
        self.resources.push(Resource {
            name: name.to_owned(),
            desc,
            import,
        });
        self.resources.len() - 1
    }

    /// A buffer the graph allocates for this frame; its contents start undefined.
    pub fn create_buffer(&mut self, name: &str, desc: BufferDesc) -> BufferId {
        BufferId(self.add(name, Desc::Buffer(desc), None))
    }

    /// A texture the graph allocates for this frame; its contents start undefined.
    pub fn create_texture(&mut self, name: &str, desc: TextureDesc) -> TextureId {
        TextureId(self.add(name, Desc::Texture(desc), None))
    }

    /// An existing buffer in state `initial`; the graph leaves it in `final_state`. Writing it
    /// keeps a pass alive.
    pub fn import_buffer(
        &mut self,
        name: &str,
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
        BufferId(self.add(name, Desc::Buffer(desc), Some(import)))
    }

    /// An existing texture (every subresource in state `initial`), such as the swapchain image;
    /// the graph leaves every subresource in `final_state`. Writing it keeps a pass alive.
    pub fn import_texture(
        &mut self,
        name: &str,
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
        TextureId(self.add(name, Desc::Texture(desc), Some(import)))
    }

    /// Passes run in the order they are added.
    pub fn add_pass(&mut self, name: &str, kind: PassKind) -> PassBuilder<'_, 'a> {
        self.passes.push(Pass {
            name: name.to_owned(),
            kind,
            side_effect: false,
            uses: vec![],
            color: vec![],
            depth: None,
            record: None,
        });
        PassBuilder {
            pass: self.passes.last_mut().unwrap(),
        }
    }

    /// Validates the declarations, culls unused passes and derives barriers.
    pub fn compile(self) -> Result<CompiledGraph<'a>> {
        let RenderGraph { resources, passes } = self;

        // Normalize ranges and merge each pass's uses per subresource.
        let mut subs: Vec<BTreeMap<Sub, Use>> = Vec::with_capacity(passes.len());
        let mut uses = Vec::with_capacity(passes.len());
        for pass in &passes {
            if pass.kind != PassKind::Render && (!pass.color.is_empty() || pass.depth.is_some()) {
                return Err(RhiError::Validation(format!(
                    "pass '{}' has attachments but is not a render pass",
                    pass.name
                )));
            }
            let mut map = BTreeMap::new();
            let mut normalized = vec![];
            for u in &pass.uses {
                let r = &resources[u.res];
                let range = normalize(u.range, r.extent()).ok_or_else(|| {
                    RhiError::Validation(format!(
                        "pass '{}' uses subresources {:?} outside '{}'",
                        pass.name, u.range, r.name
                    ))
                })?;
                let u = Use { range, ..*u };
                normalized.push(u);
                for (mip, layer) in subresources(range) {
                    let merged = map.entry((u.res, mip, layer)).or_insert(u);
                    if merged.state != u.state {
                        return Err(RhiError::Validation(format!(
                            "pass '{}' uses '{}' as both {:?} and {:?}",
                            pass.name, r.name, merged.state, u.state
                        )));
                    }
                    merged.write |= u.write;
                    merged.reads |= u.reads;
                }
            }
            subs.push(map);
            uses.push(normalized);
        }

        // Walk backwards: a pass lives if it has side effects, writes an imported resource, or
        // writes a subresource a later live pass reads.
        let mut live = vec![false; passes.len()];
        let mut needed: HashSet<Sub> = HashSet::new();
        for p in (0..passes.len()).rev() {
            live[p] = passes[p].side_effect
                || subs[p].iter().any(|(k, u)| {
                    u.write && (resources[k.0].import.is_some() || needed.contains(k))
                });
            if live[p] {
                for (k, u) in &subs[p] {
                    if u.write {
                        needed.remove(k);
                    }
                }
                for (k, u) in &subs[p] {
                    if u.reads {
                        needed.insert(*k);
                    }
                }
            }
        }

        // Walk forwards: transition on a state change, and after any write so the next use sees it.
        let mut track: HashMap<Sub, (ResourceState, bool)> = HashMap::new();
        let mut barriers = vec![vec![]; passes.len()];
        let mut lifetimes = vec![None; resources.len()];
        for p in (0..passes.len()).filter(|&p| live[p]) {
            let mut raw = vec![];
            for (k, u) in &subs[p] {
                let t = track.entry(*k).or_insert((resources[k.0].initial(), false));
                if t.0 != u.state || t.1 {
                    raw.push((*k, t.0, u.state));
                }
                *t = (u.state, u.write);
                let life: &mut Option<(usize, usize)> = &mut lifetimes[k.0];
                *life = Some((life.map_or(p, |l| l.0), p));
            }
            barriers[p] = merge(raw);
        }
        let mut raw = vec![];
        for (res, r) in resources.iter().enumerate() {
            let Some(import) = &r.import else { continue };
            for (mip, layer) in subresources(normalize(TextureRange::ALL, r.extent()).unwrap()) {
                let k = (res, mip, layer);
                let t = track.get(&k).copied().unwrap_or((import.initial, false));
                if t.0 != import.final_state || t.1 {
                    raw.push((k, t.0, import.final_state));
                }
            }
        }

        Ok(CompiledGraph {
            resources,
            passes,
            uses,
            live,
            barriers,
            final_barriers: merge(raw),
            lifetimes,
        })
    }
}

/// Declares one pass's resource uses and its recording function.
pub struct PassBuilder<'g, 'a> {
    pass: &'g mut Pass<'a>,
}

const FIRST: TextureRange = TextureRange {
    base_mip: 0,
    mip_count: 1,
    base_layer: 0,
    layer_count: 1,
};

impl<'a> PassBuilder<'_, 'a> {
    fn push(
        self,
        res: usize,
        range: TextureRange,
        state: ResourceState,
        write: bool,
        reads: bool,
    ) -> Self {
        self.pass.uses.push(Use {
            res,
            range,
            state,
            write,
            reads,
        });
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
    pub fn color_attachment(self, id: TextureId, load: LoadOp<[f64; 4]>, store: StoreOp) -> Self {
        self.pass.color.push((id, load, store));
        let reads = matches!(load, LoadOp::Load);
        self.push(id.0, FIRST, ResourceState::ColorTarget, true, reads)
    }

    /// Depth-tests against mip 0, layer 0 of `id`; `write: false` makes it read-only.
    pub fn depth_attachment(
        self,
        id: TextureId,
        load: LoadOp<f32>,
        store: StoreOp,
        write: bool,
    ) -> Self {
        self.pass.depth = Some((id, load, store));
        let state = if write {
            ResourceState::DepthWrite
        } else {
            ResourceState::DepthRead
        };
        let reads = !write || matches!(load, LoadOp::Load);
        self.push(id.0, FIRST, state, write, reads)
    }

    /// Keeps the pass even if nothing reads its outputs (debug readback, timestamps, ...).
    pub fn side_effect(self) -> Self {
        self.pass.side_effect = true;
        self
    }

    /// The function that records the pass's commands; it runs during `execute`.
    pub fn record(self, f: impl FnOnce(&mut PassContext) -> Result<()> + 'a) {
        self.pass.record = Some(Box::new(f));
    }
}

/// (resource, mip, layer).
type Sub = (usize, u32, u32);

/// A graph with its passes ordered, culled and its barriers derived.
pub struct CompiledGraph<'a> {
    resources: Vec<Resource>,
    passes: Vec<Pass<'a>>,
    /// Per pass, with concrete ranges.
    uses: Vec<Vec<Use>>,
    live: Vec<bool>,
    /// Per pass, recorded before it.
    barriers: Vec<Vec<Barrier>>,
    /// Recorded after the last pass, moving imported resources to their final states.
    final_barriers: Vec<Barrier>,
    /// Per resource, the first and last live pass using it.
    lifetimes: Vec<Option<(usize, usize)>>,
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

/// Merges per-subresource transitions (sorted by resource, mip, layer) into ranges: first runs of
/// layers, then runs of mips with identical layer runs.
fn merge(raw: Vec<(Sub, ResourceState, ResourceState)>) -> Vec<Barrier> {
    let mut out: Vec<Barrier> = vec![];
    for ((res, mip, layer), before, after) in raw {
        if let Some(b) = out.last_mut()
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
    let mut merged: Vec<Barrier> = vec![];
    for b in out {
        if let Some(m) = merged.last_mut()
            && (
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
            )
            && m.range.base_mip + m.range.mip_count == b.range.base_mip
        {
            m.range.mip_count += 1;
            continue;
        }
        merged.push(b);
    }
    merged
}
