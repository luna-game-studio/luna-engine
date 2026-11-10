//! Split containers (`split`, `hsplit`, `vsplit`): the arranger is `UiSplit`; this file keeps
//! the bars' drag areas (one `dragger_<i>` part per bar), drags them with the pointer, keeps
//! the panes' sizes when panes come and go, and draws the bars.
//!
//! Before each layout `sync` adjusts the offsets of a split whose panes changed since the last
//! layout (Godot's desired sizes), grows the offsets to one per bar and keeps one drag area
//! per bar, last among the children. Layout places the drag areas with the panes; after it
//! `paint` draws each bar's background and, while hovered or dragged, its grabber.

use luna_ecs::{Component, Entity, Registry, component};
use luna_platform_module::{INPUT_CAUSE_AGENT, INPUT_MOUSE_BUTTON, INPUT_POINTER_MOVED};
use luna_platform_module::{INPUT_PRESSED, InputEvent};

use crate::draw::{DRAW_BLOB, DrawList};
use crate::layout::arrangers::split::{decode, encode, grabber, texture_size};
use crate::layout::arrangers::{Kid, Split, arranged, kid};
use crate::style::{DATA_CONSTANT, DATA_ICON, DATA_STYLEBOX, value};
use crate::*;

/// Blob of a `UiSplit` node, written by `luna.ui`: a flag (1 once a pane left) then the
/// panes as last laid out, little-endian `u64` entity bits.
pub const SPLIT_PANES_BLOB: &str = "luna-ui::split_panes";

/// Cursor shapes of the drag areas (Godot's `CURSOR_VSPLIT` and `CURSOR_HSPLIT`).
const CURSOR_VSPLIT: u8 = 14;
const CURSOR_HSPLIT: u8 = 15;

component! {
    /// The drag area of bar `index` of the split it is a part of. While `dragging`,
    /// `start_offset` is the bar's offset at the press and `from` the press along the axis in
    /// the split.
    #[derive(Default)]
    pub struct UiSplitDragger {
        pub index: u32,
        pub start_offset: i32,
        pub from: i32,
        pub dragging: bool,
    }
}

pub(crate) fn register(registry: &mut Registry) {
    registry.register::<UiSplit>();
    registry.register::<UiSplitDragger>();
    registry.register_blob(SPLIT_OFFSETS_BLOB);
    registry.register_blob(SPLIT_PANES_BLOB);
}

/// Defines the kinds `split`, `hsplit` and `vsplit` when they are missing.
pub(crate) fn define_kinds(registry: &mut Registry) {
    let vertical = UiSplit {
        vertical: true,
        ..UiSplit::default()
    };
    for (name, class, s) in [
        ("split", "SplitContainer", UiSplit::default()),
        ("hsplit", "HSplitContainer", UiSplit::default()),
        ("vsplit", "VSplitContainer", vertical),
    ] {
        if let Some(e) = kinds::define(registry, name, class) {
            let place = UiPlace {
                propagate_max: true,
                ..UiPlace::default()
            };
            let mouse = UiMouse {
                filter: MOUSE_PASS,
                ..UiMouse::default()
            };
            registry.insert(e, (s, place, mouse));
        }
    }
}

/// The theme items a split reads.
pub(crate) fn theme_items(registry: &Registry, e: Entity) -> Option<&'static [(u8, &'static str)]> {
    registry
        .get::<UiSplit>(e)
        .map(|_| -> &'static [(u8, &'static str)] {
            &[
                (DATA_CONSTANT, "separation"),
                (DATA_CONSTANT, "minimum_grab_thickness"),
                (DATA_CONSTANT, "autohide"),
                (DATA_ICON, "grabber"),
                (DATA_ICON, "h_grabber"),
                (DATA_ICON, "v_grabber"),
                (DATA_STYLEBOX, "split_bar_background"),
            ]
        })
}

fn split_of(registry: &Registry, e: Entity) -> Result<UiSplit, String> {
    registry
        .get::<UiSplit>(e)
        .copied()
        .ok_or_else(|| format!("entity {} is no split container", e.to_bits()))
}

