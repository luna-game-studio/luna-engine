//! Layout: each root's nodes in pre-order, measured bottom-up and arranged top-down by depth
//! level, only where a change log says something changed.
//!
//! A frame's pass, per root:
//! 1. **Maximum**, top-down: the combined maximum of nodes whose placement or parent changed.
//! 2. **Measure**, bottom-up: a dirty node's content minimum (its kind's measure function and its
//!    arranger over its children), combined with its custom minimum; a changed measure dirties
//!    the parent.
//! 3. **Arrange**, top-down: the root rect, placement or the parent arranger's slot, then
//!    `UiGlobal`; a node whose size changed re-places its children.
//! 4. **Height for width**: kinds whose height depends on their width are measured again at the
//!    width they got, and 1–3 repeat, at most 4 rounds a frame.
//!
//! Within a level, nodes are computed in parallel (64 or more of them, native only) and written
//! back in pre-order, so results and events do not depend on the thread count.

pub mod arrangers;
pub mod fit;
pub mod place;

use std::collections::HashMap;

use arrangers::{Arranger, Me, arranged, kid, min_max};
use luna_ecs::{ChangeCursor, ChangeFeed, Component, Entity, Hierarchy, Registry};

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
    /// Indices of the top-level nodes (placed against the root).
    pub top_level: Vec<u32>,
}

