//! Sub-viewport host (`sub_viewport_container`, Godot's `SubViewportContainer`): shows a root drawn
//! offscreen inside a node and routes the pointer and keys into it.
//!
//! The host's `root` is an offscreen UI root (shown through its `target` texture, input routed
//! into its tree) or a `GpuTexture` render target such as a camera's (only shown). Routing treats
//! a hosted root as hanging under its host: the hit test goes on into the root where the host
//! is hit, input bubbles from the root's nodes up to the host and its ancestors, the hover chain
//! holds both, and the pointer reaches the root's nodes through the host's transform (divided by
//! `shrink` when stretched). The cursor over a host is the root's to choose.

use std::collections::HashMap;

use luna_ecs::{Entity, Registry, component};
use luna_renderer::GpuTexture;

use crate::draw::DrawList;
use crate::layout::MeasureFn;
use crate::*;

component! {
    /// Shows `root` in the node (an offscreen UI root, or a `GpuTexture` render target) and
    /// routes input into it. With `stretch` the root is sized to the node's size divided by
    /// `shrink` (truncated, at least 1; a UI root's target texture follows at its scale) and
    /// drawn over the whole node, and pointer positions reach it divided by `shrink`; without
    /// it the root keeps its size, is drawn at that size from the node's top-left and gives the
    /// node its minimum size. With `mouse_target` drops during a drag land on the host instead
    /// of on the root's nodes.
    pub struct UiSubViewportHost {
        pub root: Option<Entity>,
        pub shrink: i32,
        pub stretch: bool,
        pub mouse_target: bool,
    }
}

impl Default for UiSubViewportHost {
    fn default() -> Self {
        UiSubViewportHost {
            root: None,
            shrink: 1,
            stretch: false,
            mouse_target: false,
        }
    }
}

pub(crate) fn register(registry: &mut Registry) {
    registry.register::<UiSubViewportHost>();
}

/// Defines the kind `sub_viewport_container` when it is missing: a container that passes the
/// mouse and takes the focus on click.
pub(crate) fn define_kinds(registry: &mut Registry) {
    if let Some(e) = kinds::define(registry, "sub_viewport_container", "SubViewportContainer") {
        let mouse = UiMouse {
            filter: MOUSE_PASS,
            ..UiMouse::default()
        };
        let focus = UiFocus {
            mode: FOCUS_CLICK,
            ..UiFocus::default()
        };
        let place = UiPlace {
            propagate_max: true,
            ..UiPlace::default()
        };
        registry.insert(e, (UiSubViewportHost::default(), mouse, focus, place));
    }
}

fn top(registry: &Registry, mut e: Entity) -> Entity {
    while let Some(p) = tree::parent(registry, e) {
        e = p;
    }
    e
}

/// The UI root host `h` routes into: its `root` when that is a UI root that does not hold the
/// host itself (directly or through other hosts).
pub(crate) fn hosted(registry: &Registry, h: Entity) -> Option<Entity> {
    let root = registry.get::<UiSubViewportHost>(h)?.root?;
    registry.get::<UiRoot>(root)?;
    registry.get::<UiNode>(root)?;
    let mut x = h;
    // A cycle of hosts showing each other routes nowhere.
    for _ in 0..16 {
        let t = top(registry, x);
        if t == root {
            return None;
        }
        match host_of(registry, t) {
            Some(next) => x = next,
            None => return Some(root),
        }
    }
    None
}

/// Shown root → the host showing it (the first found), a Registry resource rebuilt before routing
/// and layout.
pub(crate) static HOSTS: luna_app::Slot<Hosts> = luna_app::Slot::new();

#[derive(Default)]
pub(crate) struct Hosts(HashMap<Entity, Entity>);

/// Rebuilds the index of which host shows which root.
pub(crate) fn index(registry: &mut Registry) {
    let mut map = HashMap::new();
    for (e, h) in all::<UiSubViewportHost>(registry) {
        if let Some(r) = h.root
            && registry.get::<UiNode>(e).is_some()
        {
            map.entry(r).or_insert(e);
        }
    }
    HOSTS.put(registry, Hosts(map));
}

