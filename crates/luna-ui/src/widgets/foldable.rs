//! Foldable containers (`foldable`, Godot's FoldableContainer) and foldable groups (an entity
//! with `UiFoldableGroup`, Godot's FoldableGroup): a panel under a title bar that folds to the
//! title bar, and accordions that keep one member expanded.
//!
//! The title is the container's `luna-ui::text` blob, shown by a label part `title` that `sync`
//! keeps (text, alignment, direction, overrun and the title's font and colour as its own theme
//! items). Title-bar controls are parts `title_bar`. Before each layout `sync` also hides the
//! content children of a folded container and shows those of an expanded one (Godot sets their
//! `visible` on every sort). The arranger lays the content inside the `panel` box below (or
//! above) the title bar and places the parts; `drawing` paints the boxes and the arrow.

use luna_ecs::{Entity, Registry, component};
use luna_platform_module::{INPUT_CAUSE_AGENT, InputEvent};
use luna_platform_module::{INPUT_MOUSE_BUTTON, INPUT_POINTER_MOVED, INPUT_PRESSED, INPUT_REPEAT};

use crate::draw::DrawList;
use crate::layout::arrangers::split::texture_size;
use crate::layout::arrangers::{Kid, Me, largest};
use crate::style::{
    DATA_COLOR, DATA_CONSTANT, DATA_FONT, DATA_FONT_SIZE, DATA_ICON, DATA_STYLEBOX, StyleBox, value,
};
use crate::text::{TEXT_BLOB, UiLabel};
use crate::*;

/// `UiFoldable::title_position` values.
pub const TITLE_TOP: u8 = 0;
pub const TITLE_BOTTOM: u8 = 1;

/// Part name of the label showing a foldable container's title.
pub const TITLE_PART: &str = "title";
/// Part name of a foldable container's title-bar controls.
pub const TITLE_BAR_PART: &str = "title_bar";

component! {
    /// A foldable container: its content shows while it is not `folded`. `group` is a
    /// `UiFoldableGroup` entity it belongs to. The title bar is at `title_position`
    /// (`TITLE_*`); the title text has `title_alignment` (`text::ALIGN_LEFT`, `_H_CENTER`,
    /// `_RIGHT`), `title_text_direction` (`text::TEXT_DIR_*`) and `title_overrun`
    /// (`text::OVERRUN_*`). `hovered` (written by `luna.ui`) is whether the pointer is over the
    /// title bar.
    #[derive(Default)]
    pub struct UiFoldable {
        pub group: Option<Entity>,
        pub folded: bool,
        pub title_position: u8,
        pub title_alignment: u8,
        pub title_text_direction: u8,
        pub title_overrun: u8,
        pub hovered: bool,
    }
}

component! {
    /// A foldable group: of the foldable containers whose `group` is this entity, at most one is
    /// expanded, and one always is unless `allow_folding_all`.
    #[derive(Default)]
    pub struct UiFoldableGroup { pub allow_folding_all: bool }
}

component! {
    /// Input of `luna.ui.foldable.v1` `set_folded`.
    #[derive(Default)]
    pub struct FoldableFold { pub node: Option<Entity>, pub folded: u32, pub report: u32 }
}

component! {
    /// Input of `luna.ui.foldable.v1` `set_group`.
    #[derive(Default)]
    pub struct FoldableJoin { pub node: Option<Entity>, pub group: Option<Entity> }
}

component! {
    /// Input of `luna.ui.foldable.v1` `set_allow_folding_all`.
    #[derive(Default)]
    pub struct FoldableAllow { pub group: Option<Entity>, pub allow: u32 }
}

component! {
    /// Input of `luna.ui.foldable.v1` `title_bar_control`.
    #[derive(Default)]
    pub struct FoldableTitleControl {
        pub node: Option<Entity>,
        pub control: Option<Entity>,
        pub add: u32,
    }
}

component! {
    /// Output of the `luna.ui.foldable.v1` entries.
    #[derive(Default)]
    pub struct FoldableDone {}
}