/// The bar offsets of split `e` (Godot's `get_split_offsets`).
pub fn split_offsets(registry: &Registry, e: Entity) -> Vec<i32> {
    let id = registry.blob_id(SPLIT_OFFSETS_BLOB);
    decode(id.and_then(|id| registry.blob(e, id)))
}

fn write_offsets(registry: &mut Registry, e: Entity, offsets: &[i32]) {
    let id = registry.register_blob(SPLIT_OFFSETS_BLOB);
    let bytes = encode(offsets);
    if registry.blob(e, id) != Some(&bytes[..]) {
        registry.set_blob(e, id, bytes);
    }
}

/// Sets every bar offset of split `e`, unclamped; emits nothing.
pub fn set_split_offsets(
    registry: &mut Registry,
    e: Entity,
    offsets: &[i32],
) -> Result<(), String> {
    split_of(registry, e)?;
    write_offsets(registry, e, offsets);
    Ok(())
}

/// Sets the offset of bar `index` of split `e`, unclamped; emits nothing.
pub fn set_split_offset(
    registry: &mut Registry,
    e: Entity,
    index: usize,
    offset: i32,
) -> Result<(), String> {
    split_of(registry, e)?;
    let mut offsets = split_offsets(registry, e);
    let n = offsets.len();
    *offsets
        .get_mut(index)
        .ok_or_else(|| format!("split offset {index} is out of range (split has {n})"))? = offset;
    write_offsets(registry, e, &offsets);
    Ok(())
}

/// Rewrites every offset of split `e` to the position its bar reaches as last laid out, bar
/// `priority` placed first (Godot's `clamp_split_offset`); emits nothing.
pub fn clamp_split_offset(
    registry: &mut Registry,
    e: Entity,
    priority: usize,
) -> Result<(), String> {
    split_of(registry, e)?;
    let n = split_offsets(registry, e).len();
    if priority >= n {
        return Err(format!(
            "split offset {priority} is out of range (split has {n})"
        ));
    }
    clamp(registry, e, priority);
    Ok(())
}

/// Moves bar `index` of split `e` a tenth of the split's length toward the end (`steps` 1)
/// or the start (`steps` -1), then clamps (Godot's keyboard and accessibility steps); does
/// nothing while the split is collapsed, cannot be dragged or has fewer than two panes.
pub fn step_split_offset(
    registry: &mut Registry,
    e: Entity,
    index: usize,
    steps: i32,
) -> Result<(), String> {
    let s = split_of(registry, e)?;
    if s.collapsed || !s.dragging_enabled || arranged(registry, e).len() < 2 {
        return Ok(());
    }
    let len = registry
        .get::<UiRect>(e)
        .map_or(0.0, |r| r.size[s.vertical as usize]);
    let offset = split_offsets(registry, e).get(index).copied().unwrap_or(0);
    set_split_offset(
        registry,
        e,
        index,
        (offset as f32 + steps as f32 * len * 0.1) as i32,
    )?;
    clamp_split_offset(registry, e, index)
}

/// The drag areas of split `e`, one per bar in bar order (Godot's `get_drag_area_controls`).
pub fn split_draggers(registry: &Registry, e: Entity) -> Vec<Entity> {
    let mut ds: Vec<(u32, Entity)> = tree::children(registry, e)
        .into_iter()
        .filter_map(|c| registry.get::<UiSplitDragger>(c).map(|d| (d.index, c)))
        .collect();
    ds.sort_by_key(|d| d.0);
    ds.into_iter().map(|d| d.1).collect()
}

/// Handles UI action `action` (`ui_left`, `ui_right`, `ui_up`, `ui_down`) pressed on drag area
/// `dragger`: a step of its bar toward that side (left and right swap under RTL); returns
/// whether it took the action.
pub fn split_action(registry: &mut Registry, dragger: Entity, action: &str) -> bool {
    let Some(&UiSplitDragger { index, .. }) = registry.get::<UiSplitDragger>(dragger) else {
        return false;
    };
    let Some(e) = tree::parent(registry, dragger) else {
        return false;
    };
    let Ok(s) = split_of(registry, e) else {
        return false;
    };
    let rtl = is_rtl(registry, e);
    let steps = match (s.vertical, action) {
        (true, "ui_up") => -1,
        (true, "ui_down") => 1,
        (false, "ui_left") => {
            if rtl {
                1
            } else {
                -1
            }
        }
        (false, "ui_right") => {
            if rtl {
                -1
            } else {
                1
            }
        }
        _ => return false,
    };
    if s.collapsed || !s.dragging_enabled || arranged(registry, e).len() < 2 {
        return false;
    }
    step_split_offset(registry, e, index as usize, steps).is_ok()
}