impl PreOrder {
    pub fn build(registry: &Registry, root: Entity) -> Self {
        let mut o = PreOrder::default();
        let mut stack = vec![(root, 0u32, u32::MAX)];
        while let Some((e, depth, parent)) = stack.pop() {
            let i = o.entities.len() as u32;
            if i > 0
                && registry
                    .get::<UiNode>(e)
                    .is_some_and(|n| n.flags & NODE_TOP_LEVEL != 0)
            {
                o.top_level.push(i);
            }
            o.entities.push(e);
            o.depth.push(depth);
            o.parent.push(parent);
            let kids = tree::children(registry, e);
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

    pub fn levels(&self) -> usize {
        self.level_start.len().saturating_sub(1)
    }

    pub fn level(&self, d: usize) -> &[u32] {
        &self.by_level[self.level_start[d] as usize..self.level_start[d + 1] as usize]
    }

    /// The indices of the children of `i`, in order.
    pub fn children(&self, i: u32) -> impl Iterator<Item = u32> + '_ {
        let mut j = i + 1;
        std::iter::from_fn(move || {
            (j < self.end[i as usize]).then(|| {
                let c = j;
                j = self.end[j as usize];
                c
            })
        })
    }
}

/// Whether `e` is a root: a node with `UiRoot` and no UI parent.
fn is_root(registry: &Registry, e: Entity) -> bool {
    registry.get::<UiRoot>(e).is_some()
        && registry.get::<UiNode>(e).is_some()
        && tree::parent(registry, e).is_none()
}

/// Roots: nodes with `UiRoot` and no UI parent.
pub(crate) fn roots(registry: &mut Registry) -> Vec<Entity> {
    let roots = all::<UiRoot>(registry);
    let roots = roots.into_iter().map(|(e, _)| e);
    roots
        .filter(|&e| registry.get::<UiNode>(e).is_some() && tree::parent(registry, e).is_none())
        .collect()
}

/// A kind's own content minimum at the node's current width (`min`); with `height_for_width`
/// the node is measured again whenever its width changes.
#[derive(Clone, Copy, Debug)]
pub struct MeasureFn {
    pub min: fn(&Registry, Entity, f32) -> [f32; 2],
    pub height_for_width: bool,
}

/// Measure functions added to the module, by kind symbol.
pub(crate) type Measures = HashMap<u32, MeasureFn>;

/// The measure function of node `e`: one added for its kind, else the built-in one of its
/// components (a `UiLabel` measures its text).
fn measure_fn(registry: &Registry, e: Entity, added: &Measures) -> Option<MeasureFn> {
    let kind = registry.get::<UiKind>(e).map_or(0, |k| k.kind);
    added
        .get(&kind)
        .copied()
        .or_else(|| widgets::button::measure_fn(registry, e))
        .or_else(|| widgets::menu::measure_fn(registry, e))
        .or_else(|| widgets::item_list::measure_fn(registry, e))
        .or_else(|| widgets::rich_text::measure_fn(registry, e))
        .or_else(|| widgets::tree_view::measure_fn(registry, e))
        .or_else(|| {
            registry.get::<text::UiLabel>(e).map(|l| MeasureFn {
                min: widgets::label::measure,
                // Lines break at the width only when they wrap.
                height_for_width: l.autowrap != text::AUTOWRAP_OFF,
            })
        })
        .or_else(|| widgets::visuals::measure_fn(registry, e))
        .or_else(|| widgets::range::measure_fn(registry, e))
        .or_else(|| widgets::line_edit::measure_fn(registry, e))
        .or_else(|| widgets::text_edit::view::measure_fn(registry, e))
        .or_else(|| widgets::spin_box::measure_fn(registry, e))
        .or_else(|| widgets::subviewport::measure_fn(registry, e))
        .or_else(|| widgets::video::measure_fn(registry, e))
}

/// Layout counters of the last frame (`rounds_overflow` counts every frame so far), a Registry
/// resource.
pub(crate) static LAYOUT_STATS: luna_app::Slot<UiLayoutStats> = luna_app::Slot::new();

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct UiLayoutStats {
    pub nodes: u32,
    pub measured: u32,
    pub arranged: u32,
    /// Measure and arrange rounds run (more than one when heights followed widths).
    pub rounds: u32,
    /// Frames that still had height-for-width work after 4 rounds; it finishes next frame.
    pub rounds_overflow: u64,
    pub measure_ms: f32,
    pub arrange_ms: f32,
    /// Text paragraphs shaped (not found in the shaped-paragraph cache).
    pub shaped_paragraphs: u32,
    /// Nodes in the pre-orders rebuilt because their root's tree changed.
    pub rebuilt: u32,
}

/// The content minimum of a node: its built-in measure and its arranger over its children, as
/// last measured, without the custom minimum.
pub fn content_min(registry: &Registry, e: Entity) -> [f32; 2] {
    measure(registry, e, &Measures::new()).0
}

/// The arranger of `e`'s parent and the slot it gives `e`, when that arranger places `e`.
pub fn slot_of(registry: &Registry, e: Entity) -> Option<(Arranger, UiRect)> {
    let pe = tree::parent(registry, e)?;
    let a = Arranger::of(registry, pe)?;
    let kids = arranged(registry, pe);
    let at = kids.iter().position(|&k| k == e)?;
    let ks: Vec<_> = kids.iter().map(|&k| kid(registry, k)).collect();
    let size = registry.get::<UiRect>(pe).map_or([0.0; 2], |r| r.size);
    let me = me_of(registry, pe);
    let slot = a.sort(size, &me, &ks)[at].0;
    Some((a, slot))
}

/// What an arranger reads of the node `e` it arranges, as last laid out.
fn me_of(registry: &Registry, e: Entity) -> Me {
    Me {
        max: measure_of(registry, e).max,
        propagate_max: place_of(registry, e).propagate_max,
        rtl: registry
            .get::<UiGlobal>(e)
            .is_some_and(|g| g.flags & GLOBAL_RTL != 0),
    }
}

/// The maximum each child of `e` gets from it (none for top-level children). An arranger
/// gives its children their sorted maximums, its other children its inner maximum.
fn kid_maxes(registry: &Registry, e: Entity) -> luna_ecs::EntityMap<[f32; 2]> {
    let me = me_of(registry, e);
    let mut out = luna_ecs::EntityMap::default();
    let inner = match Arranger::of(registry, e) {
        Some(a) => {
            let kids = arranged(registry, e);
            let ks: Vec<_> = kids.iter().map(|&k| kid(registry, k)).collect();
            let size = registry.get::<UiRect>(e).map_or([0.0; 2], |r| r.size);
            let sorted = a.sort(size, &me, &ks).into_iter().map(|(_, m)| m);
            out.extend(kids.into_iter().zip(sorted));
            a.inner_max(&me)
        }
        None if me.propagate_max => me.max,
        None => [-1.0; 2],
    };
    for k in tree::children(registry, e) {
        let m = if is_top(registry, k) {
            [-1.0; 2]
        } else {
            inner
        };
        out.entry(k).or_insert(m);
    }
    out
}

// What a node redoes this frame.
const MAX: u8 = 1;
const MEASURE: u8 = 2;
const PLACE: u8 = 4;
const GLOBAL: u8 = 8;
const SORT: u8 = 16;
const ALL: u8 = 31;

/// What a logged change dirties.
#[derive(Clone, Copy)]
enum Source {
    Tree,
    Root,
    Place,
    Canvas,
    Visual,
    Arranger,
    Kind,
    Everything,
}

struct Tree {
    o: PreOrder,
    flags: Vec<u8>,
    /// Per node, as of its last measure: whether its height follows its width.
    hfw: Vec<bool>,
}

/// Where a node's rect stood when the frame's layout first touched it.
struct Touch {
    start: UiRect,
    sorted: bool,
}

/// The module cache of `luna.ui`, rebuilt from the Registry when the module loads: the layout's
/// change-log cursors, the pre-order of each root and the nodes still dirty, the resolved-style
/// cursors, the coalesced events of the frame and the added measure functions.
pub(crate) struct Cache {
    logs: Vec<(ChangeCursor, Source)>,
    trees: Vec<Tree>,
    index: luna_ecs::EntityMap<(u32, u32)>,
    rebuild: bool,
    full: bool,
    dirty: bool,
    /// Nodes left over when a frame ran out of rounds, with what they redo.
    carry: Vec<(Entity, u8)>,
    /// Where the `UiKind` log was read to turn requested kinds into nodes.
    kinds: ChangeFeed,
    /// Whether the active language was written right to left at the last pass.
    language_rtl: bool,
    styles: style::Styles,
    pub events: events::Pending,
    measures: Measures,
}

fn track<T: Component>(registry: &mut Registry, src: Source) -> (ChangeCursor, Source) {
    let id = registry.register::<T>();
    (registry.track_changes(id), src)
}

fn track_blob(registry: &mut Registry, name: &str, src: Source) -> (ChangeCursor, Source) {
    let id = registry.register_blob(name);
    (registry.track_blob_changes(id), src)
}

impl Cache {
    pub fn new(registry: &mut Registry, measures: Measures) -> Self {
        let logs = vec![
            track::<UiNode>(registry, Source::Tree),
            track::<Hierarchy>(registry, Source::Tree),
            track::<UiRoot>(registry, Source::Root),
            track::<overlay::UiWindow>(registry, Source::Root),
            track::<overlay::UiContentScale>(registry, Source::Root),
            track::<UiPlace>(registry, Source::Place),
            track::<UiCanvas>(registry, Source::Canvas),
            track::<UiTransform>(registry, Source::Visual),
            track::<UiOffsetTransform>(registry, Source::Visual),
            track::<UiModulate>(registry, Source::Visual),
            track::<UiBox>(registry, Source::Arranger),
            track::<UiCenter>(registry, Source::Arranger),
            track::<arrangers::UiPanelBox>(registry, Source::Arranger),
            track::<arrangers::UiMargin>(registry, Source::Arranger),
            track::<arrangers::UiAspect>(registry, Source::Arranger),
            track::<arrangers::UiGrid>(registry, Source::Arranger),
            track::<arrangers::UiFlow>(registry, Source::Arranger),
            track::<arrangers::UiSplit>(registry, Source::Arranger),
            track::<widgets::foldable::UiFoldable>(registry, Source::Arranger),
            track::<widgets::dialog::UiDialog>(registry, Source::Arranger),
            track::<widgets::line_edit::UiLineEdit>(registry, Source::Kind),
            track::<widgets::line_edit::UiTextEdit>(registry, Source::Kind),
            track::<widgets::spin_box::UiSpinBox>(registry, Source::Kind),
            track::<widgets::tabs::UiTabBar>(registry, Source::Arranger),
            track::<widgets::tabs::UiTabBarState>(registry, Source::Arranger),
            track::<widgets::tab_container::UiTabContainer>(registry, Source::Arranger),
            track::<widgets::tabs::UiTab>(registry, Source::Canvas),
            track::<widgets::menu::UiMenu>(registry, Source::Arranger),
            track::<widgets::menu::UiMenuItem>(registry, Source::Kind),
            track::<widgets::menu_button::UiOptionButton>(registry, Source::Kind),
            track::<widgets::scroll::UiScroll>(registry, Source::Arranger),
            track::<widgets::item_list::UiItemList>(registry, Source::Arranger),
            track::<widgets::item_list::UiListItem>(registry, Source::Kind),
            track::<widgets::tree::UiTree>(registry, Source::Kind),
            track::<widgets::graph::UiGraphEdit>(registry, Source::Arranger),
            // An element's offset and size place it in its graph edit.
            track::<widgets::graph::UiGraphElement>(registry, Source::Place),
            track::<widgets::graph_node::UiGraphNode>(registry, Source::Arranger),
            track_blob(registry, widgets::graph_node::SLOTS_BLOB, Source::Arranger),
            track_blob(registry, arrangers::SPLIT_OFFSETS_BLOB, Source::Arranger),
            // A node's resolved theme items: separations, fonts, style boxes.
            track_blob(registry, style::RESOLVED_BLOB, Source::Arranger),
            // shortcut: any style box change relayouts everything; dirty only the nodes whose
            // resolved style holds the box when themes get large.
            track::<style::UiStyleBoxEmpty>(registry, Source::Everything),
            track::<style::UiStyleBoxFlat>(registry, Source::Everything),
            track::<style::UiStyleBoxTexture>(registry, Source::Everything),
            track::<style::UiStyleBoxLine>(registry, Source::Everything),
            track::<UiKind>(registry, Source::Kind),
            track::<UiSettings>(registry, Source::Everything),
            track::<text::UiLabel>(registry, Source::Kind),
            // A binding whose text changed is measured again.
            track::<text::UiText>(registry, Source::Kind),
            track::<widgets::visuals::UiSeparator>(registry, Source::Kind),
            track::<widgets::visuals::UiNinePatch>(registry, Source::Kind),
            track::<widgets::visuals::UiTextureRect>(registry, Source::Kind),
            track::<widgets::range::UiSlider>(registry, Source::Kind),
            track::<widgets::subviewport::UiSubViewportHost>(registry, Source::Kind),
            track::<widgets::video::UiVideo>(registry, Source::Kind),
            track::<widgets::rich_text::UiRichText>(registry, Source::Kind),
            track::<widgets::range::UiScrollBar>(registry, Source::Kind),
            track::<widgets::range::UiProgress>(registry, Source::Kind),
            track::<widgets::range::UiTextureProgress>(registry, Source::Kind),
            // A button's state picks the style box its minimum holds.
            track::<widgets::button::UiPressable>(registry, Source::Kind),
            track::<widgets::button::UiButton>(registry, Source::Kind),
            track::<widgets::button::UiCheck>(registry, Source::Kind),
            track::<widgets::button::UiLink>(registry, Source::Kind),
            track::<widgets::button::UiTextureButton>(registry, Source::Kind),
            // shortcut: a texture's size relayouts everything; dirty only its texture rects
            // when textures change often.
            track::<draw::UiTexture>(registry, Source::Everything),
            track_blob(registry, text::TEXT_BLOB, Source::Kind),
            track_blob(registry, text::TAB_STOPS_BLOB, Source::Kind),
            // Fonts reach any text node; unchanged paragraphs stay shaped.
            track::<text::UiLabelSettings>(registry, Source::Everything),
            track::<text::UiFont>(registry, Source::Everything),
            track_blob(registry, text::FONT_DATA_BLOB, Source::Everything),
            track_blob(registry, text::FALLBACKS_BLOB, Source::Everything),
            track_blob(registry, text::SCRIPTS_BLOB, Source::Everything),
            track_blob(registry, text::VARIATIONS_BLOB, Source::Everything),
            track_blob(registry, text::FEATURES_BLOB, Source::Everything),
        ];
        Cache {
            logs,
            trees: Vec::new(),
            index: Default::default(),
            rebuild: true,
            full: true,
            dirty: false,
            carry: Vec::new(),
            kinds: ChangeFeed::default(),
            language_rtl: false,
            styles: style::Styles::new(registry),
            events: events::Pending::default(),
            measures,
        }
    }