luna_app::api! {
    /// Typed calls into `luna.ui.foldable.v1`: folding, groups and title bars from any module.
    pub mod foldable_api = "luna.ui.foldable.v1", minor 0 {
        0 => #[since(0)] #[thread(exclusive)] #[status(OK, NOT_FOUND)]
            fn set_folded(FoldableFold) -> FoldableDone;
        1 => #[since(0)] #[thread(exclusive)] #[status(OK, NOT_FOUND, INVALID)]
            fn set_group(FoldableJoin) -> FoldableDone;
        2 => #[since(0)] #[thread(exclusive)] #[status(OK, NOT_FOUND)]
            fn set_allow_folding_all(FoldableAllow) -> FoldableDone;
        3 => #[since(0)] #[thread(exclusive)] #[status(OK, NOT_FOUND, INVALID)]
            fn title_bar_control(FoldableTitleControl) -> FoldableDone;
    }
}

/// Provides `luna.ui.foldable.v1`.
pub(crate) fn provide(ctx: &mut luna_app::ModuleContext) -> Result<(), luna_app::ModuleError> {
    ctx.provide(foldable_api::table(), entry)
}

fn entry(call: &mut luna_app::ApiCall) -> i32 {
    use luna_abi::status::{INVALID, NOT_FOUND, OK};
    let foldable = |w: &Registry, e: Option<Entity>| {
        e.filter(|&e| w.contains(e) && w.get::<UiFoldable>(e).is_some())
    };
    let done = match call.entry {
        0 => {
            let Ok(i) = call.input::<FoldableFold>() else {
                return INVALID;
            };
            let Some(w) = call.registry.write() else {
                return luna_abi::status::WRONG_PHASE;
            };
            match foldable(w, i.node) {
                Some(e) if i.report != 0 => {
                    toggle_to(w, e, i.folded != 0, events::CAUSE_API);
                    OK
                }
                Some(e) => {
                    apply(w, e, i.folded != 0, events::CAUSE_API);
                    OK
                }
                None => NOT_FOUND,
            }
        }
        1 => {
            let Ok(i) = call.input::<FoldableJoin>() else {
                return INVALID;
            };
            let Some(w) = call.registry.write() else {
                return luna_abi::status::WRONG_PHASE;
            };
            match foldable(w, i.node) {
                Some(e) => match set_foldable_group(w, e, i.group) {
                    Ok(()) => OK,
                    Err(_) => INVALID,
                },
                None => NOT_FOUND,
            }
        }
        2 => {
            let Ok(i) = call.input::<FoldableAllow>() else {
                return INVALID;
            };
            let Some(w) = call.registry.write() else {
                return luna_abi::status::WRONG_PHASE;
            };
            match i.group.filter(|&g| w.contains(g)) {
                Some(g) if set_allow_folding_all(w, g, i.allow != 0).is_ok() => OK,
                _ => NOT_FOUND,
            }
        }
        _ => {
            let Ok(i) = call.input::<FoldableTitleControl>() else {
                return INVALID;
            };
            let Some(w) = call.registry.write() else {
                return luna_abi::status::WRONG_PHASE;
            };
            let Some(e) = foldable(w, i.node) else {
                return NOT_FOUND;
            };
            let Some(c) = i.control.filter(|&c| w.contains(c)) else {
                return INVALID;
            };
            let r = if i.add != 0 {
                add_title_bar_control(w, e, c)
            } else {
                remove_title_bar_control(w, e, c)
            };
            if r.is_ok() { OK } else { INVALID }
        }
    };
    if done != OK {
        return done;
    }
    call.output(&FoldableDone {})
}

pub(crate) fn register(registry: &mut Registry) {
    registry.register::<UiFoldable>();
    registry.register::<UiFoldableGroup>();
}

/// Defines the kind `foldable` when it is missing.
pub(crate) fn define_kinds(registry: &mut Registry) {
    if let Some(e) = kinds::define(registry, "foldable", "FoldableContainer") {
        let place = UiPlace {
            propagate_max: true,
            ..UiPlace::default()
        };
        let mouse = UiMouse {
            filter: MOUSE_STOP,
            ..UiMouse::default()
        };
        let focus = UiFocus {
            mode: FOCUS_ALL,
            ..UiFocus::default()
        };
        registry.insert(e, (UiFoldable::default(), place, mouse, focus));
    }
}

