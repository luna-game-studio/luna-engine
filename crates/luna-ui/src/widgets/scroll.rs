//! Scroll containers (`scroll_container`, Godot's ScrollContainer): content at its minimum size,
//! moved by two scroll bars.
//!
//! The scroll position is the `UiRange::value` of the scroll bar parts `h_scroll` and `v_scroll`
//! (kinds `hscroll_bar` and `vscroll_bar`), so dragging a bar, its buttons, the wheel, a finger
//! and the setters all move the same value. Before each layout `sync` keeps the parts, runs
//! kinetic scrolling and focus following, and copies the bars' values into `UiScroll::scroll`,
//! which re-sorts the content. After the layout `after_layout` shows the bars the content needs,
//! sets their ranges, and shows the scroll hints (texture rect parts `hint_top_left`,
//! `hint_bottom_right`) and the focus ring (a panel part `focus` drawn over the content).

use luna_ecs::{Entity, World, component};
use luna_platform_module::{
    INPUT_CAUSE_AGENT, INPUT_PAN, INPUT_TOUCH, INPUT_WHEEL, InputEvent, KeyboardState, MOD_SHIFT,
    PLATFORM,
};

use crate::draw::DrawList;
use crate::layout::arrangers::split::texture_size;
use crate::layout::arrangers::{Kid, Me, largest};
use crate::style::{DATA_COLOR, DATA_CONSTANT, DATA_ICON, DATA_STYLEBOX, StyleBox, value};
use crate::widgets::range::{self, UiRange, UiScrollBar};
use crate::widgets::visuals::{EXPAND_IGNORE_SIZE, STRETCH_SCALE, STRETCH_TILE, UiTextureRect};
use crate::*;

/// `UiScroll::horizontal_mode` and `vertical_mode` values.
pub const SCROLL_MODE_DISABLED: u8 = 0;
pub const SCROLL_MODE_AUTO: u8 = 1;
pub const SCROLL_MODE_SHOW_ALWAYS: u8 = 2;
pub const SCROLL_MODE_SHOW_NEVER: u8 = 3;
pub const SCROLL_MODE_RESERVE: u8 = 4;
pub const SCROLL_MODE_MAXIMIZE_FIRST: u8 = 5;

/// `UiScroll::hint_mode` values.
pub const SCROLL_HINT_MODE_DISABLED: u8 = 0;
pub const SCROLL_HINT_MODE_ALL: u8 = 1;
pub const SCROLL_HINT_MODE_TOP_AND_LEFT: u8 = 2;
pub const SCROLL_HINT_MODE_BOTTOM_AND_RIGHT: u8 = 3;

/// Part names of a scroll container, in the order they follow its content.
pub const HINT_TOP_LEFT_PART: &str = "hint_top_left";
pub const HINT_BOTTOM_RIGHT_PART: &str = "hint_bottom_right";
pub const H_SCROLL_PART: &str = "h_scroll";
pub const V_SCROLL_PART: &str = "v_scroll";
pub const FOCUS_PART: &str = "focus";
const PARTS: [&str; 5] = [
    HINT_TOP_LEFT_PART,
    HINT_BOTTOM_RIGHT_PART,
    H_SCROLL_PART,
    V_SCROLL_PART,
    FOCUS_PART,
];

/// The wheel and pan gestures scroll by the page over this (Godot's `PAGE_DIVISOR`).
const PAGE_DIVISOR: f64 = 8.0;
/// How fast a fling slows down, units per second per second.
const DECELERATION: f32 = 1000.0;

component! {
    /// A scroll container. `horizontal_mode` and `vertical_mode` (`SCROLL_MODE_*`) decide when
    /// each bar shows, whether it reserves room and whether the content's minimum reaches the
    /// container's; `custom_step` (x, y) is the bars' step (below 0: theirs); `deadzone` is how
    /// far a finger moves before it scrolls; with `horizontal_by_default` the wheel scrolls
    /// sideways (Shift swaps back). `follow_focus` scrolls a focused descendant into view;
    /// `draw_focus_border` draws the `focus` box over the content while the container or a
    /// descendant shows the focus (and keeps the content inside its margins). `hint_mode`
    /// (`SCROLL_HINT_MODE_*`) shows shadows at the edges with more content, tiled with
    /// `tile_hint`.
    ///
    /// Written by `luna.ui`: `scroll` (the whole-pixel offset the content is placed at, the
    /// bars' values truncated), `followed` (the focused descendant last seen) and the finger
    /// drag state: `finger` (its id + 1; 0 none), `drag_at`, `drag_from`, `drag_accum`,
    /// `last_accum`, `drag_speed`, `since_motion`, `touching`, `decelerating` (flung) and
    /// `beyond_deadzone`.
    pub struct UiScroll {
        pub followed: Option<Entity>,
        pub finger: u64,
        pub custom_step: [f32; 2],
        pub drag_at: [f32; 2],
        pub drag_from: [f32; 2],
        pub drag_accum: [f32; 2],
        pub last_accum: [f32; 2],
        pub drag_speed: [f32; 2],
        pub scroll: [i32; 2],
        pub deadzone: i32,
        pub since_motion: f32,
        pub horizontal_mode: u8,
        pub vertical_mode: u8,
        pub hint_mode: u8,
        pub tile_hint: bool,
        pub follow_focus: bool,
        pub horizontal_by_default: bool,
        pub draw_focus_border: bool,
        pub touching: bool,
        pub decelerating: bool,
        pub beyond_deadzone: bool,
    }
}