/// The host routing into UI root `root`.
pub(crate) fn host_of(registry: &Registry, root: Entity) -> Option<Entity> {
    registry.get::<UiRoot>(root)?;
    let h = *HOSTS.read(registry)?.0.get(&root)?;
    (registry.get::<UiSubViewportHost>(h)?.root == Some(root)).then_some(h)
}

/// The top of the outermost tree above `e`, through the hosts showing the roots on the way.
pub(crate) fn outermost(registry: &Registry, e: Entity) -> Entity {
    let mut t = top(registry, e);
    for _ in 0..16 {
        match host_of(registry, t).filter(|&h| hosted(registry, h).is_some()) {
            Some(h) => t = top(registry, h),
            None => break,
        }
    }
    t
}

/// The host of the root of `e`'s tree.
pub(crate) fn tree_host(registry: &Registry, e: Entity) -> Option<Entity> {
    host_of(registry, top(registry, e))
}

fn scale_of(h: &UiSubViewportHost) -> f32 {
    if h.stretch {
        h.shrink.max(1) as f32
    } else {
        1.0
    }
}

/// Point `p` of host `h`'s root in the units of the root it hosts.
fn inner(registry: &Registry, h: Entity, p: [f32; 2]) -> [f32; 2] {
    let s = registry.get::<UiSubViewportHost>(h).map_or(1.0, scale_of);
    input::local_point(registry, h, p).map_or([f32::INFINITY; 2], |[x, y]| [x / s, y / s])
}

/// Point `q` of the root host `h` shows in the units of the host's root.
fn outer(registry: &Registry, h: Entity, q: [f32; 2]) -> [f32; 2] {
    let s = registry.get::<UiSubViewportHost>(h).map_or(1.0, scale_of);
    let [a, b, c, d, x, y] = registry.get::<UiGlobal>(h).map_or(IDENTITY, |g| g.xform);
    let [u, v] = [q[0] * s, q[1] * s];
    [a * u + c * v + x, b * u + d * v + y]
}

/// Point `p` in the units of the outermost root above `e` (through hosts) in the units of the
/// root of `e`'s tree.
pub(crate) fn into(registry: &Registry, e: Entity, p: [f32; 2]) -> [f32; 2] {
    match tree_host(registry, e) {
        Some(h) if hosted(registry, h).is_some() => {
            let p = into(registry, h, p);
            inner(registry, h, p)
        }
        _ => p,
    }
}

/// The host of the root of `e`'s tree, and point `q` of that root in the units of the host's
/// root.
pub(crate) fn out_of(registry: &Registry, e: Entity, q: [f32; 2]) -> Option<(Entity, [f32; 2])> {
    let h = tree_host(registry, e)?;
    hosted(registry, h)?;
    Some((h, outer(registry, h, q)))
}

/// The node under `p` (in the units of host `h`'s root) in the root `h` routes into.
pub(crate) fn find(registry: &mut Registry, h: Entity, p: [f32; 2]) -> Option<Entity> {
    let root = hosted(registry, h)?;
    input::find_in_root(registry, root, inner(registry, h, p))
}

/// Where a drop over `under` lands: the outermost host with `mouse_target` above it, else
/// `under`.
pub(crate) fn drop_node(registry: &Registry, under: Entity) -> Entity {
    let mut on = under;
    let mut x = under;
    while let Some(h) = tree_host(registry, x) {
        if registry
            .get::<UiSubViewportHost>(h)
            .is_some_and(|s| s.mouse_target)
        {
            on = h;
        }
        x = h;
    }
    on
}

/// The UI roots hosts route into.
pub(crate) fn roots(registry: &mut Registry) -> Vec<Entity> {
    let hosts = all::<UiSubViewportHost>(registry);
    hosts
        .into_iter()
        .filter_map(|(e, _)| hosted(registry, e))
        .collect()
}

/// The visible hosts in the tree of `root`, with the roots they route into, last in tree order
/// first (Godot hands unhandled keys to sub-viewports in reverse tree order).
pub(crate) fn hosts_in(registry: &Registry, root: Entity) -> Vec<(Entity, Entity)> {
    let mut out = vec![];
    let mut stack = tree::children(registry, root);
    stack.reverse();
    while let Some(e) = stack.pop() {
        if registry.get::<UiCanvas>(e).is_some_and(|c| !c.visible) {
            continue;
        }
        if let Some(r) = hosted(registry, e) {
            out.push((e, r));
        }
        stack.extend(tree::children(registry, e).into_iter().rev());
    }
    out.reverse();
    out
}