/// The theme items a foldable container reads.
pub(crate) fn theme_items(registry: &Registry, e: Entity) -> Option<&'static [(u8, &'static str)]> {
    registry
        .get::<UiFoldable>(e)
        .map(|_| -> &'static [(u8, &'static str)] {
            &[
                (DATA_STYLEBOX, "title_panel"),
                (DATA_STYLEBOX, "title_hover_panel"),
                (DATA_STYLEBOX, "title_collapsed_panel"),
                (DATA_STYLEBOX, "title_collapsed_hover_panel"),
                (DATA_STYLEBOX, "focus"),
                (DATA_STYLEBOX, "panel"),
                (DATA_FONT, "font"),
                (DATA_FONT_SIZE, "font_size"),
                (DATA_CONSTANT, "outline_size"),
                (DATA_COLOR, "font_color"),
                (DATA_COLOR, "hover_font_color"),
                (DATA_COLOR, "collapsed_font_color"),
                (DATA_COLOR, "font_outline_color"),
                (DATA_ICON, "expanded_arrow"),
                (DATA_ICON, "expanded_arrow_mirrored"),
                (DATA_ICON, "folded_arrow"),
                (DATA_ICON, "folded_arrow_mirrored"),
                (DATA_CONSTANT, "h_separation"),
            ]
        })
}

fn foldable_of(registry: &Registry, e: Entity) -> Result<UiFoldable, String> {
    registry
        .get::<UiFoldable>(e)
        .copied()
        .ok_or_else(|| format!("entity {} is no foldable container", e.to_bits()))
}

fn write(registry: &mut Registry, e: Entity, f: UiFoldable) {
    if registry.get::<UiFoldable>(e) != Some(&f) {
        registry.insert(e, (f,));
    }
}

/// The members of group `g`: the foldable containers whose `group` is `g`, by entity index.
pub fn foldable_group_containers(registry: &mut Registry, g: Entity) -> Vec<Entity> {
    let mut out: Vec<Entity> = all::<UiFoldable>(registry)
        .into_iter()
        .filter(|(_, f)| f.group == Some(g))
        .map(|(e, _)| e)
        .collect();
    out.sort_by_key(|e| e.index());
    out
}

/// The first expanded member of group `g` (Godot's `get_expanded_container`).
pub fn foldable_group_expanded(registry: &mut Registry, g: Entity) -> Option<Entity> {
    let members = foldable_group_containers(registry, g);
    members
        .into_iter()
        .find(|&m| registry.get::<UiFoldable>(m).is_some_and(|f| !f.folded))
}

fn allows_folding_all(registry: &Registry, g: Entity) -> bool {
    registry
        .get::<UiFoldableGroup>(g)
        .is_some_and(|g| g.allow_folding_all)
}

/// Godot's `set_folded`: expanding a grouped container folds the group's other members and
/// emits the group's `expanded` first; folding the group's expanded container does nothing
/// unless the group allows folding all.
fn apply(registry: &mut Registry, e: Entity, folded: bool, cause: u32) {
    let Ok(f) = foldable_of(registry, e) else {
        return;
    };
    if f.folded == folded {
        return;
    }
    if let Some(g) = f
        .group
        .filter(|&g| registry.get::<UiFoldableGroup>(g).is_some())
    {
        if !folded {
            for m in foldable_group_containers(registry, g) {
                if m != e {
                    let mf = *registry.get::<UiFoldable>(m).unwrap();
                    write(registry, m, UiFoldable { folded: true, ..mf });
                }
            }
            let mut ev = events::event(registry, "expanded", cause, g);
            ev.item = Some(e);
            events::emit(registry, ev, &[]);
        } else if foldable_group_expanded(registry, g) == Some(e)
            && !allows_folding_all(registry, g)
        {
            return;
        }
    }
    let f = *registry.get::<UiFoldable>(e).unwrap();
    write(registry, e, UiFoldable { folded, ..f });
}

/// Folds (`folded`) or expands foldable container `e` with its group's rules, without
/// `folding_changed` (Godot's `set_folded`).
pub fn set_folded(registry: &mut Registry, e: Entity, folded: bool) -> Result<(), String> {
    foldable_of(registry, e)?;
    apply(registry, e, folded, events::CAUSE_API);
    Ok(())
}

/// Folds or expands `e` as `set_folded` does, then emits `folding_changed` with the state it is
/// in (`i0` 1 folded), even when nothing changed.
pub(crate) fn toggle_to(registry: &mut Registry, e: Entity, folded: bool, cause: u32) {
    apply(registry, e, folded, cause);
    let now = registry.get::<UiFoldable>(e).is_some_and(|f| f.folded);
    let mut ev = events::event(registry, "folding_changed", cause, e);
    ev.i[0] = now as i64;
    events::emit(registry, ev, &[]);
}