impl Default for UiScroll {
    fn default() -> Self {
        UiScroll {
            followed: None,
            finger: 0,
            custom_step: [-1.0; 2],
            drag_at: [0.0; 2],
            drag_from: [0.0; 2],
            drag_accum: [0.0; 2],
            last_accum: [0.0; 2],
            drag_speed: [0.0; 2],
            scroll: [0; 2],
            deadzone: 0,
            since_motion: 0.0,
            horizontal_mode: SCROLL_MODE_AUTO,
            vertical_mode: SCROLL_MODE_AUTO,
            hint_mode: SCROLL_HINT_MODE_DISABLED,
            tile_hint: false,
            follow_focus: false,
            horizontal_by_default: false,
            draw_focus_border: false,
            touching: false,
            decelerating: false,
            beyond_deadzone: false,
        }
    }
}

component! {
    /// Input of `luna.ui.scroll.v1` `set_scroll`.
    #[derive(Default)]
    pub struct ScrollSet { pub node: Option<Entity>, pub value: i32, pub vertical: u32 }
}

component! {
    /// Input of `luna.ui.scroll.v1` `ensure_visible`.
    #[derive(Default)]
    pub struct ScrollEnsure { pub node: Option<Entity>, pub control: Option<Entity> }
}

component! {
    /// Output of the `luna.ui.scroll.v1` entries.
    #[derive(Default)]
    pub struct ScrollDone {}
}

luna_app::api_facade! {
    /// Typed calls into `luna.ui.scroll.v1`: scrolling scroll containers from any module.
    pub mod scroll_api = "luna.ui.scroll.v1" {
        0 => fn set_scroll(ScrollSet) -> ScrollDone;
        1 => fn ensure_visible(ScrollEnsure) -> ScrollDone;
    }
}

/// Provides `luna.ui.scroll.v1`.
pub(crate) fn provide(ctx: &mut luna_app::ModuleContext) -> Result<(), luna_app::ModuleError> {
    ctx.provide_api(include_str!("../../api/luna.ui.scroll.v1.luna"), entry)
}

fn entry(call: &mut luna_app::ApiCall) -> i32 {
    use luna_abi::status::{INVALID, NOT_FOUND, OK, WRONG_PHASE};
    let scroller = |w: &World, e: Option<Entity>| {
        e.filter(|&e| {
            w.contains(e) && w.get::<UiScroll>(e).is_some() && w.get::<UiNode>(e).is_some()
        })
    };
    let done = match call.entry {
        0 => {
            let Ok(i) = call.input::<ScrollSet>() else {
                return INVALID;
            };
            let Some(w) = call.world.write() else {
                return WRONG_PHASE;
            };
            match scroller(w, i.node) {
                Some(e) => {
                    let axis = (i.vertical != 0) as usize;
                    set_scroll(w, e, axis, i.value).map_or(INVALID, |_| OK)
                }
                None => NOT_FOUND,
            }
        }
        _ => {
            let Ok(i) = call.input::<ScrollEnsure>() else {
                return INVALID;
            };
            let Some(w) = call.world.write() else {
                return WRONG_PHASE;
            };
            match (scroller(w, i.node), i.control.filter(|&c| w.contains(c))) {
                (None, _) => NOT_FOUND,
                (Some(e), Some(c)) if ensure_control_visible(w, e, c).is_ok() => OK,
                _ => INVALID,
            }
        }
    };
    if done != OK {
        return done;
    }
    call.output(&ScrollDone {})
}

pub(crate) fn register(world: &mut World) {
    world.register::<UiScroll>();
}

/// Defines the kind `scroll_container` when it is missing.
pub(crate) fn define_kinds(world: &mut World) {
    if let Some(e) = kinds::define(world, "scroll_container", "ScrollContainer") {
        let mouse = UiMouse {
            filter: MOUSE_PASS,
            ..UiMouse::default()
        };
        let canvas = UiCanvas {
            clip_contents: true,
            ..UiCanvas::default()
        };
        world.insert(e, (UiScroll::default(), mouse, canvas));
    }
}

/// The theme items a scroll container reads.
pub(crate) fn theme_items(world: &World, e: Entity) -> Option<&'static [(u8, &'static str)]> {
    world
        .get::<UiScroll>(e)
        .map(|_| -> &'static [(u8, &'static str)] {
            &[
                (DATA_STYLEBOX, "panel"),
                (DATA_STYLEBOX, "focus"),
                (DATA_ICON, "scroll_hint_vertical"),
                (DATA_ICON, "scroll_hint_horizontal"),
                (DATA_COLOR, "scroll_hint_vertical_color"),
                (DATA_COLOR, "scroll_hint_horizontal_color"),
                (DATA_CONSTANT, "scrollbar_h_separation"),
                (DATA_CONSTANT, "scrollbar_v_separation"),
            ]
        })
}

fn scroll_of(world: &World, e: Entity) -> Result<UiScroll, String> {
    world
        .get::<UiScroll>(e)
        .copied()
        .filter(|_| world.get::<UiNode>(e).is_some())
        .ok_or_else(|| format!("entity {} is no scroll container", e.to_bits()))
}

/// Writes `v` unless `e` holds it already; returns whether it wrote.
fn put<T: luna_ecs::Component + PartialEq>(world: &mut World, e: Entity, v: T) -> bool {
    let differs = world.get::<T>(e) != Some(&v);
    if differs {
        world.insert(e, (v,));
    }
    differs
}