    /// Lays out every root: turns requested kinds into nodes, resolves styles, syncs text and
    /// applies what changed since the last pass.
    pub fn frame(&mut self, registry: &mut Registry) {
        text::resolve(registry);
        kinds::complete_requested(registry, &mut self.kinds);
        widgets::color_picker::step(registry);
        widgets::range::sync(registry);
        widgets::graph::sync(registry);
        widgets::foldable::sync(registry);
        widgets::dialog::sync(registry);
        widgets::file_dialog::sync(registry);
        widgets::spin_box::sync(registry);
        widgets::line_edit::sync(registry);
        widgets::tabs::sync(registry);
        widgets::menu::sync(registry);
        widgets::scroll::sync(registry);
        widgets::item_list::sync(registry);
        widgets::tree_view::sync(registry);
        widgets::subviewport::sync(registry);
        widgets::video::sync(registry);
        widgets::text_edit::sync(registry);
        style::sync(registry, &mut self.styles, &mut self.events);
        text::sync(registry);
        widgets::rich_text::sync(registry);
        widgets::split::sync(registry);
        self.run(registry);
        if widgets::scroll::after_layout(registry)
            | widgets::item_list::after_layout(registry)
            | widgets::tree_view::after_layout(registry)
            | widgets::subviewport::after_layout(registry)
            | widgets::text_edit::view::after_layout(registry)
            | widgets::rich_text::after_layout(registry)
            | widgets::graph::after_layout(registry)
        {
            self.run(registry);
        }
        if widgets::tabs::settle(registry) {
            self.run(registry);
        }
        widgets::tabs::paint(registry);
        widgets::text_edit::draw::after_layout(registry);
        widgets::tree_view::paint(registry);
        widgets::split::paint(registry);
        widgets::color_picker::after_layout(registry);
        widgets::joystick::sync(registry);
    }