/// Folds foldable container `e` and emits `folding_changed` (Godot's `fold`).
pub fn fold_foldable(registry: &mut Registry, e: Entity) -> Result<(), String> {
    foldable_of(registry, e)?;
    toggle_to(registry, e, true, events::CAUSE_API);
    Ok(())
}

/// Expands foldable container `e` and emits `folding_changed` (Godot's `expand`).
pub fn expand_foldable(registry: &mut Registry, e: Entity) -> Result<(), String> {
    foldable_of(registry, e)?;
    toggle_to(registry, e, false, events::CAUSE_API);
    Ok(())
}

/// Moves foldable container `e` to group `group` (none: no group). Joining folded into a group
/// with nothing expanded that does not allow folding all expands it; joining expanded into a
/// group with an expanded member folds it. Emits nothing.
pub fn set_foldable_group(
    registry: &mut Registry,
    e: Entity,
    group: Option<Entity>,
) -> Result<(), String> {
    let mut f = foldable_of(registry, e)?;
    if let Some(g) = group {
        if registry.get::<UiFoldableGroup>(g).is_none() {
            return Err(format!("entity {} is no foldable group", g.to_bits()));
        }
        f.group = None;
        write(registry, e, f);
        let expanded = foldable_group_expanded(registry, g);
        if f.folded && expanded.is_none() && !allows_folding_all(registry, g) {
            f.folded = false;
        } else if !f.folded && expanded.is_some() {
            f.folded = true;
        }
    }
    write(registry, e, UiFoldable { group, ..f });
    Ok(())
}

/// Sets whether group `g` may have every member folded; disallowing it with every member folded
/// expands the first member (with the group's `expanded`).
pub fn set_allow_folding_all(
    registry: &mut Registry,
    g: Entity,
    allow: bool,
) -> Result<(), String> {
    if registry.get::<UiFoldableGroup>(g).is_none() {
        return Err(format!("entity {} is no foldable group", g.to_bits()));
    }
    let group = UiFoldableGroup {
        allow_folding_all: allow,
    };
    if registry.get::<UiFoldableGroup>(g) != Some(&group) {
        registry.insert(g, (group,));
    }
    if !allow
        && foldable_group_expanded(registry, g).is_none()
        && let Some(&first) = foldable_group_containers(registry, g).first()
    {
        apply(registry, first, false, events::CAUSE_API);
    }
    Ok(())
}

fn part_name(registry: &mut Registry, name: &str) -> u32 {
    registry.intern(name).0
}

/// The children of `e` that are its part named `part`, in order.
fn parts(registry: &Registry, e: Entity, part: &str) -> Vec<Entity> {
    let Some(name) = registry.symbol(part) else {
        return vec![];
    };
    let kids = tree::children(registry, e);
    kids.into_iter()
        .filter(|&k| {
            registry
                .get::<UiPart>(k)
                .is_some_and(|p| p.owner == Some(e) && p.part == name.0)
        })
        .collect()
}

/// The title-bar controls of foldable container `e`, in order.
pub fn title_bar_controls(registry: &Registry, e: Entity) -> Vec<Entity> {
    parts(registry, e, TITLE_BAR_PART)
}

/// The label part showing the title of foldable container `e`.
pub fn title_label(registry: &Registry, e: Entity) -> Option<Entity> {
    parts(registry, e, TITLE_PART).first().copied()
}

/// Moves `control` into the title bar of foldable container `e`, after its other title-bar
/// controls (Godot's `add_title_bar_control`).
pub fn add_title_bar_control(
    registry: &mut Registry,
    e: Entity,
    control: Entity,
) -> Result<(), String> {
    foldable_of(registry, e)?;
    tree::node(registry, control)?;
    if std::iter::successors(Some(e), |&x| registry.parent(x)).any(|a| a == control) {
        return Err(format!(
            "entity {} holds the foldable container",
            control.to_bits()
        ));
    }
    if registry.parent(control).is_some() {
        registry.detach(control).map_err(|err| err.to_string())?;
    }
    let part = part_name(registry, TITLE_BAR_PART);
    let title = part_name(registry, TITLE_PART);
    let before = tree::children(registry, e).into_iter().find(|&k| {
        registry
            .get::<UiPart>(k)
            .is_none_or(|p| p.owner != Some(e) || (p.part != part && p.part != title))
    });
    registry
        .attach(control, e, before)
        .map_err(|err| err.to_string())?;
    registry.get_mut::<UiNode>(control).unwrap().flags |= NODE_PART;
    registry.insert(
        control,
        (UiPart {
            owner: Some(e),
            part,
        },),
    );
    Ok(())
}