/// The parts of scroll container `e` in `PARTS` order, when it has them all.
fn find_parts(world: &World, e: Entity) -> Option<[Entity; 5]> {
    let kids = tree::children(world, e);
    let mut out = [e; 5];
    for (i, name) in PARTS.iter().enumerate() {
        let sym = world.symbol(name)?.0;
        out[i] = *kids.iter().find(|&&k| {
            world
                .get::<UiPart>(k)
                .is_some_and(|p| p.owner == Some(e) && p.part == sym)
        })?;
    }
    Some(out)
}

/// The parts of scroll container `e`, spawned when missing and kept after its content.
fn ensure_parts(world: &mut World, e: Entity) -> [Entity; 5] {
    let kids = tree::children(world, e);
    let mut out = [e; 5];
    for (i, name) in PARTS.iter().enumerate() {
        let sym = world.intern(name).0;
        let found = kids.iter().copied().find(|&k| {
            world
                .get::<UiPart>(k)
                .is_some_and(|p| p.owner == Some(e) && p.part == sym)
        });
        out[i] = match found {
            Some(p) => p,
            None => spawn_part(world, e, name, sym),
        };
    }
    if !tree::children(world, e).ends_with(&out) {
        for p in out {
            world
                .attach(p, e, None)
                .expect("a scroll container part attaches to its container");
        }
    }
    out
}

fn spawn_part(world: &mut World, e: Entity, name: &str, part: u32) -> Entity {
    let kind = match name {
        H_SCROLL_PART => "hscroll_bar",
        V_SCROLL_PART => "vscroll_bar",
        FOCUS_PART => "panel",
        _ => "texture_rect",
    };
    let p = spawn(world, kind, Some(e)).expect("a scroll container is a node");
    world.get_mut::<UiNode>(p).unwrap().flags |= NODE_PART;
    world.get_mut::<UiFocus>(p).unwrap().mode = FOCUS_NONE;
    world.insert(
        p,
        (UiPart {
            owner: Some(e),
            part,
        },),
    );
    if !matches!(name, H_SCROLL_PART | V_SCROLL_PART) {
        world.get_mut::<UiMouse>(p).unwrap().filter = MOUSE_IGNORE;
        world.get_mut::<UiCanvas>(p).unwrap().visible = false;
    }
    if kind == "texture_rect" {
        world.get_mut::<UiTextureRect>(p).unwrap().expand_mode = EXPAND_IGNORE_SIZE;
    }
    p
}

/// The horizontal and vertical scroll bars of scroll container `e` (Godot's `get_h_scroll_bar`
/// and `get_v_scroll_bar`), spawned with its other parts when it has none yet.
pub fn scroll_bars(world: &mut World, e: Entity) -> Result<[Entity; 2], String> {
    scroll_of(world, e)?;
    let p = ensure_parts(world, e);
    Ok([p[2], p[3]])
}

fn bar_value(world: &World, bar: Entity) -> f64 {
    world.get::<UiRange>(bar).map_or(0.0, |r| r.value)
}

/// The scroll position of scroll container `e` in whole pixels (Godot's `get_h_scroll`,
/// `get_v_scroll`): its bars' values, truncated.
pub fn scroll_offset(world: &mut World, e: Entity) -> Result<[i32; 2], String> {
    let [h, v] = scroll_bars(world, e)?;
    Ok([bar_value(world, h) as i32, bar_value(world, v) as i32])
}

/// Scrolls scroll container `e` along `axis` (0 horizontal, 1 vertical) to `px`, clamped to the
/// bar's range (Godot's `set_h_scroll` / `set_v_scroll`): the bar emits `value_changed` when it
/// moved, and a finger drag or fling ends (`scroll_ended` when it had scrolled).
pub fn set_scroll(world: &mut World, e: Entity, axis: usize, px: i32) -> Result<(), String> {
    if axis > 1 {
        return Err(format!("axis {axis} is not 0 or 1"));
    }
    let bars = scroll_bars(world, e)?;
    range::set(world, bars[axis], px as f64, Some(events::CAUSE_API))?;
    cancel_drag(world, e, events::CAUSE_API);
    Ok(())
}

/// Whether `a` is a strict UI ancestor of `b`.
fn is_ancestor(world: &World, a: Entity, b: Entity) -> bool {
    std::iter::successors(tree::parent(world, b), |&x| tree::parent(world, x)).any(|x| x == a)
}

fn is_rtl(world: &World, e: Entity) -> bool {
    world
        .get::<UiGlobal>(e)
        .is_some_and(|g| g.flags & GLOBAL_RTL != 0)
}

fn size_of(world: &World, e: Entity) -> [f32; 2] {
    world.get::<UiRect>(e).map_or([0.0; 2], |r| r.size)
}

fn shown(world: &World, e: Entity) -> bool {
    world.get::<UiCanvas>(e).is_some_and(|c| c.visible)
}

/// Scrolls scroll container `e` by the least that shows descendant `c` whole, from the last
/// layout (Godot's `ensure_control_visible`); a control larger than the view shows its end.
pub fn ensure_control_visible(world: &mut World, e: Entity, c: Entity) -> Result<(), String> {
    scroll_of(world, e)?;
    if !is_ancestor(world, e, c) {
        return Err(format!(
            "entity {} is not inside the scroll container",
            c.to_bits()
        ));
    }
    let [h, v] = scroll_bars(world, e)?;
    let [a, b, cc, d, x, y] = world.get::<UiGlobal>(c).map_or(IDENTITY, |g| g.xform);
    let cs = size_of(world, c);
    let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
    for [px, py] in [[0.0, 0.0], [cs[0], 0.0], [0.0, cs[1]], cs] {
        let root = [a * px + cc * py + x, b * px + d * py + y];
        let p = input::local_point(world, e, root).unwrap_or(root);
        for i in 0..2 {
            lo[i] = lo[i].min(p[i]);
            hi[i] = hi[i].max(p[i]);
        }
    }
    let size = size_of(world, e);
    let side = if shown(world, v) {
        size_of(world, v)[0]
    } else {
        0.0
    };
    let bottom = if shown(world, h) {
        size_of(world, h)[1]
    } else {
        0.0
    };
    let rtl = is_rtl(world, e);
    let dx = (lo[0] - if rtl { side } else { 0.0 })
        .min(0.0)
        .max(hi[0] - size[0] + if rtl { 0.0 } else { side });
    let dy = lo[1].min(0.0).max(hi[1] - size[1] + bottom);
    let [sh, sv] = scroll_offset(world, e)?;
    set_scroll(world, e, 0, (sh as f32 + dx) as i32)?;
    set_scroll(world, e, 1, (sv as f32 + dy) as i32)
}

