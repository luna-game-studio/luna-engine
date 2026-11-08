//! Layout: the pre-order cache of each root and the pass that places every node.

pub mod place;

use luna_ecs::{ChangeCursor, Entity, World};

use crate::*;

/// One root's nodes in pre-order (parents before children, siblings in order).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PreOrder {
    pub entities: Vec<Entity>,
    pub depth: Vec<u32>,
    /// Index of the parent; `u32::MAX` for the root.
    pub parent: Vec<u32>,
    /// One past the last index of each node's subtree.
    pub end: Vec<u32>,
    /// Indices grouped by depth (pre-order within a depth); depth `d` is
    /// `by_level[level_start[d]..level_start[d + 1]]`.
    pub by_level: Vec<u32>,
    pub level_start: Vec<u32>,
}

impl PreOrder {
    pub fn build(world: &World, root: Entity) -> Self {
        let mut o = PreOrder::default();
        let mut stack = vec![(root, 0u32, u32::MAX)];
        while let Some((e, depth, parent)) = stack.pop() {
            let i = o.entities.len() as u32;
            o.entities.push(e);
            o.depth.push(depth);
            o.parent.push(parent);
            o.end.push(0);
            let kids = tree::children(world, e);
            stack.extend(kids.into_iter().rev().map(|c| (c, depth + 1, i)));
        }
        let n = o.entities.len();
        o.end = vec![n as u32; n];
        // A node's subtree ends where the next node at its depth or shallower starts.
        let mut open: Vec<usize> = Vec::new();
        for i in 0..n {
            while open.last().is_some_and(|&j| o.depth[j] >= o.depth[i]) {
                o.end[open.pop().unwrap()] = i as u32;
            }
            open.push(i);
        }
        let levels = o.depth.iter().max().map_or(0, |d| *d as usize + 1);
        o.level_start = vec![0; levels + 1];
        for &d in &o.depth {
            o.level_start[d as usize + 1] += 1;
        }
        for d in 0..levels {
            o.level_start[d + 1] += o.level_start[d];
        }
        let mut next = o.level_start.clone();
        o.by_level = vec![0; n];
        for (i, &d) in o.depth.iter().enumerate() {
            o.by_level[next[d as usize] as usize] = i as u32;
            next[d as usize] += 1;
        }
        o
    }
}

/// Roots: nodes with `UiRoot` and no parent.
pub(crate) fn roots(world: &mut World) -> Vec<Entity> {
    let roots = all::<UiRoot>(world);
    let roots = roots.into_iter().map(|(e, _)| e);
    roots
        .filter(|&e| world.get::<UiNode>(e).is_some_and(|n| n.parent.is_none()))
        .collect()
}

/// Lays out every root now: writes `UiMeasure`, `UiRect` and `UiGlobal` of every node under a
/// root (a node only writes what changed).
pub fn layout_now(world: &mut World) {
    let orders: Vec<PreOrder> = roots(world)
        .into_iter()
        .map(|r| PreOrder::build(world, r))
        .collect();
    pass(world, &orders);
}

/// The layout system's memory: pre-orders rebuilt when the tree or the set of roots changes.
pub(crate) struct Cache {
    nodes: ChangeCursor,
    roots: ChangeCursor,
    orders: Vec<PreOrder>,
    stale: bool,
}

impl Cache {
    pub fn new(world: &mut World) -> Self {
        let (n, r) = (world.register::<UiNode>(), world.register::<UiRoot>());
        Cache {
            nodes: world.track_changes(n),
            roots: world.track_changes(r),
            orders: Vec::new(),
            stale: true,
        }
    }

    pub fn run(&mut self, world: &mut World) {
        for c in [&mut self.nodes, &mut self.roots] {
            self.stale |= world.read_changes(c).is_none_or(|c| !c.is_empty());
        }
        if std::mem::take(&mut self.stale) {
            // shortcut: rebuilds every root on any tree change; rebuild only the changed
            // subtree when trees get large.
            self.orders = roots(world)
                .into_iter()
                .map(|r| PreOrder::build(world, r))
                .collect();
        }
        // shortcut: places every node each frame; the incremental measure / arrange passes
        // replace this.
        pass(world, &self.orders);
    }
}

/// What a node passes down to its children.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Ctx {
    pub rect: UiRect,
    pub max: [f32; 2],
    pub xform: [f32; 6],
    pub modulate: [f32; 4],
    pub z: i32,
    pub flags: u32,
    pub propagate: bool,
}

/// Settings every node's layout reads.
#[derive(Clone, Copy)]
pub(crate) struct Env {
    root_rtl: bool,
    locale_rtl: bool,
}