/// Takes `control` out of the title bar of foldable container `e`, leaving it without a parent
/// (Godot's `remove_title_bar_control`).
pub fn remove_title_bar_control(
    registry: &mut Registry,
    e: Entity,
    control: Entity,
) -> Result<(), String> {
    foldable_of(registry, e)?;
    if !title_bar_controls(registry, e).contains(&control) {
        return Err(format!(
            "entity {} is no title-bar control of the foldable container",
            control.to_bits()
        ));
    }
    registry.remove::<UiPart>(control);
    registry.get_mut::<UiNode>(control).unwrap().flags &= !NODE_PART;
    registry.detach(control).map_err(|err| err.to_string())
}

fn is_rtl(registry: &Registry, e: Entity) -> bool {
    registry
        .get::<UiGlobal>(e)
        .is_some_and(|g| g.flags & GLOBAL_RTL != 0)
}

fn has_title(registry: &Registry, e: Entity) -> bool {
    !text::shown(registry, e).is_empty()
}

/// Theme style box `name` of `e` and its margins (left, top, right, bottom).
fn style_box(registry: &Registry, e: Entity, name: &str) -> (Option<Entity>, [f32; 4]) {
    let b = value(registry, e, DATA_STYLEBOX, name).entity();
    let sb = b.and_then(|b| StyleBox::get(registry, b));
    (
        b,
        std::array::from_fn(|s| sb.map_or(0.0, |sb| sb.margin(s))),
    )
}

/// The title box drawn now: the hover variant while the pointer is over the title bar.
fn title_box(
    registry: &Registry,
    e: Entity,
    f: &UiFoldable,
    hover: bool,
) -> (Option<Entity>, [f32; 4]) {
    let name = match (f.folded, hover && f.hovered) {
        (false, false) => "title_panel",
        (false, true) => "title_hover_panel",
        (true, false) => "title_collapsed_panel",
        (true, true) => "title_collapsed_hover_panel",
    };
    style_box(registry, e, name)
}

/// The arrow of the title bar.
fn arrow(registry: &Registry, e: Entity, f: &UiFoldable, rtl: bool) -> Option<Entity> {
    let name = match (f.folded, f.title_position == TITLE_BOTTOM, rtl) {
        (false, false, _) => "expanded_arrow",
        (false, true, _) => "expanded_arrow_mirrored",
        (true, _, false) => "folded_arrow",
        (true, _, true) => "folded_arrow_mirrored",
    };
    value(registry, e, DATA_ICON, name).entity()
}

/// What a foldable container's layout and drawing read: its title bar's metrics and its panel.
#[derive(Clone, Debug, PartialEq)]
pub struct Foldable {
    pub folded: bool,
    pub bottom: bool,
    /// The title bar's minimum size (Godot's `title_minimum_size`).
    pub title: [f32; 2],
    /// The margins (left, top, right, bottom) of the title box drawn now.
    pub title_margins: [f32; 4],
    pub icon: [f32; 2],
    /// The theme's `h_separation`, at least 0.
    pub sep: f32,
    /// The title label's minimum height.
    pub text_h: f32,
    /// The visible title-bar controls and their minimum sizes.
    pub controls: Vec<(Entity, [f32; 2])>,
    /// The `panel` box's margins (left, top, right, bottom).
    pub panel: [f32; 4],
}

impl Foldable {
    pub fn of(registry: &Registry, e: Entity, f: &UiFoldable) -> Foldable {
        let rtl = is_rtl(registry, e);
        let (_, metric) = title_box(registry, e, f, false);
        let (_, shown) = title_box(registry, e, f, true);
        let ts = [metric[0] + metric[2], metric[1] + metric[3]];
        let icon = texture_size(registry, arrow(registry, e, f, rtl)).map(|v| v as f32);
        let sep = value(registry, e, DATA_CONSTANT, "h_separation")
            .int()
            .max(0) as f32;
        let text = title_label(registry, e)
            .and_then(|l| registry.get::<UiMeasure>(l))
            .map_or([0.0; 2], |m| m.min);
        let mut title = [ts[0] + icon[0], ts[1]];
        if has_title(registry, e) {
            title[0] += sep;
            title[1] += text[1].max(icon[1]);
            if f.title_overrun == text::OVERRUN_NO_TRIMMING {
                title[0] += text[0];
            }
        } else {
            title[1] += icon[1];
        }
        let controls: Vec<(Entity, [f32; 2])> = title_bar_controls(registry, e)
            .into_iter()
            .filter(|&c| registry.get::<UiCanvas>(c).is_none_or(|c| c.visible))
            .map(|c| (c, layout::arrangers::kid(registry, c).bound_min()))
            .collect();
        if !controls.is_empty() {
            let tallest = controls.iter().fold(0.0f32, |h, (_, s)| h.max(s[1]));
            title[0] += controls.iter().map(|(_, s)| s[0] + sep).sum::<f32>();
            title[1] = title[1].max(ts[1] + tallest);
        }
        let (_, panel) = style_box(registry, e, "panel");
        Foldable {
            folded: f.folded,
            bottom: f.title_position == TITLE_BOTTOM,
            title,
            title_margins: shown,
            icon,
            sep,
            text_h: text[1],
            controls,
            panel,
        }
    }