fn margins_of(world: &World, e: Entity, name: &str) -> [f32; 4] {
    let b = value(world, e, DATA_STYLEBOX, name).entity();
    let sb = b.and_then(|b| StyleBox::get(world, b));
    std::array::from_fn(|s| sb.map_or(0.0, |sb| sb.margin(s)))
}

/// What a scroll container's layout reads: its modes, margins, bars and scroll position.
#[derive(Clone, Debug, PartialEq)]
pub struct Scroll {
    /// `horizontal_mode`, `vertical_mode`.
    pub modes: [u8; 2],
    /// Left, top, right, bottom: the `panel` box's margins, each raised to the `focus` box's
    /// with `draw_focus_border`.
    pub margins: [f32; 4],
    pub panel_min: [f32; 2],
    /// The minimum sizes of the horizontal and vertical bars.
    pub bar_min: [[f32; 2]; 2],
    /// The same capped by the bars' maximums.
    pub bar_bound: [[f32; 2]; 2],
    /// Whether each bar shows now.
    pub bar_shown: [bool; 2],
    /// `scrollbar_h_separation`, `scrollbar_v_separation`.
    pub sep: [f32; 2],
    pub scroll: [i32; 2],
    /// The bars' values.
    pub values: [f64; 2],
    /// The container's combined maximum.
    pub max: [f32; 2],
    pub hint_mode: u8,
    /// The sizes of the vertical and horizontal hint textures.
    pub hint_size: [[f32; 2]; 2],
}

impl Scroll {
    pub fn of(world: &World, e: Entity, s: &UiScroll) -> Scroll {
        let mut margins = margins_of(world, e, "panel");
        let panel_min = [margins[0] + margins[2], margins[1] + margins[3]];
        if s.draw_focus_border {
            let focus = margins_of(world, e, "focus");
            for (m, f) in margins.iter_mut().zip(focus) {
                *m = m.max(f);
            }
        }
        let parts = find_parts(world, e);
        let bar = |i: usize| parts.map(|p| p[2 + i]);
        let kid = |i: usize| bar(i).map(|b| layout::arrangers::kid(world, b));
        let sep = |name| value(world, e, DATA_CONSTANT, name).int() as f32;
        let hint = |name| {
            let t = value(world, e, DATA_ICON, name).entity();
            texture_size(world, t).map(|v| v as f32)
        };
        Scroll {
            modes: [s.horizontal_mode, s.vertical_mode],
            margins,
            panel_min,
            bar_min: [0, 1].map(|i| kid(i).map_or([0.0; 2], |k| k.measure.min)),
            bar_bound: [0, 1].map(|i| kid(i).map_or([0.0; 2], |k| k.bound_min())),
            bar_shown: [0, 1].map(|i| bar(i).is_some_and(|b| shown(world, b))),
            sep: [sep("scrollbar_h_separation"), sep("scrollbar_v_separation")],
            scroll: s.scroll,
            values: [0, 1].map(|i| bar(i).map_or(0.0, |b| bar_value(world, b))),
            max: world.get::<UiMeasure>(e).map_or([-1.0; 2], |m| m.max),
            hint_mode: s.hint_mode,
            hint_size: [hint("scroll_hint_vertical"), hint("scroll_hint_horizontal")],
        }
    }

    fn margins_total(&self) -> [f32; 2] {
        let [l, t, r, b] = self.margins;
        [l + r, t + b]
    }

    /// Godot's `_get_minimum_size` over the content's largest minimum (or desired) size: only
    /// disabled and maximize-first axes hold the content, plus the other bar where it would
    /// show.
    fn minimum(&self, size: [f32; 2], largest: [f32; 2]) -> [f32; 2] {
        let would_show = |a: usize| {
            matches!(self.modes[a], SCROLL_MODE_SHOW_ALWAYS | SCROLL_MODE_RESERVE)
                || matches!(self.modes[a], SCROLL_MODE_AUTO | SCROLL_MODE_MAXIMIZE_FIRST)
                    && largest[a] > size[a]
        };
        let mut m = [0.0; 2];
        for a in 0..2 {
            let content = match self.modes[a] {
                SCROLL_MODE_DISABLED => largest[a],
                SCROLL_MODE_MAXIMIZE_FIRST if self.max[a] >= 0.0 => largest[a].min(self.max[a]),
                SCROLL_MODE_MAXIMIZE_FIRST => largest[a],
                _ => continue,
            };
            let other = 1 - a;
            m[a] = content
                + if would_show(other) {
                    self.bar_min[other][a] + self.sep[a]
                } else {
                    0.0
                };
        }
        let t = self.margins_total();
        [m[0] + t[0], m[1] + t[1]]
    }