/// A pressed key on focused drag area `dragger`: the first of `ui_left`, `ui_right`, `ui_up`,
/// `ui_down` it is an input of (`is`) steps the bar ([`split_action`]); returns whether it did.
pub(crate) fn key(
    registry: &mut Registry,
    dragger: Entity,
    is: &mut impl FnMut(&mut Registry, &str) -> bool,
) -> bool {
    if registry.get::<UiSplitDragger>(dragger).is_none() {
        return false;
    }
    let names = ["ui_left", "ui_right", "ui_up", "ui_down"];
    names
        .into_iter()
        .find(|n| is(registry, n))
        .is_some_and(|n| split_action(registry, dragger, n))
}

fn is_rtl(registry: &Registry, e: Entity) -> bool {
    registry
        .get::<UiGlobal>(e)
        .is_some_and(|g| g.flags & GLOBAL_RTL != 0)
}

/// Split `e` as last laid out: its arranger, panes and size.
fn laid_out(registry: &Registry, e: Entity, s: &UiSplit) -> (Split, Vec<Kid>, [f32; 2]) {
    let kids = arranged(registry, e)
        .iter()
        .map(|&k| kid(registry, k))
        .collect();
    let size = registry.get::<UiRect>(e).map_or([0.0; 2], |r| r.size);
    (Split::of(registry, e, s), kids, size)
}

/// Rewrites the offsets of split `e` to the bar positions reached with bar `priority` first.
fn clamp(registry: &mut Registry, e: Entity, priority: usize) {
    let Ok(s) = split_of(registry, e) else { return };
    let (split, kids, size) = laid_out(registry, e, &s);
    if kids.len() < 2 {
        return;
    }
    let len = size[split.axis()] as i32;
    let panes = split.panes(&kids);
    let defaults = split.defaults(len, &panes);
    let mut offsets = split.offsets.clone();
    split.positions(len, &panes, &defaults, &mut offsets, Some(priority), false);
    write_offsets(registry, e, &offsets);
}

/// The drag area of each bar of split `e` in its rect of `size`, for layout.
pub(crate) fn drag_areas(
    registry: &Registry,
    e: Entity,
    split: &Split,
    size: [f32; 2],
    rtl: bool,
    kids: &[Kid],
) -> Vec<(Entity, UiRect)> {
    let bars = split.bars(size, rtl, kids);
    let draggers = split_draggers(registry, e);
    draggers.into_iter().zip(bars).collect()
}

fn read_panes(registry: &Registry, e: Entity) -> Option<(bool, Vec<Entity>)> {
    let bytes = registry.blob(e, registry.blob_id(SPLIT_PANES_BLOB)?)?;
    let mut words = bytes
        .as_chunks::<8>()
        .0
        .iter()
        .map(|c| u64::from_le_bytes(*c));
    let removed = words.next().unwrap_or(0) != 0;
    Some((removed, words.filter_map(Entity::from_bits).collect()))
}

fn write_panes(registry: &mut Registry, e: Entity, removed: bool, panes: &[Entity]) {
    let id = registry.register_blob(SPLIT_PANES_BLOB);
    let words = std::iter::once(removed as u64).chain(panes.iter().map(|p| p.to_bits()));
    let bytes: Vec<u8> = words.flat_map(u64::to_le_bytes).collect();
    if registry.blob(e, id) != Some(&bytes[..]) {
        registry.set_blob(e, id, bytes);
    }
}