impl Env {
    pub fn new(world: &mut World) -> Self {
        let s = all::<UiSettings>(world).first().map(|(_, s)| *s);
        let s = s.unwrap_or(UiSettings::new(0));
        let locale = world.resource::<UiNames>().and_then(|n| n.name(s.locale));
        let locale_rtl = locale.is_some_and(is_locale_rtl);
        let root_rtl = match s.root_layout_direction {
            DIR_LTR => false,
            DIR_RTL => true,
            _ => locale_rtl,
        };
        Env {
            root_rtl,
            locale_rtl,
        }
    }

    fn rtl(&self, dir: u8, inherited: bool) -> bool {
        match dir {
            DIR_LOCALE => self.locale_rtl,
            DIR_LTR => false,
            DIR_RTL => true,
            _ => inherited,
        }
    }

    /// The context of a parent outside any root.
    pub fn detached(&self) -> Ctx {
        Ctx {
            rect: UiRect::default(),
            max: [-1.0; 2],
            xform: IDENTITY,
            modulate: [1.0; 4],
            z: 0,
            flags: GLOBAL_VISIBLE_IN_TREE | if self.root_rtl { GLOBAL_RTL } else { 0 },
            propagate: false,
        }
    }
}

/// Languages written right to left.
fn is_locale_rtl(locale: &str) -> bool {
    let lang = locale.split(['_', '-']).next().unwrap_or("");
    ["ar", "dv", "he", "fa", "ff", "ku", "ur"].contains(&lang)
}

fn place_of(world: &World, e: Entity) -> UiPlace {
    world.get::<UiPlace>(e).copied().unwrap_or_default()
}

/// The context of a root: its rect is its logical size.
pub(crate) fn root_ctx(world: &World, e: Entity, env: &Env) -> Ctx {
    let size = world.get::<UiRoot>(e).map_or([0.0; 2], |r| r.size);
    let p = place_of(world, e);
    let canvas = world.get::<UiCanvas>(e).copied().unwrap_or_default();
    let mut flags = if canvas.visible {
        GLOBAL_VISIBLE_IN_TREE
    } else {
        0
    };
    if env.rtl(p.layout_dir, env.root_rtl) {
        flags |= GLOBAL_RTL;
    }
    Ctx {
        rect: UiRect {
            position: [0.0; 2],
            size,
        },
        max: [-1.0; 2],
        xform: IDENTITY,
        modulate: world.get::<UiModulate>(e).map_or([1.0; 4], |m| m.color),
        z: canvas.z_index,
        flags,
        propagate: p.propagate_max,
    }
}

/// The smaller of two maximum sizes where a negative value is no maximum.
fn min_max(a: [f32; 2], b: [f32; 2]) -> [f32; 2] {
    std::array::from_fn(|i| match (a[i] < 0.0, b[i] < 0.0) {
        (true, _) => b[i].max(-1.0),
        (_, true) => a[i],
        _ => a[i].min(b[i]),
    })
}

/// Places `e` under `parent` (`root` for top-level nodes).
pub(crate) fn step(world: &World, e: Entity, parent: &Ctx, root: &Ctx, env: &Env) -> Ctx {
    let top = world
        .get::<UiNode>(e)
        .is_some_and(|n| n.flags & NODE_TOP_LEVEL != 0);
    let base = if top { root } else { parent };
    let p = place_of(world, e);
    let parent_max = if !top && parent.propagate {
        parent.max
    } else {
        [-1.0; 2]
    };
    let max = min_max(p.max_size, parent_max);
    let rtl = env.rtl(p.layout_dir, parent.flags & GLOBAL_RTL != 0);
    let rect = place::place(&p, p.min_size, max, base.rect.size, rtl);
    let canvas = world.get::<UiCanvas>(e).copied().unwrap_or_default();
    let color = world.get::<UiModulate>(e).map_or([1.0; 4], |m| m.color);
    let visible = canvas.visible && parent.flags & GLOBAL_VISIBLE_IN_TREE != 0;
    Ctx {
        rect,
        max,
        xform: mul(&base.xform, &local_xform(world, e, &rect)),
        modulate: std::array::from_fn(|i| parent.modulate[i] * color[i]),
        z: canvas.z_index + if canvas.z_relative { parent.z } else { 0 },
        flags: if visible { GLOBAL_VISIBLE_IN_TREE } else { 0 } | if rtl { GLOBAL_RTL } else { 0 },
        propagate: p.propagate_max,
    }
}

