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

use std::collections::{BTreeMap, HashMap, HashSet};

use arrangers::{Arranger, Me, arranged, kid, min_max};
use luna_ecs::{ChangeCursor, Component, Entity, Hierarchy, World};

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
    pub fn build(world: &World, root: Entity) -> Self {
        let mut o = PreOrder::default();
        let mut stack = vec![(root, 0u32, u32::MAX)];
        while let Some((e, depth, parent)) = stack.pop() {
            let i = o.entities.len() as u32;
            if i > 0
                && world
                    .get::<UiNode>(e)
                    .is_some_and(|n| n.flags & NODE_TOP_LEVEL != 0)
            {
                o.top_level.push(i);
            }
            o.entities.push(e);
            o.depth.push(depth);
            o.parent.push(parent);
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
fn is_root(world: &World, e: Entity) -> bool {
    world.get::<UiRoot>(e).is_some()
        && world.get::<UiNode>(e).is_some()
        && tree::parent(world, e).is_none()
}

/// Roots: nodes with `UiRoot` and no UI parent.
pub(crate) fn roots(world: &mut World) -> Vec<Entity> {
    let roots = all::<UiRoot>(world);
    let roots = roots.into_iter().map(|(e, _)| e);
    roots
        .filter(|&e| world.get::<UiNode>(e).is_some() && tree::parent(world, e).is_none())
        .collect()
}

/// A kind's own content minimum at the node's current width (`min`); with `height_for_width`
/// the node is measured again whenever its width changes.
#[derive(Clone, Copy, Debug)]
pub struct MeasureFn {
    pub min: fn(&World, Entity, f32) -> [f32; 2],
    pub height_for_width: bool,
}

/// Measure functions added to the module, by kind symbol.
pub(crate) type Measures = HashMap<u32, MeasureFn>;

/// The measure function of node `e`: one added for its kind, else the built-in one of its
/// components (a `UiLabel` measures its text).
fn measure_fn(world: &World, e: Entity, added: &Measures) -> Option<MeasureFn> {
    let kind = world.get::<UiKind>(e).map_or(0, |k| k.kind);
    added
        .get(&kind)
        .copied()
        .or_else(|| widgets::button::measure_fn(world, e))
        .or_else(|| widgets::menu::measure_fn(world, e))
        .or_else(|| widgets::item_list::measure_fn(world, e))
        .or_else(|| widgets::rich_text::measure_fn(world, e))
        .or_else(|| widgets::tree_view::measure_fn(world, e))
        .or_else(|| {
            world.get::<text::UiLabel>(e).map(|_| MeasureFn {
                min: widgets::label::measure,
                height_for_width: true,
            })
        })
        .or_else(|| widgets::visuals::measure_fn(world, e))
        .or_else(|| widgets::range::measure_fn(world, e))
        .or_else(|| widgets::line_edit::measure_fn(world, e))
        .or_else(|| widgets::text_edit::view::measure_fn(world, e))
        .or_else(|| widgets::spin_box::measure_fn(world, e))
        .or_else(|| widgets::subviewport::measure_fn(world, e))
        .or_else(|| widgets::video::measure_fn(world, e))
}

/// Layout counters of the last frame (`rounds_overflow` counts every frame so far), a World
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
pub fn content_min(world: &World, e: Entity) -> [f32; 2] {
    measure(world, e, &Measures::new()).0
}

/// The arranger of `e`'s parent and the slot it gives `e`, when that arranger places `e`.
pub fn slot_of(world: &World, e: Entity) -> Option<(Arranger, UiRect)> {
    let pe = tree::parent(world, e)?;
    let a = Arranger::of(world, pe)?;
    let kids = arranged(world, pe);
    let at = kids.iter().position(|&k| k == e)?;
    let ks: Vec<_> = kids.iter().map(|&k| kid(world, k)).collect();
    let size = world.get::<UiRect>(pe).map_or([0.0; 2], |r| r.size);
    let me = me_of(world, pe);
    let slot = a.sort(size, &me, &ks)[at].0;
    Some((a, slot))
}

/// What an arranger reads of the node `e` it arranges, as last laid out.
fn me_of(world: &World, e: Entity) -> Me {
    Me {
        max: measure_of(world, e).max,
        propagate_max: place_of(world, e).propagate_max,
        rtl: world
            .get::<UiGlobal>(e)
            .is_some_and(|g| g.flags & GLOBAL_RTL != 0),
    }
}

/// The maximum each child of `e` gets from it (none for top-level children). An arranger
/// gives its children their sorted maximums, its other children its inner maximum.
fn kid_maxes(world: &World, e: Entity) -> HashMap<Entity, [f32; 2]> {
    let me = me_of(world, e);
    let mut out: HashMap<Entity, [f32; 2]> = HashMap::new();
    let inner = match Arranger::of(world, e) {
        Some(a) => {
            let kids = arranged(world, e);
            let ks: Vec<_> = kids.iter().map(|&k| kid(world, k)).collect();
            let size = world.get::<UiRect>(e).map_or([0.0; 2], |r| r.size);
            let sorted = a.sort(size, &me, &ks).into_iter().map(|(_, m)| m);
            out.extend(kids.into_iter().zip(sorted));
            a.inner_max(&me)
        }
        None if me.propagate_max => me.max,
        None => [-1.0; 2],
    };
    for k in tree::children(world, e) {
        let m = if is_top(world, k) { [-1.0; 2] } else { inner };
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
}

/// Where a node's rect stood when the frame's layout first touched it.
struct Touch {
    start: UiRect,
    sorted: bool,
}

/// The module cache of `luna.ui`, rebuilt from the World when the module loads: the layout's
/// change-log cursors, the pre-order of each root and the nodes still dirty, the resolved-style
/// cursors, the coalesced events of the frame and the added measure functions.
pub(crate) struct Cache {
    logs: Vec<(ChangeCursor, Source)>,
    trees: Vec<Tree>,
    index: HashMap<Entity, (u32, u32)>,
    rebuild: bool,
    full: bool,
    dirty: bool,
    /// Nodes left over when a frame ran out of rounds, with what they redo.
    carry: Vec<(Entity, u8)>,
    /// Where the `UiKind` log was read to turn requested kinds into nodes.
    kinds: Option<ChangeCursor>,
    styles: style::Styles,
    pub events: events::Pending,
    measures: Measures,
}

fn track<T: Component>(world: &mut World, src: Source) -> (ChangeCursor, Source) {
    let id = world.register::<T>();
    (world.track_changes(id), src)
}

fn track_blob(world: &mut World, name: &str, src: Source) -> (ChangeCursor, Source) {
    let id = world.register_blob(name);
    (world.track_blob_changes(id), src)
}

impl Cache {
    pub fn new(world: &mut World, measures: Measures) -> Self {
        let logs = vec![
            track::<UiNode>(world, Source::Tree),
            track::<Hierarchy>(world, Source::Tree),
            track::<UiRoot>(world, Source::Root),
            track::<overlay::UiWindow>(world, Source::Root),
            track::<overlay::UiContentScale>(world, Source::Root),
            track::<UiPlace>(world, Source::Place),
            track::<UiCanvas>(world, Source::Canvas),
            track::<UiTransform>(world, Source::Visual),
            track::<UiOffsetTransform>(world, Source::Visual),
            track::<UiModulate>(world, Source::Visual),
            track::<UiBox>(world, Source::Arranger),
            track::<UiCenter>(world, Source::Arranger),
            track::<arrangers::UiPanelBox>(world, Source::Arranger),
            track::<arrangers::UiMargin>(world, Source::Arranger),
            track::<arrangers::UiAspect>(world, Source::Arranger),
            track::<arrangers::UiGrid>(world, Source::Arranger),
            track::<arrangers::UiFlow>(world, Source::Arranger),
            track::<arrangers::UiSplit>(world, Source::Arranger),
            track::<widgets::foldable::UiFoldable>(world, Source::Arranger),
            track::<widgets::dialog::UiDialog>(world, Source::Arranger),
            track::<widgets::line_edit::UiLineEdit>(world, Source::Kind),
            track::<widgets::line_edit::UiTextEdit>(world, Source::Kind),
            track::<widgets::spin_box::UiSpinBox>(world, Source::Kind),
            track::<widgets::tabs::UiTabBar>(world, Source::Arranger),
            track::<widgets::tabs::UiTabBarState>(world, Source::Arranger),
            track::<widgets::tab_container::UiTabContainer>(world, Source::Arranger),
            track::<widgets::tabs::UiTab>(world, Source::Canvas),
            track::<widgets::menu::UiMenu>(world, Source::Arranger),
            track::<widgets::menu::UiMenuItem>(world, Source::Kind),
            track::<widgets::menu_button::UiOptionButton>(world, Source::Kind),
            track::<widgets::scroll::UiScroll>(world, Source::Arranger),
            track::<widgets::item_list::UiItemList>(world, Source::Arranger),
            track::<widgets::item_list::UiListItem>(world, Source::Kind),
            track::<widgets::tree::UiTree>(world, Source::Kind),
            track::<widgets::graph::UiGraphEdit>(world, Source::Arranger),
            // An element's offset and size place it in its graph edit.
            track::<widgets::graph::UiGraphElement>(world, Source::Place),
            track::<widgets::graph_node::UiGraphNode>(world, Source::Arranger),
            track_blob(world, widgets::graph_node::SLOTS_BLOB, Source::Arranger),
            track_blob(world, arrangers::SPLIT_OFFSETS_BLOB, Source::Arranger),
            // A node's resolved theme items: separations, fonts, style boxes.
            track_blob(world, style::RESOLVED_BLOB, Source::Arranger),
            // shortcut: any style box change relayouts everything; dirty only the nodes whose
            // resolved style holds the box when themes get large.
            track::<style::UiStyleBoxEmpty>(world, Source::Everything),
            track::<style::UiStyleBoxFlat>(world, Source::Everything),
            track::<style::UiStyleBoxTexture>(world, Source::Everything),
            track::<style::UiStyleBoxLine>(world, Source::Everything),
            track::<UiKind>(world, Source::Kind),
            track::<UiSettings>(world, Source::Everything),
            track::<text::UiLabel>(world, Source::Kind),
            track::<widgets::visuals::UiSeparator>(world, Source::Kind),
            track::<widgets::visuals::UiNinePatch>(world, Source::Kind),
            track::<widgets::visuals::UiTextureRect>(world, Source::Kind),
            track::<widgets::range::UiSlider>(world, Source::Kind),
            track::<widgets::subviewport::UiSubViewportHost>(world, Source::Kind),
            track::<widgets::video::UiVideo>(world, Source::Kind),
            track::<widgets::rich_text::UiRichText>(world, Source::Kind),
            track::<widgets::range::UiScrollBar>(world, Source::Kind),
            track::<widgets::range::UiProgress>(world, Source::Kind),
            track::<widgets::range::UiTextureProgress>(world, Source::Kind),
            // A button's state picks the style box its minimum holds.
            track::<widgets::button::UiPressable>(world, Source::Kind),
            track::<widgets::button::UiButton>(world, Source::Kind),
            track::<widgets::button::UiCheck>(world, Source::Kind),
            track::<widgets::button::UiLink>(world, Source::Kind),
            track::<widgets::button::UiTextureButton>(world, Source::Kind),
            // shortcut: a texture's size relayouts everything; dirty only its texture rects
            // when textures change often.
            track::<draw::UiTexture>(world, Source::Everything),
            track_blob(world, text::TEXT_BLOB, Source::Kind),
            track_blob(world, text::TAB_STOPS_BLOB, Source::Kind),
            // Fonts and translations reach any text node; unchanged paragraphs stay shaped.
            track::<text::UiLabelSettings>(world, Source::Everything),
            track::<text::UiFont>(world, Source::Everything),
            track::<text::UiTranslation>(world, Source::Everything),
            track_blob(world, text::FONT_DATA_BLOB, Source::Everything),
            track_blob(world, text::FALLBACKS_BLOB, Source::Everything),
            track_blob(world, text::SCRIPTS_BLOB, Source::Everything),
            track_blob(world, text::VARIATIONS_BLOB, Source::Everything),
            track_blob(world, text::FEATURES_BLOB, Source::Everything),
            track_blob(world, text::TRANSLATIONS_BLOB, Source::Everything),
        ];
        Cache {
            logs,
            trees: Vec::new(),
            index: HashMap::new(),
            rebuild: true,
            full: true,
            dirty: false,
            carry: Vec::new(),
            kinds: None,
            styles: style::Styles::new(world),
            events: events::Pending::default(),
            measures,
        }
    }

    /// Lays out every root: turns requested kinds into nodes, resolves styles, syncs text and
    /// applies what changed since the last pass.
    pub fn frame(&mut self, world: &mut World) {
        let __t = web_time::Instant::now(); // PROF-TEMP
        kinds::complete_requested(world, &mut self.kinds);
        crate::prof("kinds::complete_requested", __t); // PROF-TEMP
        let __t = web_time::Instant::now(); // PROF-TEMP
        widgets::color_picker::step(world);
        crate::prof("widgets::color_picker::step", __t); // PROF-TEMP
        let __t = web_time::Instant::now(); // PROF-TEMP
        widgets::range::sync(world);
        crate::prof("widgets::range::sync", __t); // PROF-TEMP
        let __t = web_time::Instant::now(); // PROF-TEMP
        widgets::graph::sync(world);
        crate::prof("widgets::graph::sync", __t); // PROF-TEMP
        let __t = web_time::Instant::now(); // PROF-TEMP
        widgets::foldable::sync(world);
        crate::prof("widgets::foldable::sync", __t); // PROF-TEMP
        let __t = web_time::Instant::now(); // PROF-TEMP
        widgets::dialog::sync(world);
        crate::prof("widgets::dialog::sync", __t); // PROF-TEMP
        let __t = web_time::Instant::now(); // PROF-TEMP
        widgets::file_dialog::sync(world);
        crate::prof("widgets::file_dialog::sync", __t); // PROF-TEMP
        let __t = web_time::Instant::now(); // PROF-TEMP
        widgets::spin_box::sync(world);
        crate::prof("widgets::spin_box::sync", __t); // PROF-TEMP
        if crate::PROF.load(std::sync::atomic::Ordering::Relaxed) { eprintln!("-- acc before line_edit"); crate::acc_dump(); } // PROF-TEMP
        let __t = web_time::Instant::now(); // PROF-TEMP
        widgets::line_edit::sync(world);
        crate::prof("widgets::line_edit::sync", __t); // PROF-TEMP
        if crate::PROF.load(std::sync::atomic::Ordering::Relaxed) { eprintln!("-- acc in line_edit"); crate::acc_dump(); } // PROF-TEMP
        let __t = web_time::Instant::now(); // PROF-TEMP
        widgets::tabs::sync(world);
        crate::prof("widgets::tabs::sync", __t); // PROF-TEMP
        let __t = web_time::Instant::now(); // PROF-TEMP
        widgets::menu::sync(world);
        crate::prof("widgets::menu::sync", __t); // PROF-TEMP
        let __t = web_time::Instant::now(); // PROF-TEMP
        widgets::scroll::sync(world);
        crate::prof("widgets::scroll::sync", __t); // PROF-TEMP
        let __t = web_time::Instant::now(); // PROF-TEMP
        widgets::item_list::sync(world);
        crate::prof("widgets::item_list::sync", __t); // PROF-TEMP
        let __t = web_time::Instant::now(); // PROF-TEMP
        widgets::tree_view::sync(world);
        crate::prof("widgets::tree_view::sync", __t); // PROF-TEMP
        let __t = web_time::Instant::now(); // PROF-TEMP
        widgets::subviewport::sync(world);
        crate::prof("widgets::subviewport::sync", __t); // PROF-TEMP
        let __t = web_time::Instant::now(); // PROF-TEMP
        widgets::video::sync(world);
        crate::prof("widgets::video::sync", __t); // PROF-TEMP
        let __t = web_time::Instant::now(); // PROF-TEMP
        widgets::text_edit::sync(world);
        crate::prof("widgets::text_edit::sync", __t); // PROF-TEMP
        let __t = web_time::Instant::now(); // PROF-TEMP
        style::sync(world, &mut self.styles, &mut self.events);
        crate::prof("style::sync", __t); // PROF-TEMP
        if crate::PROF.load(std::sync::atomic::Ordering::Relaxed) { eprintln!("-- acc up to style"); crate::acc_dump(); } // PROF-TEMP
        let __t = web_time::Instant::now(); // PROF-TEMP
        text::sync(world);
        crate::prof("text::sync", __t); // PROF-TEMP
        let __t = web_time::Instant::now(); // PROF-TEMP
        widgets::rich_text::sync(world);
        crate::prof("widgets::rich_text::sync", __t); // PROF-TEMP
        let __t = web_time::Instant::now(); // PROF-TEMP
        widgets::split::sync(world);
        crate::prof("widgets::split::sync", __t); // PROF-TEMP
        let __t = web_time::Instant::now(); // PROF-TEMP
        self.run(world);
        crate::prof("layout.run", __t); // PROF-TEMP
        if crate::PROF.load(std::sync::atomic::Ordering::Relaxed) { eprintln!("-- acc in layout.run"); crate::acc_dump(); } // PROF-TEMP
        let __t = web_time::Instant::now(); // PROF-TEMP
        if widgets::scroll::after_layout(world)
            | widgets::item_list::after_layout(world)
            | widgets::tree_view::after_layout(world)
            | widgets::subviewport::after_layout(world)
            | widgets::text_edit::view::after_layout(world)
            | widgets::rich_text::after_layout(world)
            | widgets::graph::after_layout(world)
        {
            self.run(world);
        }
        if widgets::tabs::settle(world) {
            self.run(world);
        }
        widgets::tabs::paint(world);
        widgets::text_edit::draw::after_layout(world);
        widgets::tree_view::paint(world);
        widgets::split::paint(world);
        widgets::color_picker::after_layout(world);
        widgets::joystick::sync(world);
        crate::prof("layout.after", __t); // PROF-TEMP
    }

    fn run(&mut self, world: &mut World) {
        let __t = web_time::Instant::now(); // PROF-TEMP
        let rebuilt = self.collect(world);
        crate::prof("collect", __t); // PROF-TEMP
        let mut stats = UiLayoutStats {
            nodes: self.index.len() as u32,
            rebuilt,
            rounds_overflow: LAYOUT_STATS.read(world).map_or(0, |s| s.rounds_overflow),
            ..UiLayoutStats::default()
        };
        let env = Env::new(world);
        let mut touched = BTreeMap::new();
        for round in 1..=4 {
            if !std::mem::take(&mut self.dirty) {
                break;
            }
            stats.rounds = round;
            let t0 = web_time::Instant::now();
            self.max_pass(world);
            crate::prof("max_pass", t0); // PROF-TEMP
            self.measure_pass(world, &mut stats);
            crate::prof("max+measure", t0); // PROF-TEMP
            let t1 = web_time::Instant::now();
            let rewrap = self.arrange_pass(world, &env, &mut stats, &mut touched);
            crate::prof("arrange_pass", t1); // PROF-TEMP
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
        let __t = web_time::Instant::now(); // PROF-TEMP
        self.emit_layout_events(world, touched);
        crate::prof("emit_layout_events", __t); // PROF-TEMP
        stats.shaped_paragraphs = crate::text::TEXT.read(world).map_or(0, |t| t.take_shaped());
        LAYOUT_STATS.put(world, stats);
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
        let kids: Vec<u32> = tree.o.children(i).collect();
        for c in kids {
            tree.flags[c as usize] |= f;
            self.dirty = true;
        }
    }

    /// Reads the change logs into dirty flags, rebuilding the pre-orders of the roots whose tree
    /// changed. Returns how many nodes the rebuilt pre-orders hold.
    fn collect(&mut self, world: &mut World) -> u32 {
        let mut changed = Vec::new();
        for (cursor, src) in &mut self.logs {
            match world.read_changes(cursor) {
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
        let rebuilt = self.rebuild_trees(world, &changed);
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
    fn rebuild_trees(&mut self, world: &mut World, changed: &[(Entity, Source)]) -> u32 {
        let all = std::mem::take(&mut self.rebuild);
        let mut stale = HashSet::new();
        for &(e, src) in changed {
            let at = self.index.get(&e).copied();
            match src {
                // A root that stays a root changed only its size or scale.
                Source::Root if at.is_some_and(|(_, i)| i == 0) && is_root(world, e) => continue,
                Source::Tree | Source::Root => {}
                _ => continue,
            }
            if let Some((t, _)) = at {
                stale.insert(self.trees[t as usize].o.entities[0]);
            }
            if world.get::<UiNode>(e).is_some() {
                let up = std::iter::successors(Some(e), |&x| tree::parent(world, x));
                stale.insert(up.last().unwrap());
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
        for r in roots(world) {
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
                    let o = PreOrder::build(world, r);
                    rebuilt += o.entities.len() as u32;
                    reindex.push(t);
                    Tree {
                        flags: vec![0; o.entities.len()],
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

    fn max_pass(&mut self, world: &mut World) {
        for t in 0..self.trees.len() {
            // The maximums each parent gives its children, computed once per parent.
            let mut given: HashMap<u32, HashMap<Entity, [f32; 2]>> = HashMap::new();
            for d in 0..self.trees[t].o.levels() {
                for i in self.dirty_at(t, d, MAX) {
                    let (tu, e) = (t as u32, self.entity(t as u32, i));
                    let parent_max = match self.trees[t].o.parent[i as usize] {
                        u32::MAX => [-1.0; 2],
                        p => given
                            .entry(p)
                            .or_insert_with(|| kid_maxes(world, self.entity(tu, p)))
                            .get(&e)
                            .copied()
                            .unwrap_or([-1.0; 2]),
                    };
                    let max = min_max(place_of(world, e).max_size, parent_max);
                    let m = measure_of(world, e);
                    if m.max != max {
                        write(world, e, UiMeasure { max, ..m });
                        self.mark(tu, i, MEASURE | PLACE);
                        self.mark_parent(tu, i, MEASURE | SORT);
                        self.mark_children(tu, i, MAX);
                    }
                }
            }
        }
    }

    fn measure_pass(&mut self, world: &mut World, stats: &mut UiLayoutStats) {
        for t in 0..self.trees.len() {
            for d in (0..self.trees[t].o.levels()).rev() {
                let idx = self.dirty_at(t, d, MEASURE);
                let tree = &self.trees[t];
                let w: &World = world;
                let fns = &self.measures;
                let out = par_map(&idx, |i| measure(w, tree.o.entities[i as usize], fns).1);
                stats.measured += idx.len() as u32;
                for (i, m) in idx.into_iter().zip(out) {
                    let (tu, e) = (t as u32, self.entity(t as u32, i));
                    let old = measure_of(world, e);
                    if m == old {
                        continue;
                    }
                    if m.min != old.min {
                        self.events
                            .queue(world, "minimum_size_changed", events::CAUSE_API, e);
                    }
                    write(world, e, m);
                    self.mark(tu, i, PLACE);
                    if !is_top(world, e) {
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
        world: &mut World,
        env: &Env,
        stats: &mut UiLayoutStats,
        touched: &mut BTreeMap<(u32, u32), Touch>,
    ) -> Vec<(u32, u32, u8)> {
        let mut rewrap = Vec::new();
        let mut slots: HashMap<Entity, UiRect> = HashMap::new();
        for t in 0..self.trees.len() {
            for d in 0..self.trees[t].o.levels() {
                let idx = self.dirty_at(t, d, PLACE | GLOBAL | SORT);
                let tree = &self.trees[t];
                let w: &World = world;
                let out = par_map(&idx, |i| arrange(w, tree, i, &slots, env));
                stats.arranged += idx.len() as u32;
                for (i, out) in idx.into_iter().zip(out) {
                    let tu = t as u32;
                    let e = self.entity(tu, i);
                    let old = world.get::<UiRect>(e).copied().unwrap_or_default();
                    let old_g = world.get::<UiGlobal>(e).copied().unwrap_or_default();
                    if out.rect != old || out.sorted.is_some() {
                        let touch = touched.entry((tu, i)).or_insert(Touch {
                            start: old,
                            sorted: false,
                        });
                        touch.sorted |= out.sorted.is_some();
                    }
                    if out.rect != old {
                        write(world, e, out.rect);
                        if out.rect.size != old.size {
                            self.mark_children(tu, i, PLACE);
                            if i == 0 {
                                for k in self.trees[t].o.top_level.clone() {
                                    self.mark(tu, k, PLACE);
                                }
                            }
                        }
                        let wraps = |a: usize| out.rect.size[a] != old.size[a];
                        if wraps(0) && height_for_width(world, e, &self.measures)
                            || wraps(1) && widgets::visuals::width_for_height(world, e)
                            || Arranger::of(world, e)
                                .and_then(|a| a.wraps_along())
                                .is_some_and(wraps)
                        {
                            rewrap.push((tu, i, MEASURE));
                        }
                    }
                    if out.global != old_g {
                        write(world, e, out.global);
                        let moved = (out.global.flags ^ old_g.flags) & GLOBAL_RTL != 0;
                        self.mark_children(tu, i, if moved { GLOBAL | PLACE } else { GLOBAL });
                    }
                    for k in out.remax {
                        if let Some(&(kt, ki)) = self.index.get(&k) {
                            rewrap.push((kt, ki, MAX));
                        }
                    }
                    for (k, r) in out.sorted.into_iter().flatten() {
                        slots.insert(k, r);
                        if let Some(&(kt, ki)) = self.index.get(&k) {
                            self.mark(kt, ki, PLACE | GLOBAL);
                        }
                    }
                }
            }
        }
        rewrap
    }

    /// `rect_changed`, `resized`, `pre_sort_children` and `sort_children`, in pre-order.
    fn emit_layout_events(&self, world: &mut World, touched: BTreeMap<(u32, u32), Touch>) {
        for ((t, i), touch) in touched {
            let e = self.entity(t, i);
            let Some(&r) = world.get::<UiRect>(e) else {
                continue;
            };
            let (p, s) = (r.position, r.size);
            let s0 = touch.start.size;
            let moved = !approx(&p, &touch.start.position) || !approx(&s, &s0);
            let send = |world: &mut World, kind, f: [f32; 4]| {
                let mut ev = events::event(world, kind, events::CAUSE_API, e);
                ev.f = f.map(f64::from);
                events::emit(world, ev, &[]);
            };
            if moved {
                send(world, "rect_changed", [p[0], p[1], s[0], s[1]]);
            }
            if !approx(&s, &s0) {
                send(world, "resized", [s[0], s[1], 0.0, 0.0]);
            }
            if touch.sorted {
                send(world, "pre_sort_children", [0.0; 4]);
                send(world, "sort_children", [0.0; 4]);
            }
        }
    }
}

/// Godot's `is_equal_approx` per component.
fn approx(a: &[f32; 2], b: &[f32; 2]) -> bool {
    a.iter()
        .zip(b)
        .all(|(&a, &b)| a == b || (a - b).abs() < (1e-5 * a.abs()).max(1e-5))
}

/// Runs `f` over `idx`, in parallel when there are at least 64 (never on wasm32).
pub(crate) fn par_map<I: Copy + Sync, T: Send>(idx: &[I], f: impl Fn(I) -> T + Sync + Send) -> Vec<T> {
    #[cfg(not(target_arch = "wasm32"))]
    if idx.len() >= 64 {
        use rayon::prelude::*;
        return idx.par_iter().map(|&i| f(i)).collect();
    }
    idx.iter().map(|&i| f(i)).collect()
}

fn height_for_width(world: &World, e: Entity, added: &Measures) -> bool {
    measure_fn(world, e, added).is_some_and(|f| f.height_for_width)
}

fn is_top(world: &World, e: Entity) -> bool {
    world
        .get::<UiNode>(e)
        .is_some_and(|n| n.flags & NODE_TOP_LEVEL != 0)
}

fn measure_of(world: &World, e: Entity) -> UiMeasure {
    world.get::<UiMeasure>(e).copied().unwrap_or_default()
}

/// The content minimum and the new `UiMeasure` of `e` from its children's measures.
fn measure(world: &World, e: Entity, added: &Measures) -> ([f32; 2], UiMeasure) {
    let p = place_of(world, e);
    let old = measure_of(world, e);
    let mut content = [0.0f32; 2];
    let mut desired = [0.0f32; 2];
    let size = world.get::<UiRect>(e).map_or([0.0; 2], |r| r.size);
    if let Some(f) = measure_fn(world, e, added) {
        content = (f.min)(world, e, size[0]);
    }
    if let Some(d) = widgets::label::desired(world, e, size[0]) {
        desired = d;
    }
    if let Some(a) = Arranger::of(world, e) {
        let kids: Vec<_> = arranged(world, e).iter().map(|&k| kid(world, k)).collect();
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
    (content, UiMeasure { min, desired, max })
}

/// What arranging one node produced.
struct Arranged {
    rect: UiRect,
    global: UiGlobal,
    /// The rects of the children its arranger placed.
    sorted: Option<Vec<(Entity, UiRect)>>,
    /// Children whose maximum from the arranger is not the one they were measured with.
    remax: Vec<Entity>,
}

fn arrange(
    world: &World,
    tree: &Tree,
    i: u32,
    slots: &HashMap<Entity, UiRect>,
    env: &Env,
) -> Arranged {
    let o = &tree.o;
    let f = tree.flags[i as usize];
    let e = o.entities[i as usize];
    let old = world.get::<UiRect>(e).copied().unwrap_or_default();
    let old_g = world.get::<UiGlobal>(e).copied().unwrap_or_default();
    let p = place_of(world, e);
    let (rect, global, rtl) = if i == 0 {
        let c = root_ctx(world, e, env);
        (c.rect, c.g, c.g.flags & GLOBAL_RTL != 0)
    } else {
        let pe = o.entities[o.parent[i as usize] as usize];
        let pg = world.get::<UiGlobal>(pe).copied().unwrap_or_default();
        let rtl = env.rtl(p.layout_dir, pg.flags & GLOBAL_RTL != 0);
        let top = is_top(world, e);
        let base = if top { o.entities[0] } else { pe };
        let in_arranger = !top
            && world
                .get::<UiNode>(e)
                .is_some_and(|n| n.flags & NODE_PART == 0)
            && Arranger::of(world, pe).is_some();
        let rect = match slots.get(&e) {
            _ if f & PLACE == 0 => old,
            Some(r) => *r,
            // A child its parent's arranger skipped (hidden) keeps its rect.
            None if in_arranger => old,
            None => {
                let m = measure_of(world, e);
                let size = world.get::<UiRect>(base).map_or([0.0; 2], |r| r.size);
                // A placed node grows to its desired size, as Godot's grow to desired size.
                let min = std::array::from_fn(|i| m.min[i].max(m.desired[i]));
                place::place(&p, min, m.max, size, rtl)
            }
        };
        let base_xform = world.get::<UiGlobal>(base).map_or(IDENTITY, |g| g.xform);
        (rect, global(world, e, &rect, &pg, &base_xform, rtl), rtl)
    };
    let resort =
        f & SORT != 0 || rect.size != old.size || (global.flags ^ old_g.flags) & GLOBAL_RTL != 0;
    let mut remax = Vec::new();
    let sorted = match Arranger::of(world, e) {
        Some(a) if resort => {
            let kids = arranged(world, e);
            let ks: Vec<_> = kids.iter().map(|&k| kid(world, k)).collect();
            let me = Me {
                max: measure_of(world, e).max,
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
                out.extend(widgets::split::drag_areas(world, e, s, rect.size, rtl, &ks));
            }
            if let Arranger::Foldable(fo) = &a {
                out.extend(widgets::foldable::place_parts(world, e, fo, rect.size, rtl));
            }
            if let Arranger::GraphNode(gn) = &a {
                out.extend(widgets::graph_node::place_parts(world, e, gn, rect.size));
            }
            if let Arranger::GraphFrame(gf) = &a {
                out.extend(widgets::graph_frame::place_parts(world, e, gf, rect.size));
            }
            if let Arranger::Dialog(dl) = &a {
                out.extend(widgets::dialog::place_parts(world, e, dl, rect.size));
            }
            if let Arranger::TabBar(b) = &a {
                out.extend(widgets::tabs::place_parts(b, rect.size, rtl));
            }
            if let Arranger::TabContainer(t) = &a {
                out.extend(t.place_parts(rect.size, rtl));
            }
            if let Arranger::Scroll(sc) = &a {
                out.extend(widgets::scroll::place_parts(
                    world, e, sc, rect.size, rtl, &ks,
                ));
            }
            Some(out)
        }
        _ => None,
    };
    Arranged {
        rect,
        global,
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
#[derive(Clone, Copy)]
pub(crate) struct Env {
    root_rtl: bool,
    locale_rtl: bool,
}

impl Env {
    pub fn new(world: &mut World) -> Self {
        let s = all::<UiSettings>(world).first().map(|(_, s)| *s);
        let s = s.unwrap_or(UiSettings::new(0));
        let locale = world.symbol_name(Symbol(s.locale));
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
            g: UiGlobal {
                flags: GLOBAL_VISIBLE_IN_TREE | if self.root_rtl { GLOBAL_RTL } else { 0 },
                ..UiGlobal::default()
            },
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

/// The context of a root: its rect is its logical size, its transform the one into the
/// screen.
pub(crate) fn root_ctx(world: &World, e: Entity, env: &Env) -> Ctx {
    // A window's position and a content scale move the root's space within the screen.
    let (size, xform) = overlay::root_frame(world, e);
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
        g: UiGlobal {
            xform,
            modulate: world.get::<UiModulate>(e).map_or([1.0; 4], |m| m.color),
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
    world: &World,
    e: Entity,
    rect: &UiRect,
    parent: &UiGlobal,
    base: &[f32; 6],
    rtl: bool,
) -> UiGlobal {
    let canvas = world.get::<UiCanvas>(e).copied().unwrap_or_default();
    let color = world.get::<UiModulate>(e).map_or([1.0; 4], |m| m.color);
    let visible = canvas.visible && parent.flags & GLOBAL_VISIBLE_IN_TREE != 0;
    UiGlobal {
        xform: mul(base, &local_xform(world, e, rect)),
        modulate: std::array::from_fn(|i| parent.modulate[i] * color[i]),
        z: canvas.z_index + if canvas.z_relative { parent.z } else { 0 },
        clip: 0,
        flags: if visible { GLOBAL_VISIBLE_IN_TREE } else { 0 } | if rtl { GLOBAL_RTL } else { 0 },
    }
}

/// Places `e` under `parent` (`root` for top-level nodes) by its anchors.
pub(crate) fn step(world: &World, e: Entity, parent: &Ctx, root: &Ctx, env: &Env) -> Ctx {
    let top = is_top(world, e);
    let base = if top { root } else { parent };
    let p = place_of(world, e);
    let parent_max = if !top && parent.propagate {
        parent.max
    } else {
        [-1.0; 2]
    };
    let max = min_max(p.max_size, parent_max);
    let rtl = env.rtl(p.layout_dir, parent.g.flags & GLOBAL_RTL != 0);
    let content = content_min(world, e);
    let min = std::array::from_fn(|i| content[i].max(p.min_size[i]));
    let rect = place::place(&p, min, max, base.rect.size, rtl);
    Ctx {
        rect,
        max,
        g: global(world, e, &rect, &parent.g, &base.g.xform, rtl),
        propagate: p.propagate_max,
    }
}

/// The context of `e` and of its parent (the root for top-level nodes), computed down from
/// the top of its tree by placement.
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
    if is_top(world, e) {
        parent = root;
    }
    Ok((ctx, parent))
}

/// Writes `v` unless the entity already holds exactly it (so change logs stay quiet).
fn write<T: Component + PartialEq>(world: &mut World, e: Entity, v: T) {
    match world.get::<T>(e) {
        Some(old) if *old == v => {}
        Some(_) => *world.get_mut::<T>(e).unwrap() = v,
        None => {
            world.insert(e, (v,));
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