/// Keeps every split's offsets, panes and drag areas in step with its children.
pub(crate) fn sync(registry: &mut Registry) {
    // shortcut: every split is visited each frame; follow the hierarchy and visibility change
    // logs when splits are many.
    for (e, s) in all::<UiSplit>(registry) {
        if registry.get::<UiNode>(e).is_none() {
            continue;
        }
        let panes = arranged(registry, e);
        keep_pane_sizes(registry, e, &s, &panes);
        let mut offsets = split_offsets(registry, e);
        if panes.len() >= 2 && offsets.len() < panes.len() - 1 {
            offsets.resize(panes.len() - 1, 0);
            write_offsets(registry, e, &offsets);
        }
        update_draggers(registry, e, &s, panes.len());
    }
}

/// The pane that moved from `cur` toward `now` and where it goes.
fn moved(cur: &[Entity], now: &[Entity]) -> (Entity, usize) {
    let i = cur.iter().zip(now).position(|(a, b)| a != b).unwrap();
    let alone = |m: Entity, to: usize| {
        let mut c: Vec<Entity> = cur.iter().copied().filter(|&x| x != m).collect();
        c.insert(to, m);
        c == now
    };
    let to = now.iter().position(|&x| x == cur[i]).unwrap();
    if alone(cur[i], to) {
        (cur[i], to)
    } else {
        (now[i], i)
    }
}

/// When panes left, came or moved since the last layout, rewrites the offsets so the other
/// panes keep their sizes (with more than two panes, as Godot's desired sizes): a pane that
/// leaves gives its space to the others, one that comes asks for its current size, one that
/// moves takes its size along. Panes that come only do so once a pane has left.
fn keep_pane_sizes(registry: &mut Registry, e: Entity, s: &UiSplit, now: &[Entity]) {
    let Some((mut removed, old)) = read_panes(registry, e) else {
        write_panes(registry, e, false, now);
        return;
    };
    if old == now {
        return;
    }
    let split = Split::of(registry, e, s);
    let a = split.axis();
    let size = registry.get::<UiRect>(e).map_or([0.0; 2], |r| r.size);
    let len = size[a] as i32;
    let m = registry.get::<UiMeasure>(e).map_or(-1.0, |m| m.max[a]);
    let propagates = registry.get::<UiPlace>(e).is_some_and(|p| p.propagate_max);
    let max = (propagates && m >= 0.0).then_some(m);
    let panes_of = |registry: &Registry, list: &[Entity]| {
        let kids: Vec<Kid> = list.iter().map(|&k| kid(registry, k)).collect();
        split.panes(&kids)
    };
    let mut offsets = split.offsets.clone();
    let mut cur = old.clone();
    for r in old.iter().filter(|x| !now.contains(x)) {
        let idx = cur.iter().position(|x| x == r).unwrap();
        let defaults = split.defaults(len, &panes_of(registry, &cur));
        let want = (cur.len() > 2 && offsets.len() == defaults.len())
            .then(|| split.wanted_sizes(len, &defaults, &offsets));
        cur.remove(idx);
        removed = true;
        if let Some(mut want) = want.filter(|_| cur.len() > 1) {
            want.remove(idx);
            let panes = panes_of(registry, &cur);
            let defaults = split.defaults(len, &panes);
            offsets = split.offsets_for(size[a], &panes, &want, None, max, &defaults);
        }
    }
    let came: Vec<Entity> = now.iter().copied().filter(|x| !cur.contains(x)).collect();
    for n in came {
        let idx = now
            .iter()
            .take_while(|&&x| x != n)
            .filter(|x| cur.contains(x))
            .count();
        let defaults = split.defaults(len, &panes_of(registry, &cur));
        let want = (removed && cur.len() >= 2 && offsets.len() == defaults.len())
            .then(|| split.wanted_sizes(len, &defaults, &offsets));
        cur.insert(idx, n);
        if let Some(mut want) = want.filter(|_| cur.len() > 2) {
            let own = registry.get::<UiRect>(n).map_or(0.0, |r| r.size[a]);
            want.insert(idx, own as i32);
            let panes = panes_of(registry, &cur);
            let defaults = split.defaults(len, &panes);
            offsets = split.offsets_for(size[a], &panes, &want, Some(idx), max, &defaults);
        }
    }
    while cur != now {
        let (p, to) = moved(&cur, now);
        let from = cur.iter().position(|&x| x == p).unwrap();
        // Godot keeps the defaults of the order before the move.
        let defaults = split.defaults(len, &panes_of(registry, &cur));
        let want = (cur.len() > 2 && offsets.len() == defaults.len())
            .then(|| split.wanted_sizes(len, &defaults, &offsets));
        cur.remove(from);
        cur.insert(to, p);
        if let Some(mut want) = want {
            let w = want.remove(from);
            want.insert(to, w);
            let panes = panes_of(registry, &cur);
            offsets = split.offsets_for(size[a], &panes, &want, Some(to), max, &defaults);
        }
    }
    write_offsets(registry, e, &offsets);
    write_panes(registry, e, removed, now);
}