/// The texture host `e` shows and its size in the host's units: a UI root's target at the
/// root's size, or a render target at its size in texels.
fn shown(registry: &Registry, e: Entity) -> Option<(Entity, [f32; 2])> {
    let root = registry.get::<UiSubViewportHost>(e)?.root?;
    if let Some(r) = registry.get::<UiRoot>(root) {
        return Some((r.target?, r.size));
    }
    let t = registry.get::<GpuTexture>(root)?;
    Some((root, [t.width as f32, t.height as f32]))
}

pub(crate) fn measure_fn(registry: &Registry, e: Entity) -> Option<MeasureFn> {
    registry.get::<UiSubViewportHost>(e).map(|_| MeasureFn {
        min: measure,
        height_for_width: false,
    })
}

/// Godot's minimum: none when stretched, else the size of what the host shows.
fn measure(registry: &Registry, e: Entity, _width: f32) -> [f32; 2] {
    let stretch = registry
        .get::<UiSubViewportHost>(e)
        .is_some_and(|h| h.stretch);
    if stretch {
        return [0.0; 2];
    }
    shown(registry, e).map_or([0.0; 2], |(_, size)| size)
}

/// Before layout: a host whose shown size changed since it was measured is measured again.
pub(crate) fn sync(registry: &mut Registry) {
    index(registry);
    for (e, h) in all::<UiSubViewportHost>(registry) {
        let (Some(m), Some(p)) = (registry.get::<UiMeasure>(e), registry.get::<UiPlace>(e)) else {
            continue;
        };
        let size = measure(registry, e, 0.0);
        let min = [size[0].max(p.min_size[0]), size[1].max(p.min_size[1])];
        // shortcut: a host with a maximum below its root's size is measured every frame.
        if !h.stretch && m.min != min {
            registry.get_mut::<UiSubViewportHost>(e);
        }
    }
}

/// After layout: stretched hosts size what they show to their own size divided by `shrink`.
/// Returns whether a UI root changed size (it is laid out again in the frame).
pub(crate) fn after_layout(registry: &mut Registry) -> bool {
    let mut resized = false;
    for (e, h) in all::<UiSubViewportHost>(registry) {
        let (Some(root), true) = (h.root, h.stretch) else {
            continue;
        };
        let rect = registry.get::<UiRect>(e).map_or([0.0; 2], |r| r.size);
        let s = scale_of(&h);
        let size = rect.map(|v| (v / s).floor().max(1.0));
        if let Some(r) = registry.get::<UiRoot>(root).copied() {
            if r.size != size {
                registry.get_mut::<UiRoot>(root).unwrap().size = size;
                resized = true;
            }
            let px = size.map(|v| (v * r.scale).round() as u32);
            if let Some(t) = r.target {
                resize(registry, t, px);
            }
        } else {
            resize(registry, root, size.map(|v| v as u32));
        }
    }
    resized
}

fn resize(registry: &mut Registry, t: Entity, [width, height]: [u32; 2]) {
    if let Some(g) = registry.get::<GpuTexture>(t)
        && (g.width, g.height) != (width, height)
    {
        let g = registry.get_mut::<GpuTexture>(t).unwrap();
        (g.width, g.height) = (width, height);
    }
}

pub(crate) fn draws(registry: &Registry, e: Entity) -> bool {
    registry.get::<UiSubViewportHost>(e).is_some()
}

/// The texture of what the host shows: over the whole node when stretched, else at its size.
pub(crate) fn drawing(registry: &Registry, e: Entity) -> Vec<u8> {
    let (Some(h), Some((texture, size))) =
        (registry.get::<UiSubViewportHost>(e), shown(registry, e))
    else {
        return vec![];
    };
    let size = if h.stretch {
        registry.get::<UiRect>(e).map_or([0.0; 2], |r| r.size)
    } else {
        size
    };
    let mut l = DrawList::new();
    l.texture_rect(
        texture,
        [0.0, 0.0, size[0], size[1]],
        false,
        [1.0; 4],
        false,
    );
    l.to_bytes()
}