    fn panel_min(&self) -> [f32; 2] {
        [self.panel[0] + self.panel[2], self.panel[1] + self.panel[3]]
    }

    /// The minimum size: the title bar when folded, else the content inside the panel below
    /// the title bar.
    pub fn measure(&self, kids: &[Kid]) -> ([f32; 2], [f32; 2]) {
        if self.folded {
            return (self.title, self.title);
        }
        let p = self.panel_min();
        let around = |m: [f32; 2]| {
            [
                (m[0] + p[0]).max(self.title[0]),
                m[1] + p[1] + self.title[1],
            ]
        };
        (
            around(largest(kids, |k| k.bound_min())),
            around(largest(kids, |k| k.measure.desired)),
        )
    }

    /// Every content child gets the inside of the panel.
    pub fn slots(&self, size: [f32; 2], me: &Me, kids: &[Kid]) -> Vec<UiRect> {
        let [l, t, r, b] = self.panel;
        let top = if self.bottom { 0.0 } else { self.title[1] };
        let slot = UiRect {
            position: [if me.rtl { r } else { l }, t + top],
            size: [size[0] - l - r, size[1] - t - b - self.title[1]],
        };
        vec![slot; kids.len()]
    }

    /// The maximum less the panel.
    pub fn inner_less(&self) -> [f32; 2] {
        self.panel_min()
    }

    /// The title bar in a container of `size`.
    pub fn title_rect(&self, size: [f32; 2]) -> [f32; 4] {
        let y = if self.bottom {
            size[1] - self.title[1]
        } else {
            0.0
        };
        [0.0, y, size[0], self.title[1]]
    }

    /// The width of the visible title-bar controls with the separations between them.
    fn controls_width(&self) -> f32 {
        let n = self.controls.len();
        let w: f32 = self.controls.iter().map(|(_, s)| s[0]).sum();
        w + self.sep * n.saturating_sub(1) as f32
    }
}

/// The rects of foldable container `e`'s title label and visible title-bar controls in a
/// container of `size`, for layout.
pub(crate) fn place_parts(
    registry: &Registry,
    e: Entity,
    fo: &Foldable,
    size: [f32; 2],
    rtl: bool,
) -> Vec<(Entity, UiRect)> {
    let [ml, mt, mr, mb] = fo.title_margins;
    let mut out = Vec::new();
    let cw = fo.controls_width();
    let mut x = if rtl { ml } else { size[0] - mr - cw };
    let half = fo.title[1] * 0.5;
    let v = if fo.bottom {
        size[1] - half + (mb - mt) * 0.5
    } else {
        half + (mt - mb) * 0.5
    };
    let order: Vec<&(Entity, [f32; 2])> = if rtl {
        fo.controls.iter().rev().collect()
    } else {
        fo.controls.iter().collect()
    };
    for &(c, s) in order {
        out.push((
            c,
            UiRect {
                position: [x, v - s[1] * 0.5],
                size: s,
            },
        ));
        x += s[0] + fo.sep;
    }
    if let Some(l) = title_label(registry, e) {
        let cw = if cw > 0.0 { cw + fo.sep } else { 0.0 };
        let title = fo.title_rect(size);
        let width = size[0] - (ml + mr) - fo.icon[0] - fo.sep - cw;
        let ofs = if fo.bottom { mb } else { mt };
        let y = ofs + ((fo.title[1] - (mt + mb) - fo.text_h) * 0.5).max(0.0);
        let x = ml + if rtl { cw } else { fo.icon[0] + fo.sep };
        out.push((
            l,
            UiRect {
                position: [x, title[1] + y],
                size: [width.max(0.0), fo.text_h],
            },
        ));
    }
    out
}