    pub fn measure(&self, size: [f32; 2], kids: &[Kid]) -> ([f32; 2], [f32; 2]) {
        (
            self.minimum(size, largest(kids, |k| k.bound_min())),
            self.minimum(size, largest(kids, |k| k.measure.desired)),
        )
    }

    /// Which bars show for content of `largest` in a container of `size` (Godot's
    /// `_update_scrollbars`).
    pub fn bars_shown(&self, size: [f32; 2], largest: [f32; 2]) -> [bool; 2] {
        let t = self.margins_total();
        std::array::from_fn(|a| {
            self.modes[a] == SCROLL_MODE_SHOW_ALWAYS
                || matches!(
                    self.modes[a],
                    SCROLL_MODE_AUTO | SCROLL_MODE_RESERVE | SCROLL_MODE_MAXIMIZE_FIRST
                ) && largest[a] > size[a] - t[a]
        })
    }

    /// Every content child at its minimum (the view's size along an expanding axis), moved by
    /// the scroll position, inside the margins and the room the bars take.
    pub fn slots(&self, size: [f32; 2], me: &Me, kids: &[Kid]) -> Vec<UiRect> {
        let shows = self.bars_shown(size, largest(kids, |k| k.bound_min()));
        let [l, t, ..] = self.margins;
        let total = self.margins_total();
        let mut area = [size[0] - total[0], size[1] - total[1]];
        let mut ofs = [l, t];
        if shows[0] || self.modes[0] == SCROLL_MODE_RESERVE {
            area[1] -= self.bar_min[0][1] + self.sep[1];
        }
        if shows[1] || self.modes[1] == SCROLL_MODE_RESERVE {
            let width = (self.bar_min[1][0] + self.sep[0]) as i32 as f32;
            area[0] -= width;
            if me.rtl {
                ofs[0] += width;
            }
        }
        kids.iter()
            .map(|k| {
                let min = k.measure.min;
                let mut r = UiRect {
                    position: [-self.scroll[0] as f32, -self.scroll[1] as f32],
                    size: min,
                };
                for a in 0..2 {
                    if k.place.size_flags[a] & SIZE_EXPAND != 0 {
                        r.size[a] = area[a].max(min[a]);
                        if k.measure.max[a] >= 0.0 {
                            r.size[a] = r.size[a].min(k.measure.max[a]);
                        }
                    }
                    r.position[a] = (r.position[a] + ofs[a]).floor();
                }
                r
            })
            .collect()
    }

    /// What the children's maximum loses: the panel and the bars that show or reserve room.
    pub fn inner_less(&self) -> [f32; 2] {
        let mut less = self.panel_min;
        if self.bar_shown[0] || self.modes[0] == SCROLL_MODE_RESERVE {
            less[1] += self.bar_min[0][1] + self.sep[1];
        }
        if self.bar_shown[1] || self.modes[1] == SCROLL_MODE_RESERVE {
            less[0] += self.bar_min[1][0] + self.sep[0];
        }
        less
    }

    /// Whether the hints are the vertical ones, and whether the top / left and bottom / right
    /// hints show (Godot's `_update_scroll_hints`: no hint while both axes scroll).
    fn hints(&self, size: [f32; 2], largest: [f32; 2], rtl: bool) -> (bool, [bool; 2]) {
        let t = self.margins_total();
        let view = [size[0] - t[0], size[1] - t[1]];
        let [h, v] = self.values.map(|v| v as f32);
        let below = [
            h < largest[0] - view[0] - 1.0,
            v < largest[1] - view[1] - 1.0,
        ];
        let show_h = h > 1.0 || below[0];
        let show_v = v > 1.0 || below[1];
        let mode = self.hint_mode;
        let (first, last) = if rtl && !show_v {
            (
                SCROLL_HINT_MODE_BOTTOM_AND_RIGHT,
                SCROLL_HINT_MODE_TOP_AND_LEFT,
            )
        } else {
            (
                SCROLL_HINT_MODE_TOP_AND_LEFT,
                SCROLL_HINT_MODE_BOTTOM_AND_RIGHT,
            )
        };
        let on = |m| mode == SCROLL_HINT_MODE_ALL || mode == m;
        if show_v {
            (
                true,
                [
                    !show_h && on(first) && v > 1.0,
                    !show_h && on(last) && below[1],
                ],
            )
        } else {
            (false, [on(first) && h > 1.0, on(last) && below[0]])
        }
    }
}

/// The rects of scroll container `e`'s parts in a container of `size`, for layout: the bars
/// along the bottom and the end edge inside the margins, the hints at the edges and the focus
/// ring over everything.
pub(crate) fn place_parts(
    world: &World,
    e: Entity,
    sc: &Scroll,
    size: [f32; 2],
    rtl: bool,
    kids: &[Kid],
) -> Vec<(Entity, UiRect)> {
    let Some([tl, br, h, v, focus]) = find_parts(world, e) else {
        return vec![];
    };
    let biggest = largest(kids, |k| k.bound_min());
    let shows = sc.bars_shown(size, biggest);
    let hmin = if shows[0] { sc.bar_bound[0] } else { [0.0; 2] };
    let vmin = if shows[1] { sc.bar_bound[1] } else { [0.0; 2] };
    let [l, t, r, b] = sc.margins;
    let (lmar, rmar) = if rtl { (r, l) } else { (l, r) };
    // Logical x ranges, mirrored under RTL.
    let rect = |x0: f32, x1: f32, y0: f32, y1: f32| {
        let x = if rtl { size[0] - x1 } else { x0 };
        UiRect {
            position: [x, y0],
            size: [x1 - x0, y1 - y0],
        }
    };
    let (w, ht) = (size[0], size[1]);
    let mut out = vec![
        (h, rect(lmar, w - rmar - vmin[0], ht - hmin[1] - b, ht - b)),
        (v, rect(w - vmin[0] - rmar, w - rmar, t, ht - hmin[1] - b)),
        (
            focus,
            UiRect {
                position: [0.0; 2],
                size,
            },
        ),
    ];
    let (vertical, _) = sc.hints(size, biggest, rtl);
    let at = |x: f32, y: f32, sw: f32, sh: f32| UiRect {
        position: [x, y],
        size: [sw, sh],
    };
    if vertical {
        let th = sc.hint_size[0][1];
        out.push((tl, at(0.0, 0.0, w, th)));
        out.push((br, at(0.0, ht - th, w, th)));
    } else {
        let tw = sc.hint_size[1][0];
        out.push((tl, at(0.0, 0.0, tw, ht)));
        out.push((br, at(w - tw, 0.0, tw, ht)));
    }
    out
}