/// Writes `v` unless `e` holds it already.
fn set<T: Component + PartialEq>(registry: &mut Registry, e: Entity, v: T) {
    if registry.get::<T>(e) != Some(&v) {
        registry.insert(e, (v,));
    }
}

/// Ends the drag of drag area `d` of split `e`, with `drag_ended`.
fn stop(registry: &mut Registry, e: Entity, d: Entity, cause: u32) {
    let Some(&state) = registry.get::<UiSplitDragger>(d) else {
        return;
    };
    if state.dragging {
        set(
            registry,
            d,
            UiSplitDragger {
                dragging: false,
                ..state
            },
        );
        let ev = events::event(registry, "drag_ended", cause, e);
        events::emit(registry, ev, &[]);
    }
}

/// Keeps one drag area per bar (at least one), last among the children, shown, stopping the
/// mouse and with the split cursor while the split can be dragged.
fn update_draggers(registry: &mut Registry, e: Entity, s: &UiSplit, panes: usize) {
    let want = panes.saturating_sub(1).max(1);
    let mut ds = split_draggers(registry, e);
    while ds.len() > want {
        let d = ds.pop().unwrap();
        stop(registry, e, d, events::CAUSE_API);
        registry.despawn(d);
    }
    while ds.len() < want {
        let d = spawn(registry, "control", Some(e)).expect("a split is a node");
        registry.get_mut::<UiNode>(d).unwrap().flags |= NODE_PART;
        registry.get_mut::<UiFocus>(d).unwrap().mode = FOCUS_ACCESSIBILITY;
        registry.insert(d, (UiSplitDragger::default(),));
        ds.push(d);
    }
    if !tree::children(registry, e).ends_with(&ds) {
        for &d in &ds {
            registry
                .attach(d, e, None)
                .expect("a drag area attaches to its split");
        }
    }
    let shown = panes >= 2 && !s.collapsed;
    for (i, &d) in ds.iter().enumerate() {
        let part = registry.intern(&format!("dragger_{i}")).0;
        set(
            registry,
            d,
            UiPart {
                owner: Some(e),
                part,
            },
        );
        let state = *registry.get::<UiSplitDragger>(d).unwrap();
        set(
            registry,
            d,
            UiSplitDragger {
                index: i as u32,
                ..state
            },
        );
        if !shown || !s.dragging_enabled {
            stop(registry, e, d, events::CAUSE_API);
        }
        let canvas = *registry.get::<UiCanvas>(d).unwrap();
        set(
            registry,
            d,
            UiCanvas {
                visible: shown,
                ..canvas
            },
        );
        let draggable = !s.collapsed && s.dragging_enabled;
        let mouse = *registry.get::<UiMouse>(d).unwrap();
        set(
            registry,
            d,
            UiMouse {
                filter: if s.dragging_enabled {
                    MOUSE_STOP
                } else {
                    MOUSE_IGNORE
                },
                cursor: match (draggable, s.vertical) {
                    (false, _) => 0,
                    (true, true) => CURSOR_VSPLIT,
                    (true, false) => CURSOR_HSPLIT,
                },
                ..mouse
            },
        );
    }
}