/// Whether point `p` of foldable container `e`'s rect space hits it: only the title bar while
/// folded (Godot's `has_point`). `None` for other nodes.
pub(crate) fn has_point(registry: &Registry, e: Entity, p: [f32; 2]) -> Option<bool> {
    let f = registry.get::<UiFoldable>(e).filter(|f| f.folded)?;
    let size = registry.get::<UiRect>(e).map_or([0.0; 2], |r| r.size);
    Some(in_title(&Foldable::of(registry, e, f), size, p))
}

fn in_title(fo: &Foldable, size: [f32; 2], p: [f32; 2]) -> bool {
    let [x, y, w, h] = fo.title_rect(size);
    p[0] >= x && p[1] >= y && p[0] < x + w && p[1] < y + h
}

/// Keeps every foldable container's title label and the visibility of its content.
pub(crate) fn sync(registry: &mut Registry) {
    // shortcut: every foldable container is visited each frame; follow change logs when
    // foldable containers are many.
    let text = registry.register_blob(TEXT_BLOB);
    for (e, f) in all::<UiFoldable>(registry) {
        if registry.get::<UiNode>(e).is_none() {
            continue;
        }
        if f.hovered
            && registry
                .get::<UiState>(e)
                .is_none_or(|s| s.flags & STATE_HOVERED == 0)
        {
            write(
                registry,
                e,
                UiFoldable {
                    hovered: false,
                    ..f
                },
            );
        }
        let f = *registry.get::<UiFoldable>(e).unwrap();
        for k in tree::children(registry, e) {
            let n = registry.get::<UiNode>(k).map_or(0, |n| n.flags);
            if n & (NODE_PART | NODE_TOP_LEVEL) != 0 {
                continue;
            }
            if let Some(&c) = registry
                .get::<UiCanvas>(k)
                .filter(|c| c.visible == f.folded)
            {
                registry.insert(
                    k,
                    (UiCanvas {
                        visible: !f.folded,
                        ..c
                    },),
                );
            }
        }
        let label = match title_label(registry, e) {
            Some(l) => l,
            None => spawn_title(registry, e),
        };
        let title = text::shown(registry, e).into_bytes();
        if registry.blob(label, text) != Some(&title[..]) {
            registry.set_blob(label, text, title);
        }
        let old = *registry.get::<UiLabel>(label).unwrap();
        let l = UiLabel {
            h_align: f.title_alignment,
            text_direction: f.title_text_direction,
            overrun: f.title_overrun,
            ..old
        };
        if l != old {
            registry.insert(label, (l,));
        }
        let colour = if f.hovered {
            "hover_font_color"
        } else if f.folded {
            "collapsed_font_color"
        } else {
            "font_color"
        };
        let own = |dt, name| style::resolve(registry, e, dt, name, "");
        let items = [
            ("font_color", own(DATA_COLOR, colour)),
            ("font_outline_color", own(DATA_COLOR, "font_outline_color")),
            ("outline_size", own(DATA_CONSTANT, "outline_size")),
            ("font", own(DATA_FONT, "font")),
            ("font_size", own(DATA_FONT_SIZE, "font_size")),
        ];
        for (name, v) in items {
            style::set_override(registry, label, name, v).expect("the title label is a node");
        }
    }
}

/// Spawns the title label of foldable container `e`, first among its children.
fn spawn_title(registry: &mut Registry, e: Entity) -> Entity {
    let l = spawn(registry, "label", Some(e)).expect("a foldable container is a node");
    let first = tree::children(registry, e).into_iter().next();
    if first != Some(l) {
        registry
            .attach(l, e, first)
            .expect("the title label attaches to its container");
    }
    registry.get_mut::<UiNode>(l).unwrap().flags |= NODE_PART;
    let part = part_name(registry, TITLE_PART);
    registry.insert(
        l,
        (UiPart {
            owner: Some(e),
            part,
        },),
    );
    l
}

fn cause_of(r: &InputEvent) -> u32 {
    if r.cause == INPUT_CAUSE_AGENT {
        events::CAUSE_AGENT
    } else {
        events::CAUSE_POINTER
    }
}