    fn run(&mut self, registry: &mut Registry) {
        let env = Env::new(registry);
        // A language written the other way mirrors every node.
        self.full |=
            std::mem::replace(&mut self.language_rtl, env.language_rtl) != env.language_rtl;
        let rebuilt = self.collect(registry);
        let mut stats = UiLayoutStats {
            nodes: self.index.len() as u32,
            rebuilt,
            rounds_overflow: LAYOUT_STATS.read(registry).map_or(0, |s| s.rounds_overflow),
            ..UiLayoutStats::default()
        };
        let mut touched = HashMap::new();
        for round in 1..=4 {
            if !std::mem::take(&mut self.dirty) {
                break;
            }
            stats.rounds = round;
            let t0 = web_time::Instant::now();
            self.max_pass(registry);
            self.measure_pass(registry, &mut stats);
            let t1 = web_time::Instant::now();
            let rewrap = self.arrange_pass(registry, &env, &mut stats, &mut touched);
            stats.measure_ms += (t1 - t0).as_secs_f32() * 1000.0;
            stats.arrange_ms += t1.elapsed().as_secs_f32() * 1000.0;
            for t in &mut self.trees {
                t.flags.fill(0);
            }
            self.dirty = false;
            if rewrap.is_empty() {
                break;
            }
            if round == 4 {
                stats.rounds_overflow += 1;
                self.carry = rewrap
                    .iter()
                    .map(|&(t, i, f)| (self.entity(t, i), f))
                    .collect();
                break;
            }
            for (t, i, f) in rewrap {
                self.mark(t, i, f);
            }
        }
        self.emit_layout_events(registry, touched);
        stats.shaped_paragraphs = crate::text::read(registry).map_or(0, |t| t.take_shaped());
        LAYOUT_STATS.put(registry, stats);
    }

    fn entity(&self, t: u32, i: u32) -> Entity {
        self.trees[t as usize].o.entities[i as usize]
    }

    fn mark(&mut self, t: u32, i: u32, f: u8) {
        self.trees[t as usize].flags[i as usize] |= f;
        self.dirty = true;
    }

    fn mark_parent(&mut self, t: u32, i: u32, f: u8) {
        let p = self.trees[t as usize].o.parent[i as usize];
        if p != u32::MAX {
            self.mark(t, p, f);
        }
    }

    fn mark_children(&mut self, t: u32, i: u32, f: u8) {
        let tree = &mut self.trees[t as usize];
        for c in tree.o.children(i) {
            tree.flags[c as usize] |= f;
            self.dirty = true;
        }
    }

    /// Reads the change logs into dirty flags, rebuilding the pre-orders of the roots whose tree
    /// changed. Returns how many nodes the rebuilt pre-orders hold.
    fn collect(&mut self, registry: &mut Registry) -> u32 {
        let mut changed = Vec::new();
        for (cursor, src) in &mut self.logs {
            match registry.read_changes(cursor) {
                None => {
                    self.full = true;
                    self.rebuild |= matches!(src, Source::Tree | Source::Root);
                }
                Some([]) => {}
                Some(list) => {
                    if let Source::Everything = src {
                        self.full = true;
                    }
                    changed.extend(list.iter().map(|&e| (e, *src)));
                }
            }
        }
        let rebuilt = self.rebuild_trees(registry, &changed);
        if std::mem::take(&mut self.full) {
            for t in &mut self.trees {
                t.flags.fill(ALL);
            }
            self.dirty = !self.index.is_empty();
            self.carry.clear();
            return rebuilt;
        }
        for (e, f) in std::mem::take(&mut self.carry) {
            if let Some(&(t, i)) = self.index.get(&e) {
                self.mark(t, i, f);
            }
        }
        for (e, src) in changed {
            let Some(&(t, i)) = self.index.get(&e) else {
                continue;
            };
            match src {
                Source::Tree => {
                    self.mark(t, i, ALL);
                    self.mark_parent(t, i, MEASURE | SORT);
                }
                Source::Root => self.mark(t, i, PLACE | GLOBAL),
                Source::Place => {
                    self.mark(t, i, MAX | MEASURE | PLACE);
                    self.mark_parent(t, i, SORT);
                    // The maximum it passes down may have changed.
                    self.mark_children(t, i, MAX);
                }
                Source::Canvas => {
                    self.mark(t, i, PLACE | GLOBAL);
                    self.mark_parent(t, i, MEASURE | SORT);
                }
                Source::Visual => self.mark(t, i, GLOBAL),
                Source::Arranger => self.mark(t, i, MEASURE | SORT),
                Source::Kind => self.mark(t, i, MEASURE),
                Source::Everything => unreachable!("handled as a full relayout"),
            }
        }
        rebuilt
    }

    /// Rebuilds the pre-order of each root a logged tree change reaches (the root a changed node
    /// was under and the one it is under now), or of every root after a missed log. Returns how
    /// many nodes the rebuilt pre-orders hold.
    fn rebuild_trees(&mut self, registry: &mut Registry, changed: &[(Entity, Source)]) -> u32 {
        let all = std::mem::take(&mut self.rebuild);
        let mut stale = luna_ecs::EntitySet::default();
        // The root above each parent met, found once.
        let mut root_of: luna_ecs::EntityMap<Entity> = Default::default();
        for &(e, src) in changed {
            let at = self.index.get(&e).copied();
            match src {
                // A root that stays a root changed only its size or scale.
                Source::Root if at.is_some_and(|(_, i)| i == 0) && is_root(registry, e) => continue,
                Source::Tree | Source::Root => {}
                _ => continue,
            }
            if let Some((t, _)) = at {
                stale.insert(self.trees[t as usize].o.entities[0]);
            }
            if registry.get::<UiNode>(e).is_some() {
                let root = match tree::parent(registry, e) {
                    None => e,
                    Some(p) => *root_of.entry(p).or_insert_with(|| {
                        let up = std::iter::successors(Some(p), |&x| tree::parent(registry, x));
                        up.last().unwrap()
                    }),
                };
                stale.insert(root);
            }
        }
        if !all && stale.is_empty() {
            return 0;
        }
        let mut old: HashMap<Entity, (usize, Tree)> = std::mem::take(&mut self.trees)
            .into_iter()
            .enumerate()
            .map(|(t, tree)| (tree.o.entities[0], (t, tree)))
            .collect();
        let (mut rebuilt, mut gone, mut reindex) = (0, Vec::new(), Vec::new());
        for r in roots(registry) {
            let t = self.trees.len();
            let tree = match old.remove(&r) {
                Some((was, tree)) if !all && !stale.contains(&r) => {
                    if was != t {
                        reindex.push(t);
                    }
                    tree
                }
                prev => {
                    gone.extend(prev.into_iter().flat_map(|(_, tree)| tree.o.entities));
                    let o = PreOrder::build(registry, r);
                    rebuilt += o.entities.len() as u32;
                    reindex.push(t);
                    Tree {
                        flags: vec![0; o.entities.len()],
                        hfw: vec![false; o.entities.len()],
                        o,
                    }
                }
            };
            self.trees.push(tree);
        }
        gone.extend(old.into_values().flat_map(|(_, tree)| tree.o.entities));
        for e in gone {
            self.index.remove(&e);
        }
        for t in reindex {
            for (i, &e) in self.trees[t].o.entities.iter().enumerate() {
                self.index.insert(e, (t as u32, i as u32));
            }
        }
        rebuilt
    }