/// The node whose UI root `e` is in holds the focus, when it shows it.
fn focus_in(world: &World, e: Entity) -> Option<Entity> {
    let top = std::iter::successors(Some(e), |&x| tree::parent(world, x)).last()?;
    input::focus_owner(world, top)
}

fn time_delta(world: &World) -> f32 {
    let core = world.find_singleton(luna_ecs::CORE);
    core.and_then(|c| world.get::<luna_ecs::Time>(c))
        .map_or(0.0, |t| t.delta as f32)
}

/// Before layout: keeps every scroll container's parts and bar steps, runs flings and finger
/// sampling, follows the focus and moves the content to the bars' values.
pub(crate) fn sync(world: &mut World) {
    // shortcut: every scroll container is visited each frame; follow change logs when scroll
    // containers are many.
    let dt = time_delta(world);
    for (e, s) in all::<UiScroll>(world) {
        if world.get::<UiNode>(e).is_none() {
            continue;
        }
        let parts = ensure_parts(world, e);
        for (i, &bar) in parts[2..4].iter().enumerate() {
            if let Some(&b) = world.get::<UiScrollBar>(bar) {
                let custom_step = s.custom_step[i] as f64;
                put(world, bar, UiScrollBar { custom_step, ..b });
            }
        }
        if dt > 0.0 {
            tick(world, e, parts[2], parts[3], dt);
        }
        follow(world, e);
        let s = *world.get::<UiScroll>(e).unwrap();
        let scroll = [
            bar_value(world, parts[2]) as i32,
            bar_value(world, parts[3]) as i32,
        ];
        put(world, e, UiScroll { scroll, ..s });
    }
}

/// Scrolls a newly focused descendant into view while `follow_focus`.
fn follow(world: &mut World, e: Entity) {
    let s = *world.get::<UiScroll>(e).unwrap();
    let owner = focus_in(world, e).filter(|&o| is_ancestor(world, e, o));
    if owner == s.followed {
        return;
    }
    put(
        world,
        e,
        UiScroll {
            followed: owner,
            ..s
        },
    );
    if let Some(o) = owner
        && s.follow_focus
    {
        let _ = ensure_control_visible(world, e, o);
    }
}

/// One frame of finger scrolling: while the finger is down, how fast it moved; after a fling,
/// the content glides on, slowing down, until both axes stop or reach an end.
fn tick(world: &mut World, e: Entity, h: Entity, v: Entity, dt: f32) {
    let mut s = *world.get::<UiScroll>(e).unwrap();
    if !s.touching {
        return;
    }
    if !s.decelerating {
        if s.since_motion == 0.0 || s.since_motion > 0.1 {
            s.drag_speed = std::array::from_fn(|i| (s.drag_accum[i] - s.last_accum[i]) / dt);
            s.last_accum = s.drag_accum;
        }
        s.since_motion += dt;
        // shortcut: the finger state lives in `UiScroll`, so a held finger re-sorts the container
        // each frame; move it to a component layout does not track when content gets large.
        put(world, e, s);
        return;
    }
    let bars = [h, v];
    let mut off = [false; 2];
    let mut pos = [0.0f32; 2];
    for i in 0..2 {
        let r = world.get::<UiRange>(bars[i]).copied().unwrap_or_default();
        pos[i] = r.value as f32 + s.drag_speed[i] * dt;
        let end = (r.max - r.page) as f32;
        if pos[i] < 0.0 {
            pos[i] = 0.0;
            off[i] = true;
        }
        if pos[i] > end {
            pos[i] = end;
            off[i] = true;
        }
    }
    let modes = [s.horizontal_mode, s.vertical_mode];
    for i in 0..2 {
        if modes[i] != SCROLL_MODE_DISABLED {
            range::scroll_to(world, bars[i], pos[i] as f64, events::CAUSE_API);
        }
        let sign = if s.drag_speed[i] < 0.0 { -1.0 } else { 1.0 };
        let left = s.drag_speed[i].abs() - DECELERATION * dt;
        off[i] |= left < 0.0;
        s.drag_speed[i] = sign * left;
    }
    put(world, e, s);
    if off[0] && off[1] {
        cancel_drag(world, e, events::CAUSE_API);
    }
}