/// Pointer input on foldable container `e`: motion tracks whether the pointer is over the
/// title bar; a left press on the title bar folds or expands it and emits `folding_changed`.
/// Returns whether it took the event.
pub(crate) fn pointer(registry: &mut Registry, e: Entity, r: &InputEvent, at: [f32; 2]) -> bool {
    let Some(&f) = registry.get::<UiFoldable>(e) else {
        return false;
    };
    let Some(p) = input::local_point(registry, e, at) else {
        return false;
    };
    let size = registry.get::<UiRect>(e).map_or([0.0; 2], |r| r.size);
    let over = in_title(&Foldable::of(registry, e, &f), size, p);
    match r.kind {
        INPUT_POINTER_MOVED => {
            write(registry, e, UiFoldable { hovered: over, ..f });
            false
        }
        INPUT_MOUSE_BUTTON
            if over
                && r.flags & INPUT_PRESSED != 0
                && registry.symbol_name(luna_ecs::Symbol(r.code)) == Some("Left") =>
        {
            toggle_to(registry, e, !f.folded, cause_of(r));
            true
        }
        _ => false,
    }
}

/// Key input on focused foldable container `e`: `ui_accept` pressed (not a repeat, exactly its
/// modifiers) folds or expands it and emits `folding_changed`. Returns whether it took the
/// event.
pub(crate) fn key(registry: &mut Registry, e: Entity, r: &InputEvent, accept: bool) -> bool {
    let Some(&f) = registry.get::<UiFoldable>(e) else {
        return false;
    };
    if !accept || r.flags & INPUT_PRESSED == 0 || r.flags & INPUT_REPEAT != 0 {
        return false;
    }
    let cause = if r.cause == INPUT_CAUSE_AGENT {
        events::CAUSE_AGENT
    } else {
        events::CAUSE_KEY
    };
    toggle_to(registry, e, !f.folded, cause);
    true
}

/// Whether node `e` draws as a foldable container.
pub(crate) fn draws(registry: &Registry, e: Entity) -> bool {
    registry.get::<UiFoldable>(e).is_some()
}

/// What a foldable container draws under its children: the title box (the hover variant while
/// hovered), the arrow, the panel while expanded and the focus box while the focus shows. With
/// the title at the bottom the boxes are drawn upside down, so their square edge faces the
/// content.
pub(crate) fn drawing(registry: &Registry, e: Entity) -> Vec<u8> {
    let (Some(f), Some(_)) = (registry.get::<UiFoldable>(e), registry.get::<UiNode>(e)) else {
        return vec![];
    };
    let size = registry.get::<UiRect>(e).map_or([0.0; 2], |r| r.size);
    let rtl = is_rtl(registry, e);
    let fo = Foldable::of(registry, e, f);
    let mut l = DrawList::new();
    let flippable = |l: &mut DrawList, b: Option<Entity>, rect: [f32; 4]| {
        let Some(b) = b else { return };
        if fo.bottom {
            l.set_transform([1.0, 0.0, 0.0, -1.0, 0.0, 2.0 * rect[1] + rect[3]]);
            l.style_box(b, rect);
            l.set_transform(IDENTITY);
        } else {
            l.style_box(b, rect);
        }
    };
    let title = fo.title_rect(size);
    let (tb, _) = title_box(registry, e, f, true);
    flippable(&mut l, tb, title);
    let [ml, mt, mr, mb] = fo.title_margins;
    if let Some(icon) = arrow(registry, e, f, rtl) {
        let ofs = if fo.bottom { mb } else { mt };
        let y = ofs + ((fo.title[1] - (mt + mb) - fo.icon[1]) * 0.5).max(0.0);
        let x = if rtl { size[0] - mr - fo.icon[0] } else { ml };
        l.texture(icon, [title[0] + x, title[1] + y], [1.0; 4]);
    }
    if !f.folded {
        let y = if fo.bottom { 0.0 } else { fo.title[1] };
        let (pb, _) = style_box(registry, e, "panel");
        flippable(&mut l, pb, [0.0, y, size[0], size[1] - fo.title[1]]);
    }
    let focus = registry
        .get::<UiState>(e)
        .is_some_and(|s| s.flags & STATE_FOCUS_VISIBLE != 0);
    if focus {
        let rect = if f.folded {
            title
        } else {
            [0.0, 0.0, size[0], size[1]]
        };
        let (fb, _) = style_box(registry, e, "focus");
        flippable(&mut l, fb, rect);
    }
    l.to_bytes()
}