    /// Indices of tree `t` at depth `d` with any of `f`.
    fn dirty_at(&self, t: usize, d: usize, f: u8) -> Vec<u32> {
        let tree = &self.trees[t];
        let level = tree.o.level(d).iter().copied();
        level.filter(|&i| tree.flags[i as usize] & f != 0).collect()
    }

    fn max_pass(&mut self, registry: &mut Registry) {
        for t in 0..self.trees.len() {
            for d in 0..self.trees[t].o.levels() {
                let idx = self.dirty_at(t, d, MAX);
                if idx.is_empty() {
                    continue;
                }
                let (tree, w) = (&self.trees[t], &*registry);
                // The maximums each parent gives its children, worked out once per parent; then
                // each node's, all in parallel.
                let parent = |i: u32| tree.o.parent[i as usize];
                let mut parents: Vec<u32> = idx.iter().map(|&i| parent(i)).collect();
                parents.retain(|&p| p != u32::MAX);
                parents.sort_unstable();
                parents.dedup();
                let given = par_map(w, &parents, |p| kid_maxes(w, tree.o.entities[p as usize]));
                let out = par_map(w, &idx, |i| {
                    let e = tree.o.entities[i as usize];
                    let parent_max = match parent(i) {
                        u32::MAX => None,
                        p => given[parents.binary_search(&p).unwrap()].get(&e).copied(),
                    };
                    let max = min_max(place_of(w, e).max_size, parent_max.unwrap_or([-1.0; 2]));
                    let m = measure_of(w, e);
                    (m.max != max).then_some(UiMeasure { max, ..m })
                });
                for (i, m) in idx.into_iter().zip(out) {
                    let Some(m) = m else {
                        continue;
                    };
                    let tu = t as u32;
                    write(registry, self.entity(tu, i), m);
                    self.mark(tu, i, MEASURE | PLACE);
                    self.mark_parent(tu, i, MEASURE | SORT);
                    self.mark_children(tu, i, MAX);
                }
            }
        }
    }

    fn measure_pass(&mut self, registry: &mut Registry, stats: &mut UiLayoutStats) {
        for t in 0..self.trees.len() {
            for d in (0..self.trees[t].o.levels()).rev() {
                let idx = self.dirty_at(t, d, MEASURE);
                let tree = &self.trees[t];
                let w: &Registry = registry;
                let fns = &self.measures;
                let out = par_map(w, &idx, |i| {
                    let (_, m, hfw) = measure(w, tree.o.entities[i as usize], fns);
                    (m, hfw)
                });
                stats.measured += idx.len() as u32;
                for (i, (m, hfw)) in idx.into_iter().zip(out) {
                    self.trees[t].hfw[i as usize] = hfw;
                    let (tu, e) = (t as u32, self.entity(t as u32, i));
                    let old = measure_of(registry, e);
                    if m == old {
                        continue;
                    }
                    if m.min != old.min {
                        self.events
                            .queue(registry, "minimum_size_changed", events::CAUSE_API, e);
                    }
                    write(registry, e, m);
                    self.mark(tu, i, PLACE);
                    if !is_top(registry, e) {
                        self.mark_parent(tu, i, MEASURE | SORT);
                    }
                }
            }
        }
    }

    /// Returns what the next round redoes: measuring the height-for-width nodes whose width
    /// changed, and the maximum of children an arranger gave a new one.
    fn arrange_pass(
        &mut self,
        registry: &mut Registry,
        env: &Env,
        stats: &mut UiLayoutStats,
        touched: &mut HashMap<(u32, u32), Touch>,
    ) -> Vec<(u32, u32, u8)> {
        let mut rewrap = Vec::new();
        for t in 0..self.trees.len() {
            // The rects the arrangers gave this tree's nodes, by index.
            let mut slots: Vec<Option<UiRect>> = vec![None; self.trees[t].o.entities.len()];
            for d in 0..self.trees[t].o.levels() {
                let idx = self.dirty_at(t, d, PLACE | GLOBAL | SORT);
                let tree = &self.trees[t];
                let w: &Registry = registry;
                let index = &self.index;
                let out = par_map(w, &idx, |i| arrange(w, tree, i, &slots, env, index));
                stats.arranged += idx.len() as u32;
                for (i, out) in idx.into_iter().zip(out) {
                    let tu = t as u32;
                    let e = self.entity(tu, i);
                    let (old, old_g) = (out.old, out.old_g);
                    if out.rect != old || out.sorted.is_some() {
                        let touch = touched.entry((tu, i)).or_insert(Touch {
                            start: old,
                            sorted: false,
                        });
                        touch.sorted |= out.sorted.is_some();
                    }
                    if out.rect != old {
                        set(registry, e, out.rect);
                        if out.rect.size != old.size {
                            self.mark_children(tu, i, PLACE);
                            if i == 0 {
                                for k in self.trees[t].o.top_level.clone() {
                                    self.mark(tu, k, PLACE);
                                }
                            }
                        }
                        if out.rewrap {
                            rewrap.push((tu, i, MEASURE));
                        }
                    }
                    if out.global != old_g {
                        set(registry, e, out.global);
                        let moved = (out.global.flags ^ old_g.flags) & GLOBAL_RTL != 0;
                        self.mark_children(tu, i, if moved { GLOBAL | PLACE } else { GLOBAL });
                    }
                    for k in out.remax {
                        if let Some(&(kt, ki)) = self.index.get(&k) {
                            rewrap.push((kt, ki, MAX));
                        }
                    }
                    for (k, r) in out.sorted.into_iter().flatten() {
                        // Children the arranger placed are in this tree.
                        if let Some((kt, ki)) = k.filter(|&(kt, _)| kt == tu) {
                            slots[ki as usize] = Some(r);
                            self.mark(kt, ki, PLACE | GLOBAL);
                        }
                    }
                }
            }
        }
        rewrap
    }