/// The context of `e` and of its parent (the root for top-level nodes), computed down from
/// the top of its tree.
pub(crate) fn current(world: &mut World, e: Entity) -> Result<(Ctx, Ctx), String> {
    tree::node(world, e)?;
    let env = Env::new(world);
    let mut path = vec![e];
    while let Some(p) = tree::parent(world, *path.last().unwrap()) {
        path.push(p);
    }
    let top = path.pop().unwrap();
    let mut parent = env.detached();
    let (mut ctx, root) = if world.get::<UiRoot>(top).is_some() {
        let r = root_ctx(world, top, &env);
        (r, r)
    } else {
        (step(world, top, &parent, &parent, &env), parent)
    };
    while let Some(x) = path.pop() {
        parent = ctx;
        ctx = step(world, x, &parent, &root, &env);
    }
    if world
        .get::<UiNode>(e)
        .is_some_and(|n| n.flags & NODE_TOP_LEVEL != 0)
    {
        parent = root;
    }
    Ok((ctx, parent))
}

fn write<T: luna_ecs::Component + PartialEq>(world: &mut World, e: Entity, v: T) {
    match world.get::<T>(e) {
        Some(old) if *old == v => {}
        Some(_) => *world.get_mut::<T>(e).unwrap() = v,
        None => {
            world.insert(e, (v,));
        }
    }
}

fn write_outputs(world: &mut World, e: Entity, c: &Ctx, min: [f32; 2]) {
    let measure = UiMeasure {
        min,
        desired: min,
        max: c.max,
    };
    let global = UiGlobal {
        xform: c.xform,
        modulate: c.modulate,
        z: c.z,
        clip: 0,
        flags: c.flags,
    };
    write(world, e, measure);
    write(world, e, c.rect);
    write(world, e, global);
}

fn pass(world: &mut World, orders: &[PreOrder]) {
    let env = Env::new(world);
    for o in orders {
        let Some(&root) = o.entities.first() else {
            continue;
        };
        if !world.contains(root) {
            continue;
        }
        let mut ctxs = Vec::with_capacity(o.entities.len());
        ctxs.push(root_ctx(world, root, &env));
        write_outputs(world, root, &ctxs[0], [0.0; 2]);
        for i in 1..o.entities.len() {
            let e = o.entities[i];
            let c = step(world, e, &ctxs[o.parent[i] as usize], &ctxs[0], &env);
            write_outputs(world, e, &c, place_of(world, e).min_size);
            ctxs.push(c);
        }
    }
}

/// `a` then `b` (`a * b`) for affines stored as x axis, y axis, origin.
pub fn mul(a: &[f32; 6], b: &[f32; 6]) -> [f32; 6] {
    let basis = |x: f32, y: f32| [a[0] * x + a[2] * y, a[1] * x + a[3] * y];
    let [b0, b1] = basis(b[0], b[1]);
    let [b2, b3] = basis(b[2], b[3]);
    let [o0, o1] = basis(b[4], b[5]);
    [b0, b1, b2, b3, o0 + a[4], o1 + a[5]]
}

/// Rotation and scale about `pivot`, then moved by `at`.
fn around(rotation: f32, scale: [f32; 2], pivot: [f32; 2], at: [f32; 2]) -> [f32; 6] {
    let (s, c) = rotation.sin_cos();
    let m = [c * scale[0], s * scale[0], -s * scale[1], c * scale[1]];
    let o = [
        at[0] + pivot[0] - (m[0] * pivot[0] + m[2] * pivot[1]),
        at[1] + pivot[1] - (m[1] * pivot[0] + m[3] * pivot[1]),
    ];
    [m[0], m[1], m[2], m[3], o[0], o[1]]
}

/// The node's transform in its parent: position, then rotation and scale about the pivot,
/// then an offset transform that is not visual only.
fn local_xform(world: &World, e: Entity, rect: &UiRect) -> [f32; 6] {
    let t = world.get::<UiTransform>(e).copied().unwrap_or_default();
    let size = rect.size;
    let pivot = std::array::from_fn(|i| t.pivot[i] + t.pivot_ratio[i] * size[i]);
    let m = around(t.rotation, t.scale, pivot, rect.position);
    match world.get::<UiOffsetTransform>(e) {
        Some(o) if !o.visual_only => {
            let pivot = std::array::from_fn(|i| o.pivot[i] + o.pivot_ratio[i] * size[i]);
            let at = std::array::from_fn(|i| o.position[i] + o.position_ratio[i] * size[i]);
            mul(&m, &around(o.rotation, o.scale, pivot, at))
        }
        _ => m,
    }
}