/// Ends a finger drag or fling (Godot's `_cancel_drag`); `scroll_ended` when it had scrolled.
fn cancel_drag(world: &mut World, e: Entity, cause: u32) {
    let Some(&s) = world.get::<UiScroll>(e) else {
        return;
    };
    put(
        world,
        e,
        UiScroll {
            touching: false,
            decelerating: false,
            drag_speed: [0.0; 2],
            drag_accum: [0.0; 2],
            last_accum: [0.0; 2],
            drag_from: [0.0; 2],
            beyond_deadzone: false,
            ..s
        },
    );
    if s.beyond_deadzone {
        let ev = events::event(world, "scroll_ended", cause, e);
        events::emit(world, ev, &[]);
    }
}

/// A finger drag starts scrolling: presses below the container end (Godot's
/// `NOTIFICATION_SCROLL_BEGIN`), then `scroll_started`.
fn begin_scroll(world: &mut World, e: Entity, cause: u32) {
    let mut stack = tree::children(world, e);
    while let Some(d) = stack.pop() {
        widgets::button::end_press(world, d, cause);
        stack.extend(tree::children(world, d));
    }
    let ev = events::event(world, "scroll_started", cause, e);
    events::emit(world, ev, &[]);
}

fn cause_of(r: &InputEvent) -> u32 {
    if r.cause == INPUT_CAUSE_AGENT {
        events::CAUSE_AGENT
    } else {
        events::CAUSE_POINTER
    }
}

fn shift_held(world: &World) -> bool {
    // shortcut: the modifiers at the end of the frame's input, as the view panner reads them.
    world
        .find_singleton(PLATFORM)
        .and_then(|p| world.get::<KeyboardState>(p))
        .is_some_and(|k| k.modifiers & MOD_SHIFT != 0)
}

/// Scrolls `bar` by `pages` eighths of its page.
fn by_pages(world: &mut World, bar: Entity, pages: f64, cause: u32) {
    let page = world.get::<UiRange>(bar).map_or(0.0, |r| r.page);
    range::scroll(world, bar, page / PAGE_DIVISOR * pages, cause);
}

/// Pointer input on scroll container `e`: the wheel and pan gestures scroll it, a finger drags
/// it. Returns whether the record moved it (so a container at its end lets the wheel go on to
/// the one around it).
pub(crate) fn pointer(world: &mut World, e: Entity, rec: &InputEvent, at: [f32; 2]) -> bool {
    let Some(&s) = world.get::<UiScroll>(e) else {
        return false;
    };
    let Some(parts) = find_parts(world, e) else {
        return false;
    };
    let [h, v] = [parts[2], parts[3]];
    let before = [bar_value(world, h), bar_value(world, v)];
    let enabled = [
        s.horizontal_mode != SCROLL_MODE_DISABLED,
        s.vertical_mode != SCROLL_MODE_DISABLED,
    ];
    let cause = cause_of(rec);
    match rec.kind {
        INPUT_WHEEL => {
            let swap = s.horizontal_by_default != shift_held(world);
            // Up and down scroll vertically unless swapped or the vertical bar is hidden.
            if rec.dy != 0.0 {
                let pages = -rec.dy.signum() as f64 * rec.dy.abs() as f64;
                let v_hidden = !shown(world, v) && s.vertical_mode != SCROLL_MODE_SHOW_NEVER;
                if enabled[0] && swap || v_hidden {
                    by_pages(world, h, pages, cause);
                } else if enabled[1] {
                    by_pages(world, v, pages, cause);
                }
            }
            if rec.dx != 0.0 {
                let pages = rec.dx as f64;
                let h_hidden = !shown(world, h) && s.horizontal_mode != SCROLL_MODE_SHOW_NEVER;
                if enabled[1] && swap || h_hidden {
                    by_pages(world, v, pages, cause);
                } else if enabled[0] {
                    by_pages(world, h, pages, cause);
                }
            }
        }
        INPUT_PAN => {
            if enabled[0] {
                by_pages(world, h, rec.dx as f64, cause);
            }
            if enabled[1] {
                by_pages(world, v, rec.dy as f64, cause);
            }
        }
        INPUT_TOUCH => touch(world, e, s, rec, at, enabled, before),
        _ => return false,
    }
    let after = [bar_value(world, h), bar_value(world, v)];
    after != before
}

/// A finger on scroll container `e` (the first one down drives it): down starts a drag, moves
/// past the dead zone scroll by the finger's travel, lifting it flings the content on.
fn touch(
    world: &mut World,
    e: Entity,
    mut s: UiScroll,
    rec: &InputEvent,
    at: [f32; 2],
    enabled: [bool; 2],
    from: [f64; 2],
) {
    let (down, up) = input::touch_phase(world, rec);
    let finger = rec.id + 1;
    let cause = cause_of(rec);
    if down {
        if s.finger != 0 {
            return;
        }
        if s.touching {
            cancel_drag(world, e, cause);
            s = *world.get::<UiScroll>(e).unwrap();
        }
        put(
            world,
            e,
            UiScroll {
                finger,
                drag_at: at,
                drag_from: from.map(|v| v as f32),
                drag_speed: [0.0; 2],
                drag_accum: [0.0; 2],
                last_accum: [0.0; 2],
                touching: true,
                decelerating: false,
                beyond_deadzone: false,
                since_motion: 0.0,
                ..s
            },
        );
        return;
    }
    if s.finger != finger {
        return;
    }
    if up {
        put(world, e, UiScroll { finger: 0, ..s });
        if s.touching {
            if s.drag_speed == [0.0; 2] {
                cancel_drag(world, e, cause);
            } else {
                let s = *world.get::<UiScroll>(e).unwrap();
                put(
                    world,
                    e,
                    UiScroll {
                        decelerating: true,
                        ..s
                    },
                );
            }
        }
        return;
    }
    if !s.touching || s.decelerating {
        return;
    }
    let motion = [at[0] - s.drag_at[0], at[1] - s.drag_at[1]];
    s.drag_at = at;
    for (acc, m) in s.drag_accum.iter_mut().zip(motion) {
        *acc -= m;
    }
    let dead = s.deadzone as f32;
    let past = (0..2).any(|i| enabled[i] && s.drag_accum[i].abs() > dead);
    if s.beyond_deadzone || past {
        if !s.beyond_deadzone {
            put(world, e, s);
            begin_scroll(world, e, cause);
            s.beyond_deadzone = true;
            s.drag_accum = motion.map(|m| -m);
        }
        let Some(parts) = find_parts(world, e) else {
            return;
        };
        for i in 0..2 {
            if enabled[i] {
                let to = (s.drag_from[i] + s.drag_accum[i]) as f64;
                range::scroll_to(world, parts[2 + i], to, cause);
            } else {
                s.drag_accum[i] = 0.0;
            }
        }
        s.since_motion = 0.0;
    }
    put(world, e, s);
}