    /// `rect_changed`, `resized`, `pre_sort_children` and `sort_children`, in pre-order.
    fn emit_layout_events(&self, registry: &mut Registry, touched: HashMap<(u32, u32), Touch>) {
        let mut touched: Vec<_> = touched.into_iter().collect();
        touched.sort_unstable_by_key(|t| t.0);
        let kind = |name| registry.intern(name).0;
        let [rect_changed, resized, pre_sort, sort] = [
            "rect_changed",
            "resized",
            "pre_sort_children",
            "sort_children",
        ]
        .map(kind);
        let mut out = Vec::new();
        for ((t, i), touch) in touched {
            let e = self.entity(t, i);
            let Some(&r) = registry.get::<UiRect>(e) else {
                continue;
            };
            let (p, s) = (r.position, r.size);
            let s0 = touch.start.size;
            let moved = !approx(&p, &touch.start.position) || !approx(&s, &s0);
            let mut send = |kind, f: [f32; 4]| {
                let mut ev = UiEvent::new(kind, events::CAUSE_API, e);
                ev.f = f.map(f64::from);
                out.push(ev);
            };
            if moved {
                send(rect_changed, [p[0], p[1], s[0], s[1]]);
            }
            if !approx(&s, &s0) {
                send(resized, [s[0], s[1], 0.0, 0.0]);
            }
            if touch.sorted {
                send(pre_sort, [0.0; 4]);
                send(sort, [0.0; 4]);
            }
        }
        events::emit_all(registry, out);
    }
}

/// Godot's `is_equal_approx` per component.
fn approx(a: &[f32; 2], b: &[f32; 2]) -> bool {
    a.iter()
        .zip(b)
        .all(|(&a, &b)| a == b || (a - b).abs() < (1e-5 * a.abs()).max(1e-5))
}

/// Runs `f` over `idx`, in parallel when there are at least 64 (never on wasm32).
pub(crate) fn par_map<I: Copy + Sync, T: Send>(
    registry: &Registry,
    idx: &[I],
    f: impl Fn(I) -> T + Sync + Send,
) -> Vec<T> {
    par_map_from(registry, 64, idx, f)
}

/// [`par_map`] for items worth a thread from `min` of them.
pub(crate) fn par_map_from<I: Copy + Sync, T: Send>(
    registry: &Registry,
    min: usize,
    idx: &[I],
    f: impl Fn(I) -> T + Sync + Send,
) -> Vec<T> {
    // Each thread reads the text cache once for all the items it works on.
    #[cfg(not(target_arch = "wasm32"))]
    if idx.len() >= min {
        use rayon::prelude::*;
        let hold = || crate::text::hold(registry);
        return idx.par_iter().map_init(hold, |_, &i| f(i)).collect();
    }
    // One thread on wasm32: every item runs here.
    #[cfg(target_arch = "wasm32")]
    let _ = min;
    let _hold = crate::text::hold(registry);
    idx.iter().map(|&i| f(i)).collect()
}

fn is_top(registry: &Registry, e: Entity) -> bool {
    registry
        .get::<UiNode>(e)
        .is_some_and(|n| n.flags & NODE_TOP_LEVEL != 0)
}

fn measure_of(registry: &Registry, e: Entity) -> UiMeasure {
    registry.get::<UiMeasure>(e).copied().unwrap_or_default()
}

/// The content minimum and the new `UiMeasure` of `e` from its children's measures, and whether
/// its height follows its width.
fn measure(registry: &Registry, e: Entity, added: &Measures) -> ([f32; 2], UiMeasure, bool) {
    let p = place_of(registry, e);
    let old = measure_of(registry, e);
    let mut content = [0.0f32; 2];
    let mut desired = [0.0f32; 2];
    let size = registry.get::<UiRect>(e).map_or([0.0; 2], |r| r.size);
    let f = measure_fn(registry, e, added);
    if let Some(f) = f {
        content = (f.min)(registry, e, size[0]);
    }
    if let Some(d) = widgets::label::desired(registry, e, size[0]) {
        desired = d;
    }
    if let Some(a) = Arranger::of(registry, e) {
        let kids: Vec<_> = arranged(registry, e)
            .iter()
            .map(|&k| kid(registry, k))
            .collect();
        let (m, d) = a.measure(size, &kids);
        content = std::array::from_fn(|i| content[i].max(m[i]));
        desired = d;
    }
    let min: [f32; 2] = std::array::from_fn(|i| content[i].max(p.min_size[i]));
    let max = old.max;
    let desired = std::array::from_fn(|i| {
        let d = desired[i].max(min[i]);
        if max[i] >= 0.0 { d.min(max[i]) } else { d }
    });
    let hfw = f.is_some_and(|f| f.height_for_width);
    (content, UiMeasure { min, desired, max }, hfw)
}

/// A node's place in the trees: its tree and its index in it.
type TreeAt = (u32, u32);

/// What arranging one node produced.
struct Arranged {
    /// The rect and global it had.
    old: UiRect,
    old_g: UiGlobal,
    rect: UiRect,
    global: UiGlobal,
    /// Whether its new size has it measured again.
    rewrap: bool,
    /// The rects of the children its arranger placed, by their place in the trees.
    sorted: Option<Vec<(Option<TreeAt>, UiRect)>>,
    /// Children whose maximum from the arranger is not the one they were measured with.
    remax: Vec<Entity>,
}

fn arrange(
    registry: &Registry,
    tree: &Tree,
    i: u32,
    slots: &[Option<UiRect>],
    env: &Env,
    index: &luna_ecs::EntityMap<(u32, u32)>,
) -> Arranged {
    let o = &tree.o;
    let f = tree.flags[i as usize];
    let e = o.entities[i as usize];
    let old = registry.get::<UiRect>(e).copied().unwrap_or_default();
    let old_g = registry.get::<UiGlobal>(e).copied().unwrap_or_default();
    let p = place_of(registry, e);
    let (rect, global, rtl) = if i == 0 {
        let c = root_ctx(registry, e, env);
        (c.rect, c.g, c.g.flags & GLOBAL_RTL != 0)
    } else {
        let pe = o.entities[o.parent[i as usize] as usize];
        let pg = registry.get::<UiGlobal>(pe).copied().unwrap_or_default();
        let rtl = env.rtl(p.layout_dir, pg.flags & GLOBAL_RTL != 0);
        let top = is_top(registry, e);
        let base = if top { o.entities[0] } else { pe };
        let in_arranger = || {
            !top && registry
                .get::<UiNode>(e)
                .is_some_and(|n| n.flags & NODE_PART == 0)
                && env.arranger(registry, pe).is_some()
        };
        let rect = match slots[i as usize] {
            _ if f & PLACE == 0 => old,
            Some(r) => r,
            // A child its parent's arranger skipped (hidden) keeps its rect.
            None if in_arranger() => old,
            None => {
                let m = measure_of(registry, e);
                let size = registry.get::<UiRect>(base).map_or([0.0; 2], |r| r.size);
                // A placed node grows to its desired size, as Godot's grow to desired size.
                let min = std::array::from_fn(|i| m.min[i].max(m.desired[i]));
                place::place(&p, min, m.max, size, rtl)
            }
        };
        let base_xform = registry.get::<UiGlobal>(base).map_or(IDENTITY, |g| g.xform);
        (rect, global(registry, e, &rect, &pg, &base_xform, rtl), rtl)
    };
    let resort =
        f & SORT != 0 || rect.size != old.size || (global.flags ^ old_g.flags) & GLOBAL_RTL != 0;
    let mut remax = Vec::new();
    let arranger = env.arranger(registry, e);
    let wraps = |a: usize| rect.size[a] != old.size[a];
    let rewrap = wraps(0) && tree.hfw[i as usize]
        || wraps(1) && widgets::visuals::width_for_height(registry, e)
        || arranger
            .as_ref()
            .and_then(|a| a.wraps_along())
            .is_some_and(wraps);
    let sorted = match arranger {
        Some(a) if resort => {
            let kids = arranged(registry, e);
            let ks: Vec<_> = kids.iter().map(|&k| kid(registry, k)).collect();
            let me = Me {
                max: measure_of(registry, e).max,
                propagate_max: p.propagate_max,
                rtl,
            };
            let mut out = Vec::with_capacity(kids.len());
            for ((slot, given), (&ke, k)) in a
                .sort(rect.size, &me, &ks)
                .into_iter()
                .zip(kids.iter().zip(&ks))
            {
                let max = min_max(k.place.max_size, given);
                if max != k.measure.max {
                    remax.push(ke);
                }
                let m = UiMeasure { max, ..k.measure };
                let kid_rtl = env.rtl(k.place.layout_dir, rtl);
                out.push((ke, fit::fit(&m, &k.place, slot, rect.size, rtl, kid_rtl)));
            }
            if let Arranger::Split(s) = &a {
                out.extend(widgets::split::drag_areas(
                    registry, e, s, rect.size, rtl, &ks,
                ));
            }
            if let Arranger::Foldable(fo) = &a {
                out.extend(widgets::foldable::place_parts(
                    registry, e, fo, rect.size, rtl,
                ));
            }
            if let Arranger::GraphNode(gn) = &a {
                out.extend(widgets::graph_node::place_parts(registry, e, gn, rect.size));
            }
            if let Arranger::GraphFrame(gf) = &a {
                out.extend(widgets::graph_frame::place_parts(
                    registry, e, gf, rect.size,
                ));
            }
            if let Arranger::Dialog(dl) = &a {
                out.extend(widgets::dialog::place_parts(registry, e, dl, rect.size));
            }
            if let Arranger::TabBar(b) = &a {
                out.extend(widgets::tabs::place_parts(b, rect.size, rtl));
            }
            if let Arranger::TabContainer(t) = &a {
                out.extend(t.place_parts(rect.size, rtl));
            }
            if let Arranger::Scroll(sc) = &a {
                out.extend(widgets::scroll::place_parts(
                    registry, e, sc, rect.size, rtl, &ks,
                ));
            }
            let at = |(k, r): (Entity, UiRect)| (index.get(&k).copied(), r);
            Some(out.into_iter().map(at).collect())
        }
        _ => None,
    };
    Arranged {
        old,
        old_g,
        rect,
        global,
        rewrap,
        sorted,
        remax,
    }
}

/// What a node passes down to its children when placing an ancestor chain.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Ctx {
    pub rect: UiRect,
    pub max: [f32; 2],
    pub g: UiGlobal,
    pub propagate: bool,
}