/// Pointer input on drag area `d`: a left press starts dragging its bar (`drag_started`),
/// motion moves the bar (`dragged`, `i0` the clamped offset, `i1` the bar) and a release ends
/// the drag (`drag_ended`). Returns whether it took the event.
pub(crate) fn pointer(registry: &mut Registry, d: Entity, r: &InputEvent, at: [f32; 2]) -> bool {
    let Some(&state) = registry.get::<UiSplitDragger>(d) else {
        return false;
    };
    let Some(e) = tree::parent(registry, d) else {
        return false;
    };
    let Ok(s) = split_of(registry, e) else {
        return false;
    };
    if s.collapsed || !s.dragging_enabled || arranged(registry, e).len() < 2 {
        return false;
    }
    let cause = if r.cause == INPUT_CAUSE_AGENT {
        events::CAUSE_AGENT
    } else {
        events::CAUSE_POINTER
    };
    let a = s.vertical as usize;
    // The pointer in the split, in whole pixels.
    let local = input::local_point(registry, e, at).map(|p| p[a] as i32);
    let i = state.index as usize;
    match r.kind {
        INPUT_MOUSE_BUTTON if registry.symbol_name(luna_ecs::Symbol(r.code)) == Some("Left") => {
            if r.flags & INPUT_PRESSED != 0 {
                // To match what is shown, the offsets are clamped first.
                clamp(registry, e, 0);
                let ev = events::event(registry, "drag_started", cause, e);
                events::emit(registry, ev, &[]);
                set(
                    registry,
                    d,
                    UiSplitDragger {
                        dragging: true,
                        start_offset: split_offsets(registry, e).get(i).copied().unwrap_or(0),
                        from: local.unwrap_or(0),
                        ..state
                    },
                );
            } else {
                stop(registry, e, d, cause);
            }
            true
        }
        INPUT_POINTER_MOVED if state.dragging => {
            let moved = local.unwrap_or(state.from) - state.from;
            let moved = if !s.vertical && is_rtl(registry, e) {
                -moved
            } else {
                moved
            };
            if set_split_offset(registry, e, i, state.start_offset + moved).is_ok() {
                clamp(registry, e, i);
            }
            let mut ev = events::event(registry, "dragged", cause, e);
            ev.i = [
                split_offsets(registry, e).get(i).copied().unwrap_or(0) as i64,
                i as i64,
            ];
            events::emit(registry, ev, &[]);
            false
        }
        _ => false,
    }
}

/// Draws every drag area's bar: the split's `split_bar_background` box, and its grabber icon
/// centred on it while the area is hovered or dragged (always when the theme's `autohide` is
/// 0), unless `dragger_visibility` hides it or it does not fit across the split.
pub(crate) fn paint(registry: &mut Registry) {
    let id = registry.register_blob(DRAW_BLOB);
    for (d, state) in all::<UiSplitDragger>(registry) {
        let Some(e) = tree::parent(registry, d) else {
            continue;
        };
        let Ok(s) = split_of(registry, e) else {
            continue;
        };
        let split = Split::of(registry, e, &s);
        let area = registry.get::<UiRect>(d).map_or([0.0; 2], |r| r.size);
        let bar = split.bar_in_area(area, is_rtl(registry, e));
        let mut l = DrawList::new();
        if let Some(b) = value(registry, e, DATA_STYLEBOX, "split_bar_background").entity() {
            l.style_box(b, bar);
        }
        let hovered = registry
            .get::<UiState>(d)
            .is_some_and(|st| st.flags & STATE_HOVERED != 0);
        let autohide = value(registry, e, DATA_CONSTANT, "autohide").int() != 0;
        let icon = grabber(registry, e, s.vertical);
        if let Some(t) = icon.filter(|_| {
            s.dragger_visibility == DRAGGER_VISIBLE && (state.dragging || hovered || !autohide)
        }) {
            let ts = texture_size(registry, icon).map(|v| v as f32);
            let size = registry.get::<UiRect>(e).map_or([0.0; 2], |r| r.size);
            let cross = 1 - split.axis();
            let room = size[cross] - ts[cross];
            if room - (s.drag_area_margin_begin + s.drag_area_margin_end) as f32 > 0.0 {
                let at = [
                    bar[0] + (bar[2] - ts[0]) * 0.5,
                    bar[1] + (bar[3] - ts[1]) * 0.5,
                ];
                l.texture(t, at, [1.0; 4]);
            }
        }
        let bytes = l.to_bytes();
        if registry.blob(d, id) != Some(&bytes[..]) {
            registry.set_blob(d, id, bytes);
        }
    }
}