/// After layout: shows the bars the content needs and sets their ranges, places the content
/// at the bars' values, and shows the hints and the focus ring. Returns whether anything a
/// layout reads changed.
pub(crate) fn after_layout(world: &mut World) -> bool {
    let mut changed = false;
    for (e, s) in all::<UiScroll>(world) {
        if world.get::<UiNode>(e).is_none() {
            continue;
        }
        let Some([tl, br, h, v, focus]) = find_parts(world, e) else {
            continue;
        };
        let sc = Scroll::of(world, e, &s);
        let size = size_of(world, e);
        let kids: Vec<Kid> = layout::arrangers::arranged(world, e)
            .into_iter()
            .map(|k| layout::arrangers::kid(world, k))
            .collect();
        let biggest = largest(&kids, |k| k.bound_min());
        let shows = sc.bars_shown(size, biggest);
        let t = sc.margins_total();
        let view = [size[0] - t[0], size[1] - t[1]];
        let bars = [h, v];
        for i in 0..2 {
            let c = *world.get::<UiCanvas>(bars[i]).unwrap();
            changed |= put(
                world,
                bars[i],
                UiCanvas {
                    visible: shows[i],
                    ..c
                },
            );
        }
        for i in 0..2 {
            let other = 1 - i;
            let room = if shows[other] {
                view[i] - sc.bar_bound[other][i]
            } else {
                view[i]
            };
            let r = *world.get::<UiRange>(bars[i]).unwrap();
            let max = (biggest[i] as f64).max(r.min);
            let page = (room as f64).clamp(0.0, max - r.min);
            put(world, bars[i], UiRange { max, page, ..r });
            let _ = range::set(world, bars[i], r.value, Some(events::CAUSE_API));
        }
        let s = *world.get::<UiScroll>(e).unwrap();
        let scroll = [bar_value(world, h) as i32, bar_value(world, v) as i32];
        changed |= put(world, e, UiScroll { scroll, ..s });
        // The hints read the values as they are now.
        let sc = Scroll::of(world, e, &s);
        let (vertical, on) = sc.hints(size, biggest, is_rtl(world, e));
        let (icon, colour) = if vertical {
            ("scroll_hint_vertical", "scroll_hint_vertical_color")
        } else {
            ("scroll_hint_horizontal", "scroll_hint_horizontal_color")
        };
        let texture = value(world, e, DATA_ICON, icon).entity();
        let color = value(world, e, DATA_COLOR, colour).color();
        let stretch_mode = if s.tile_hint {
            STRETCH_TILE
        } else {
            STRETCH_SCALE
        };
        for (i, p) in [tl, br].into_iter().enumerate() {
            let tr = *world.get::<UiTextureRect>(p).unwrap();
            put(
                world,
                p,
                UiTextureRect {
                    texture,
                    stretch_mode,
                    flip_h: !vertical && i == 1,
                    flip_v: vertical && i == 1,
                    ..tr
                },
            );
            let m = world.get::<UiModulate>(p).copied().unwrap_or_default();
            put(world, p, UiModulate { color, ..m });
            let c = *world.get::<UiCanvas>(p).unwrap();
            changed |= put(
                world,
                p,
                UiCanvas {
                    visible: on[i],
                    ..c
                },
            );
        }
        let ring = s.draw_focus_border
            && focus_in(world, e).is_some_and(|o| {
                (o == e || is_ancestor(world, e, o))
                    && world
                        .get::<UiState>(o)
                        .is_some_and(|st| st.flags & STATE_FOCUS_VISIBLE != 0)
            });
        let c = *world.get::<UiCanvas>(focus).unwrap();
        changed |= put(world, focus, UiCanvas { visible: ring, ..c });
        if ring {
            let b = style::resolve(world, e, DATA_STYLEBOX, "focus", "");
            style::set_override(world, focus, "panel", b).expect("the focus ring is a node");
        }
    }
    changed
}

/// Whether node `e` draws as a scroll container.
pub(crate) fn draws(world: &World, e: Entity) -> bool {
    world.get::<UiScroll>(e).is_some()
}

/// What a scroll container draws under its content: its `panel` box.
pub(crate) fn drawing(world: &World, e: Entity) -> Vec<u8> {
    if world.get::<UiScroll>(e).is_none() || world.get::<UiNode>(e).is_none() {
        return vec![];
    }
    let mut l = DrawList::new();
    if let Some(b) = value(world, e, DATA_STYLEBOX, "panel").entity() {
        let s = size_of(world, e);
        l.style_box(b, [0.0, 0.0, s[0], s[1]]);
    }
    l.to_bytes()
}