/// Settings every node's layout reads.
#[derive(Clone)]
pub(crate) struct Env {
    root_rtl: bool,
    /// Whether the active language is written right to left.
    language_rtl: bool,
    /// The components a node is arranged by, sorted.
    arrangers: Vec<luna_ecs::ComponentId>,
}

impl Env {
    pub fn new(registry: &mut Registry) -> Self {
        let s = all::<UiSettings>(registry).first().map(|(_, s)| *s);
        let s = s.unwrap_or_default();
        let language_rtl = luna_i18n::is_rtl(&luna_i18n::language(registry));
        let root_rtl = match s.root_layout_direction {
            DIR_LTR => false,
            DIR_RTL => true,
            _ => language_rtl,
        };
        Env {
            root_rtl,
            language_rtl,
            arrangers: arrangers::components(registry),
        }
    }

    /// Node `e`'s arranger, looked for only when it has a component one is made of.
    fn arranger(&self, registry: &Registry, e: Entity) -> Option<Arranger> {
        let ids = registry.component_ids(e);
        let found = ids
            .iter()
            .any(|id| self.arrangers.binary_search(id).is_ok());
        let a = if found {
            Arranger::of(registry, e)
        } else {
            None
        };
        debug_assert!(found || Arranger::of(registry, e).is_none());
        a
    }

    fn rtl(&self, dir: u8, inherited: bool) -> bool {
        match dir {
            DIR_LANGUAGE => self.language_rtl,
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
            g: UiGlobal {
                flags: GLOBAL_VISIBLE_IN_TREE | if self.root_rtl { GLOBAL_RTL } else { 0 },
                ..UiGlobal::default()
            },
            propagate: false,
        }
    }
}

fn place_of(registry: &Registry, e: Entity) -> UiPlace {
    registry.get::<UiPlace>(e).copied().unwrap_or_default()
}

/// The context of a root: its rect is its logical size, its transform the one into the
/// screen.
pub(crate) fn root_ctx(registry: &Registry, e: Entity, env: &Env) -> Ctx {
    // A window's position and a content scale move the root's space within the screen.
    let (size, xform) = overlay::root_frame(registry, e);
    let p = place_of(registry, e);
    let canvas = registry.get::<UiCanvas>(e).copied().unwrap_or_default();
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
        g: UiGlobal {
            xform,
            modulate: registry.get::<UiModulate>(e).map_or([1.0; 4], |m| m.color),
            z: canvas.z_index,
            clip: 0,
            flags,
        },
        propagate: p.propagate_max,
    }
}

/// `UiGlobal` of `e` at `rect` under a parent with global `parent`; `base` is the transform
/// the rect is relative to (the root's for top-level nodes).
fn global(
    registry: &Registry,
    e: Entity,
    rect: &UiRect,
    parent: &UiGlobal,
    base: &[f32; 6],
    rtl: bool,
) -> UiGlobal {
    let canvas = registry.get::<UiCanvas>(e).copied().unwrap_or_default();
    let color = registry.get::<UiModulate>(e).map_or([1.0; 4], |m| m.color);
    let visible = canvas.visible && parent.flags & GLOBAL_VISIBLE_IN_TREE != 0;
    UiGlobal {
        xform: mul(base, &local_xform(registry, e, rect)),
        modulate: std::array::from_fn(|i| parent.modulate[i] * color[i]),
        z: canvas.z_index + if canvas.z_relative { parent.z } else { 0 },
        clip: 0,
        flags: if visible { GLOBAL_VISIBLE_IN_TREE } else { 0 } | if rtl { GLOBAL_RTL } else { 0 },
    }
}

/// Places `e` under `parent` (`root` for top-level nodes) by its anchors.
pub(crate) fn step(registry: &Registry, e: Entity, parent: &Ctx, root: &Ctx, env: &Env) -> Ctx {
    let top = is_top(registry, e);
    let base = if top { root } else { parent };
    let p = place_of(registry, e);
    let parent_max = if !top && parent.propagate {
        parent.max
    } else {
        [-1.0; 2]
    };
    let max = min_max(p.max_size, parent_max);
    let rtl = env.rtl(p.layout_dir, parent.g.flags & GLOBAL_RTL != 0);
    let content = content_min(registry, e);
    let min = std::array::from_fn(|i| content[i].max(p.min_size[i]));
    let rect = place::place(&p, min, max, base.rect.size, rtl);
    Ctx {
        rect,
        max,
        g: global(registry, e, &rect, &parent.g, &base.g.xform, rtl),
        propagate: p.propagate_max,
    }
}

/// The context of `e` and of its parent (the root for top-level nodes), computed down from
/// the top of its tree by placement.
pub(crate) fn current(registry: &mut Registry, e: Entity) -> Result<(Ctx, Ctx), String> {
    tree::node(registry, e)?;
    let env = Env::new(registry);
    let mut path = vec![e];
    while let Some(p) = tree::parent(registry, *path.last().unwrap()) {
        path.push(p);
    }
    let top = path.pop().unwrap();
    let mut parent = env.detached();
    let (mut ctx, root) = if registry.get::<UiRoot>(top).is_some() {
        let r = root_ctx(registry, top, &env);
        (r, r)
    } else {
        (step(registry, top, &parent, &parent, &env), parent)
    };
    while let Some(x) = path.pop() {
        parent = ctx;
        ctx = step(registry, x, &parent, &root, &env);
    }
    if is_top(registry, e) {
        parent = root;
    }
    Ok((ctx, parent))
}

/// Writes `v` unless the entity already holds exactly it (so change logs stay quiet).
/// Writes `v` over `e`'s `T`, which it differs from.
fn set<T: Component>(registry: &mut Registry, e: Entity, v: T) {
    match registry.get_mut::<T>(e) {
        Some(old) => *old = v,
        None => {
            registry.insert(e, (v,));
        }
    }
}

fn write<T: Component + PartialEq>(registry: &mut Registry, e: Entity, v: T) {
    match registry.get::<T>(e) {
        Some(old) if *old == v => {}
        Some(_) => *registry.get_mut::<T>(e).unwrap() = v,
        None => {
            registry.insert(e, (v,));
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
fn local_xform(registry: &Registry, e: Entity, rect: &UiRect) -> [f32; 6] {
    let t = registry.get::<UiTransform>(e).copied().unwrap_or_default();
    let size = rect.size;
    let pivot = std::array::from_fn(|i| t.pivot[i] + t.pivot_ratio[i] * size[i]);
    let m = around(t.rotation, t.scale, pivot, rect.position);
    match registry.get::<UiOffsetTransform>(e) {
        Some(o) if !o.visual_only => {
            let pivot = std::array::from_fn(|i| o.pivot[i] + o.pivot_ratio[i] * size[i]);
            let at = std::array::from_fn(|i| o.position[i] + o.position_ratio[i] * size[i]);
            mul(&m, &around(o.rotation, o.scale, pivot, at))
        }
        _ => m,
    }
}
