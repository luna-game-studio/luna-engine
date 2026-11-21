use luna_ecs::{Entity, EntityMap, Registry, component};
use luna_platform_module::{
    INPUT_MOUSE_BUTTON, INPUT_POINTER_MOVED, INPUT_PRESSED, PLATFORM, PointerState,
};
use luna_ui::draw::{DrawList, SVG_BLOB, UiTexture};
use luna_ui::events;
use luna_ui::layout::arrangers::{Kid, Me};
use luna_ui::layout::{self, ArrangerChild, ArrangerFn};
use luna_ui::style::{self, DATA_CONSTANT, DATA_ICON, DATA_STYLEBOX, ThemeValue, UiStyleBoxFlat};
use luna_ui::{
    CONSUMES, FOCUS_ALL, FOCUS_NONE, GLOBAL_RTL, MOUSE_IGNORE, MOUSE_STOP, NODE_TOP_LEVEL,
    SIZE_EXPAND, STATE_HOVERED, UiArranger, UiCanvas, UiEvent, UiFocus, UiGlobal, UiInputLog,
    UiMeasure, UiMouse, UiNode, UiPart, UiPlace, UiRect, UiState,
};

use crate::{define, input_record, instances, role, set_visible, signal, spawn_part};

pub const SPLIT: &str = "luna.ui_kit.split";
pub const SPLIT_DRAG_STARTED: &str = "luna.ui_kit.split.drag_started";
pub const SPLIT_DRAGGED: &str = "luna.ui_kit.split.dragged";
pub const SPLIT_DRAG_ENDED: &str = "luna.ui_kit.split.drag_ended";

pub const DRAGGER_VISIBLE: u8 = 0;
pub const DRAGGER_HIDDEN: u8 = 1;
pub const DRAGGER_HIDDEN_COLLAPSED: u8 = 2;

const THEME_TYPE: &str = "SplitContainer";

component! {
    /// A split: its visible children are panes. Each divider moves relative to its default slot.
    pub struct UiSplit {
        pub separation: u16,
        pub vertical: bool,
        pub collapsed: bool,
        pub dragging_enabled: bool,
        pub dragger_visibility: u8,
    }
}

impl Default for UiSplit {
    fn default() -> Self {
        Self {
            separation: 8,
            vertical: false,
            collapsed: false,
            dragging_enabled: true,
            dragger_visibility: DRAGGER_VISIBLE,
        }
    }
}

component! {
    /// A divider part. The requested offset in logical units survives resizing and collapse.
    #[derive(Default)]
    pub struct UiSplitDivider {
        pub index: u32,
        pub offset: f32,
    }
}

component! {
    /// Pane order and a hidden pane's saved size, kept while the kit module is disabled.
    pub struct UiSplitPane {
        pub split: Option<Entity>,
        pub order: u32,
        pub hidden_size: f32,
        pub vertical: bool,
    }
    flags: OUTPUT | TRANSIENT
}

const HIDDEN_PANE: u32 = u32::MAX;

#[derive(Default)]
pub(crate) struct SplitInputs {
    holds: EntityMap<Hold>,
    layout_settings: EntityMap<(f32, f32, bool, bool)>,
    offsets: EntityMap<u32>,
    panes: EntityMap<Vec<Entity>>,
}

struct Hold {
    split: Entity,
    from: f32,
    offset: f32,
    cause: u32,
}

pub(crate) fn register(registry: &mut Registry) -> bool {
    registry.register::<UiSplitDivider>();
    registry.register::<UiSplitPane>();
    let arranger = registry.intern(SPLIT).0;
    if let Some(definition) = define(registry, SPLIT, THEME_TYPE) {
        registry.insert(definition, (UiSplit::default(), UiArranger { arranger }));
    }
    install_theme(registry);
    layout::register_arranger(registry, arranger, ArrangerFn { measure, slots })
}

pub(crate) fn unload(registry: &Registry) {
    if let Some(arranger) = registry.symbol(SPLIT) {
        layout::unregister_arranger(registry, arranger.0);
    }
}

fn install_theme(registry: &mut Registry) {
    let Some(theme) = style::default_theme(registry) else {
        return;
    };
    if style::item(
        registry,
        theme,
        DATA_STYLEBOX,
        "split_bar_background",
        THEME_TYPE,
    )
    .is_some()
    {
        return;
    }
    let background = registry.spawn((UiStyleBoxFlat {
        bg_color: [0.39, 0.43, 0.51, 1.0],
        ..UiStyleBoxFlat::default()
    },));
    registry.attach(background, theme, None).unwrap();
    let scale = registry
        .get::<style::UiTheme>(theme)
        .unwrap()
        .default_base_scale;
    let svg = registry.register_blob(SVG_BLOB);
    for (name, width, height, source) in [
        (
            "h_grabber",
            8.0,
            48.0,
            include_bytes!("../assets/icons/hsplitter.svg").as_slice(),
        ),
        (
            "v_grabber",
            48.0,
            8.0,
            include_bytes!("../assets/icons/vsplitter.svg").as_slice(),
        ),
    ] {
        let icon = registry.spawn((UiTexture {
            width: (width * scale).round() as u32,
            height: (height * scale).round() as u32,
        },));
        registry.set_blob(icon, svg, source.to_vec());
        registry.attach(icon, theme, None).unwrap();
        style::set_item(
            registry,
            theme,
            name,
            THEME_TYPE,
            ThemeValue::Icon(Some(icon)),
        )
        .unwrap();
    }
    for (name, value) in [
        (
            "split_bar_background",
            ThemeValue::StyleBox(Some(background)),
        ),
        (
            "minimum_grab_thickness",
            ThemeValue::Constant((6.0 * scale).round() as i32),
        ),
        ("autohide", ThemeValue::Constant(1)),
    ] {
        style::set_item(registry, theme, name, THEME_TYPE, value).unwrap();
    }
}

#[derive(Clone, Copy)]
struct Separator {
    gap: f32,
    grab: f32,
    icon: Option<Entity>,
    icon_size: [f32; 2],
}

#[derive(Clone, Copy, PartialEq)]
struct DividerDraw {
    background: Option<Entity>,
    rect: [f32; 4],
    grabber: Option<(Entity, [f32; 2])>,
}

#[derive(Default)]
pub(crate) struct SplitPaint(EntityMap<DividerDraw>);

impl SplitPaint {
    pub(crate) fn run(&mut self, registry: &mut Registry, input: &SplitInputs) {
        self.0.retain(|&divider, _| registry.contains(divider));
        for (split, config) in instances::<UiSplit>(registry) {
            let axis = usize::from(config.vertical);
            let style = separator(registry, split, config);
            let autohide =
                style::resolve(registry, split, DATA_CONSTANT, "autohide", "").int() != 0;
            let background =
                style::resolve(registry, split, DATA_STYLEBOX, "split_bar_background", "").entity();
            for divider in split_dividers(registry, split) {
                if registry
                    .get::<UiCanvas>(divider)
                    .is_some_and(|canvas| !canvas.visible)
                {
                    continue;
                }
                let size = registry
                    .get::<UiRect>(divider)
                    .map_or([0.0; 2], |rect| rect.size);
                let mut rect = [0.0, 0.0, size[0], size[1]];
                rect[axis] = (size[axis] - style.gap) * 0.5;
                rect[axis + 2] = style.gap;
                let hovered = registry
                    .get::<UiState>(divider)
                    .is_some_and(|state| state.flags & STATE_HOVERED != 0);
                let dragging = input.holds.contains_key(&divider);
                let grabber = style
                    .icon
                    .filter(|_| {
                        config.dragger_visibility == DRAGGER_VISIBLE
                            && (!autohide || hovered || dragging)
                            && style.icon_size[1 - axis] <= size[1 - axis]
                    })
                    .map(|icon| {
                        (
                            icon,
                            std::array::from_fn(|axis| (size[axis] - style.icon_size[axis]) * 0.5),
                        )
                    });
                let paint = DividerDraw {
                    background: background.filter(|_| style.gap > 0.0),
                    rect,
                    grabber,
                };
                if self.0.insert(divider, paint) == Some(paint) {
                    continue;
                }
                let mut list = DrawList::new();
                if let Some(background) = paint.background {
                    list.style_box(background, paint.rect);
                }
                if let Some((icon, position)) = paint.grabber {
                    list.texture(icon, position, [1.0; 4]);
                }
                luna_ui::draw::set_draw(registry, divider, &list);
            }
        }
    }
}

fn separator(registry: &Registry, split: Entity, config: UiSplit) -> Separator {
    let icon_name = if style::has(registry, split, DATA_ICON, "grabber", "") {
        "grabber"
    } else if config.vertical {
        "v_grabber"
    } else {
        "h_grabber"
    };
    let icon = style::resolve(registry, split, DATA_ICON, icon_name, "").entity();
    let icon_size = icon
        .and_then(|icon| registry.get::<UiTexture>(icon))
        .map_or([0.0; 2], |texture| {
            [texture.width as f32, texture.height as f32]
        });
    let gap = if config.dragger_visibility == DRAGGER_HIDDEN_COLLAPSED {
        0.0
    } else {
        let separation = if style::has(registry, split, DATA_CONSTANT, "separation", "") {
            style::resolve(registry, split, DATA_CONSTANT, "separation", "").int() as f32
        } else {
            f32::from(config.separation)
        };
        separation.max(icon_size[usize::from(config.vertical)])
    };
    let grab =
        style::resolve(registry, split, DATA_CONSTANT, "minimum_grab_thickness", "").int() as f32;
    Separator {
        gap,
        grab: gap.max(grab),
        icon,
        icon_size,
    }
}

pub fn spawn_split(
    registry: &mut Registry,
    parent: Option<Entity>,
    vertical: bool,
) -> Result<Entity, String> {
    let split = luna_ui::spawn(registry, SPLIT, parent)?;
    registry.get_mut::<UiSplit>(split).unwrap().vertical = vertical;
    Ok(split)
}

fn owned_divider(registry: &Registry, split: Entity, node: Entity) -> Option<UiSplitDivider> {
    (registry.get::<UiPart>(node)?.owner == Some(split))
        .then(|| registry.get::<UiSplitDivider>(node).copied())
        .flatten()
}

fn pane_nodes(registry: &Registry, split: Entity) -> Vec<Entity> {
    luna_ui::tree::children(registry, split)
        .into_iter()
        .filter(|&child| {
            registry
                .get::<UiNode>(child)
                .is_some_and(|node| node.flags & NODE_TOP_LEVEL == 0)
                && registry
                    .get::<UiCanvas>(child)
                    .is_none_or(|canvas| canvas.visible)
                && owned_divider(registry, split, child).is_none()
        })
        .collect()
}

/// The divider parts in pane order.
pub fn split_dividers(registry: &Registry, split: Entity) -> Vec<Entity> {
    let mut dividers: Vec<_> = registry
        .children(split)
        .filter_map(|node| Some((owned_divider(registry, split, node)?.index, node)))
        .collect();
    dividers.sort_unstable();
    dividers.into_iter().map(|(_, node)| node).collect()
}

fn sync_dividers(
    registry: &mut Registry,
    split: Entity,
    config: UiSplit,
    pane_count: usize,
) -> Vec<Entity> {
    let count = pane_count.saturating_sub(1);
    let mut dividers = split_dividers(registry, split);
    for index in dividers.len()..count {
        let Ok(divider) = spawn_part(registry, split, split, "divider", "control") else {
            break;
        };
        registry.insert(
            divider,
            (
                UiSplitDivider {
                    index: index as u32,
                    ..UiSplitDivider::default()
                },
                UiInputLog {},
            ),
        );
        role(registry, divider, "splitter");
        luna_ui::a11y::set_name(registry, divider, luna_i18n::msg("ui_kit.split.adjust"));
        dividers.push(divider);
    }
    for (index, &divider) in dividers.iter().enumerate() {
        let active = config.dragging_enabled && !config.collapsed && index < count;
        set_visible(registry, divider, !config.collapsed && index < count);
        let filter = if active { MOUSE_STOP } else { MOUSE_IGNORE };
        // The platform cursor table names its vertical and horizontal split arrows here.
        let cursor = if active {
            if config.vertical { 14 } else { 15 }
        } else {
            0
        };
        if let Some(&mouse) = registry.get::<UiMouse>(divider)
            && (mouse.filter, mouse.cursor) != (filter, cursor)
        {
            registry.insert(
                divider,
                (UiMouse {
                    filter,
                    cursor,
                    ..mouse
                },),
            );
        }
        let focus = if active { FOCUS_ALL } else { FOCUS_NONE };
        if registry
            .get::<UiFocus>(divider)
            .is_some_and(|spec| spec.mode != focus)
        {
            registry.get_mut::<UiFocus>(divider).unwrap().mode = focus;
        }
        let actions = if config.vertical {
            b"ui_up\nui_down".as_slice()
        } else {
            b"ui_left\nui_right".as_slice()
        };
        let blob = registry.register_blob(CONSUMES);
        if registry.blob(divider, blob).unwrap_or_default() != actions {
            registry.set_blob(divider, blob, actions.to_vec());
        }
    }
    dividers
}

pub fn set_split_offset(
    registry: &mut Registry,
    split: Entity,
    index: usize,
    offset: f32,
) -> Result<(), String> {
    if !offset.is_finite() {
        return Err("the divider offset is not finite".into());
    }
    let config = *registry
        .get::<UiSplit>(split)
        .ok_or("the node is no split")?;
    let count = pane_nodes(registry, split).len();
    let dividers = sync_dividers(registry, split, config, count);
    let divider = *dividers
        .get(index)
        .ok_or("the split has no divider at that index")?;
    registry.get_mut::<UiSplitDivider>(divider).unwrap().offset = offset;
    layout::invalidate(registry, split);
    Ok(())
}

fn measure(
    registry: &Registry,
    split: Entity,
    _size: [f32; 2],
    children: &[ArrangerChild],
) -> ([f32; 2], [f32; 2]) {
    let config = registry.get::<UiSplit>(split).copied().unwrap_or_default();
    let gap = separator(registry, split, config).gap;
    let axis = usize::from(config.vertical);
    let panes: Vec<_> = children
        .iter()
        .filter(|child| owned_divider(registry, split, child.entity).is_none())
        .collect();
    let total = |size: fn(&Kid) -> [f32; 2]| {
        let mut out = [0.0f32; 2];
        out[axis] = gap * panes.len().saturating_sub(1) as f32;
        for child in &panes {
            let size = size(&child.kid);
            out[axis] += size[axis];
            out[1 - axis] = out[1 - axis].max(size[1 - axis]);
        }
        out
    };
    (total(Kid::bound_min), total(|kid| kid.measure.desired))
}

struct Plan {
    axis: usize,
    length: f32,
    gap: f32,
    rtl: bool,
    minima: Vec<f32>,
    maxima: Vec<f32>,
    bases: Vec<f32>,
    positions: Vec<f32>,
}

impl Plan {
    fn new(
        config: UiSplit,
        gap: f32,
        size: [f32; 2],
        rtl: bool,
        panes: &[Kid],
        dividers: &[UiSplitDivider],
        priority: Option<(usize, f32)>,
    ) -> Self {
        let axis = usize::from(config.vertical);
        let length = size[axis];
        let rtl = rtl && !config.vertical;
        let minima: Vec<_> = panes.iter().map(|pane| pane.bound_min()[axis]).collect();
        let maxima = panes.iter().map(|pane| pane.measure.max[axis]).collect();
        let ratio = |pane: &Kid| {
            if pane.place.size_flags[axis] & SIZE_EXPAND != 0 {
                pane.place.stretch_ratio.max(0.0)
            } else {
                0.0
            }
        };
        let bases = if panes.len() == 2 && ratio(&panes[0]) > 0.0 && ratio(&panes[1]) > 0.0 {
            let share = ratio(&panes[0]) / (ratio(&panes[0]) + ratio(&panes[1]));
            vec![(length * share - gap * 0.5).trunc()]
        } else {
            let arranger = luna_ui::UiBox {
                vertical: config.vertical,
                separation: gap as i32,
                ..luna_ui::UiBox::default()
            };
            let me = Me {
                rtl: false,
                propagate_max: false,
                max: [-1.0; 2],
            };
            let slots = arranger.slots(size, &me, panes);
            let growing = panes.iter().position(|pane| ratio(pane) > 0.0);
            let last = panes.iter().rposition(|pane| ratio(pane) > 0.0);
            (0..slots.len().saturating_sub(1))
                .map(|index| {
                    if growing.is_none_or(|first| index < first) {
                        0.0
                    } else if last.is_some_and(|last| last <= index) {
                        length - gap
                    } else {
                        slots[index].position[axis] + slots[index].size[axis]
                    }
                })
                .collect()
        };
        let mut plan = Self {
            axis,
            length,
            gap,
            rtl,
            minima,
            maxima,
            bases,
            positions: Vec::new(),
        };
        plan.positions = (0..plan.bases.len())
            .map(|index| {
                let offset = if config.collapsed {
                    0.0
                } else if let Some((i, offset)) = priority
                    && index == i
                {
                    offset
                } else {
                    dividers.get(index).map_or(0.0, |divider| divider.offset)
                };
                let offset = if offset.is_finite() { offset } else { 0.0 };
                let [lo, hi] = plan.bounds(index);
                (plan.bases[index] + offset).clamp(lo, hi.max(lo))
            })
            .collect();
        let pivot = priority
            .map_or(0, |(index, _)| index)
            .min(plan.positions.len().saturating_sub(1));
        for index in (0..pivot).rev() {
            let next = plan.positions[index + 1] - gap;
            let size = (next - plan.positions[index]).max(plan.minima[index + 1]);
            let max = plan.maxima[index + 1];
            let size = if max >= 0.0 { size.min(max) } else { size };
            plan.positions[index] = next - size;
        }
        for index in pivot + 1..plan.positions.len() {
            let start = plan.positions[index - 1] + gap;
            let size = (plan.positions[index] - start).max(plan.minima[index]);
            let max = plan.maxima[index];
            let size = if max >= 0.0 { size.min(max) } else { size };
            plan.positions[index] = start + size;
        }
        plan
    }

    fn pane_sizes(&self) -> impl Iterator<Item = f32> + '_ {
        let ends = self.positions.iter().copied().chain([self.length]);
        let starts = [0.0]
            .into_iter()
            .chain(self.positions.iter().map(|offset| offset + self.gap));
        ends.zip(starts).map(|(end, start)| (end - start).max(0.0))
    }

    fn bounds(&self, index: usize) -> [f32; 2] {
        let before = self.gap * index as f32;
        let after = self.gap * (self.bases.len() - index) as f32;
        let mut low = before + self.minima[..=index].iter().sum::<f32>();
        let mut high = self.length - after - self.minima[index + 1..].iter().sum::<f32>();
        let (left, right) = self.maxima.split_at(index + 1);
        if left.iter().all(|&max| max >= 0.0) {
            high = high.min(before + left.iter().sum::<f32>());
        }
        if right.iter().all(|&max| max >= 0.0) {
            low = low.max(self.length - after - right.iter().sum::<f32>());
        }
        [low, high]
    }

    fn rect(&self, size: [f32; 2], start: f32, end: f32) -> UiRect {
        let mut rect = UiRect {
            size,
            ..UiRect::default()
        };
        rect.position[self.axis] = if self.rtl { self.length - end } else { start };
        rect.size[self.axis] = (end - start).max(0.0);
        rect
    }
}

fn slots(
    registry: &Registry,
    split: Entity,
    size: [f32; 2],
    me: &Me,
    children: &[ArrangerChild],
) -> Vec<UiRect> {
    let config = registry.get::<UiSplit>(split).copied().unwrap_or_default();
    let mut panes = Vec::new();
    let mut dividers = Vec::new();
    for child in children {
        if let Some(divider) = owned_divider(registry, split, child.entity) {
            dividers.push(divider);
        } else {
            panes.push(child.kid);
        }
    }
    dividers.sort_by_key(|divider| divider.index);
    let separator = separator(registry, split, config);
    let extra = (separator.grab - separator.gap) * 0.5;
    let plan = Plan::new(config, separator.gap, size, me.rtl, &panes, &dividers, None);
    let mut start = 0.0;
    let mut index = 0;
    children
        .iter()
        .map(|child| {
            if let Some(divider) = owned_divider(registry, split, child.entity) {
                plan.positions
                    .get(divider.index as usize)
                    .map_or(UiRect::default(), |&position| {
                        plan.rect(size, position - extra, position + plan.gap + extra)
                    })
            } else {
                let end = plan.positions.get(index).copied().unwrap_or(plan.length);
                let rect = plan.rect(size, start, end);
                start = end + plan.gap;
                index += 1;
                rect
            }
        })
        .collect()
}

fn kid(registry: &Registry, pane: Entity) -> Kid {
    Kid {
        measure: registry.get::<UiMeasure>(pane).copied().unwrap_or_default(),
        place: registry.get::<UiPlace>(pane).copied().unwrap_or_default(),
    }
}

struct PaneSize {
    min: f32,
    max: f32,
    size: f32,
    weight: f32,
    added: bool,
}

// Move the free space between expanding panes. Under pressure, bring the largest remaining
// panes toward the next largest before shrinking a pane that just joined.
fn adjust_pane_sizes(panes: &mut [PaneSize], extent: f32) {
    let mut free = extent - panes.iter().map(|pane| pane.size).sum::<f32>();
    while free.abs() > 0.01 {
        let growing = free > 0.0;
        let room = |pane: &PaneSize| {
            if growing {
                pane.max - pane.size
            } else {
                pane.size - pane.min
            }
        };
        let weight: f32 = panes
            .iter()
            .filter(|pane| room(pane) > 0.0)
            .map(|pane| pane.weight)
            .sum();
        if weight <= 0.0 {
            break;
        }
        let step = free.abs() / weight;
        let before = free;
        for pane in &mut *panes {
            let amount = (step * pane.weight).min(room(pane));
            if amount <= 0.0 {
                continue;
            }
            let delta = if growing { amount } else { -amount };
            pane.size += delta;
            free -= delta;
        }
        if (before - free).abs() < 0.01 {
            break;
        }
    }
    for include_added in [false, true] {
        while free < -0.01 {
            let open = |pane: &PaneSize| pane.size > pane.min && (include_added || !pane.added);
            let max = panes
                .iter()
                .filter(|pane| open(pane))
                .map(|pane| pane.size)
                .fold(0.0, f32::max);
            if max <= 0.0 {
                break;
            }
            let count = panes
                .iter()
                .filter(|pane| open(pane) && pane.size == max)
                .count();
            let second = panes
                .iter()
                .filter(|pane| open(pane) && pane.size < max)
                .map(|pane| pane.size)
                .fold(0.0, f32::max);
            let target = second.max(max + free / count as f32);
            let before = free;
            for pane in panes
                .iter_mut()
                .filter(|pane| open(pane) && pane.size == max)
            {
                let next = target.max(pane.min);
                free += pane.size - next;
                pane.size = next;
            }
            if (before - free).abs() < 0.01 {
                break;
            }
        }
    }
}

fn keep_pane_sizes(
    registry: &mut Registry,
    split: Entity,
    config: UiSplit,
    previous: &[Entity],
    current: &[Entity],
    dividers: &[Entity],
) {
    if previous.len() < 2 || current.len() < 2 || previous == current {
        return;
    }
    let rect = registry.get::<UiRect>(split).copied().unwrap_or_default();
    let axis = usize::from(config.vertical);
    if rect.size[axis] <= 0.0 {
        return;
    }
    let entries: Vec<_> = dividers
        .iter()
        .filter_map(|&divider| registry.get::<UiSplitDivider>(divider).copied())
        .collect();
    // The first construction uses the default stretch ratios. Preserve manual sizes after
    // panes leave or move, and when expanding a split whose divider positions were adjusted.
    let inserted = current.len() > previous.len();
    if inserted
        && previous.iter().all(|pane| current.contains(pane))
        && entries.iter().all(|divider| divider.offset == 0.0)
    {
        return;
    }
    let config = UiSplit {
        collapsed: false,
        ..config
    };
    let old: Vec<_> = previous.iter().map(|&pane| kid(registry, pane)).collect();
    let gap = separator(registry, split, config).gap;
    let previous_plan = Plan::new(config, gap, rect.size, false, &old, &entries, None);
    let sizes: EntityMap<f32> = previous
        .iter()
        .copied()
        .zip(previous_plan.pane_sizes())
        .collect();
    for (&pane, &size) in &sizes {
        if !current.contains(&pane) && registry.parent(pane) == Some(split) {
            registry.insert(
                pane,
                (UiSplitPane {
                    split: Some(split),
                    order: HIDDEN_PANE,
                    hidden_size: size,
                    vertical: config.vertical,
                },),
            );
        }
    }
    let new: Vec<_> = current.iter().map(|&pane| kid(registry, pane)).collect();
    let plan = Plan::new(config, gap, rect.size, false, &new, &[], None);
    let mut wanted: Vec<_> = current
        .iter()
        .zip(&new)
        .enumerate()
        .map(|(index, (&pane, kid))| {
            let prior = sizes.get(&pane).copied();
            let added = prior.is_none();
            let min = plan.minima[index];
            let max = if plan.maxima[index] < 0.0 {
                f32::INFINITY
            } else {
                plan.maxima[index].max(min)
            };
            let size = prior
                .or_else(|| {
                    registry
                        .get::<UiSplitPane>(pane)
                        .filter(|state| {
                            state.order == HIDDEN_PANE
                                && state.split == Some(split)
                                && state.vertical == config.vertical
                        })
                        .map(|state| state.hidden_size)
                        .filter(|&size| size >= 0.0)
                })
                .unwrap_or_else(|| {
                    registry
                        .get::<UiRect>(pane)
                        .map_or(min, |rect| rect.size[axis])
                });
            let weight = if !added && kid.place.size_flags[axis] & SIZE_EXPAND != 0 {
                kid.place.stretch_ratio.max(0.0)
            } else {
                0.0
            };
            PaneSize {
                min,
                max,
                size: size.clamp(min, max),
                weight,
                added,
            }
        })
        .collect();
    let available = plan.length - plan.gap * plan.bases.len() as f32;
    adjust_pane_sizes(&mut wanted, available);
    let mut at = 0.0;
    for ((pane, &base), &divider) in wanted.iter().zip(&plan.bases).zip(dividers) {
        let end = at + pane.size.trunc();
        let offset = end - base;
        if registry
            .get::<UiSplitDivider>(divider)
            .is_some_and(|div| div.offset != offset)
        {
            registry.get_mut::<UiSplitDivider>(divider).unwrap().offset = offset;
        }
        at = end + plan.gap;
    }
}

fn current_plan(
    registry: &Registry,
    split: Entity,
    priority: Option<(usize, f32)>,
) -> Option<Plan> {
    let config = *registry.get::<UiSplit>(split)?;
    let extent = registry.get::<UiRect>(split)?.size;
    let rtl = registry
        .get::<UiGlobal>(split)
        .is_some_and(|global| global.flags & GLOBAL_RTL != 0);
    let dividers: Vec<_> = split_dividers(registry, split)
        .into_iter()
        .filter_map(|divider| registry.get::<UiSplitDivider>(divider).copied())
        .collect();
    let panes: Vec<_> = pane_nodes(registry, split)
        .into_iter()
        .map(|pane| kid(registry, pane))
        .collect();
    let gap = separator(registry, split, config).gap;
    Some(Plan::new(
        config, gap, extent, rtl, &panes, &dividers, priority,
    ))
}

fn moved(
    registry: &mut Registry,
    split: Entity,
    divider: Entity,
    index: usize,
    requested: f32,
    cause: u32,
) {
    let Some(plan) = current_plan(registry, split, Some((index, requested))) else {
        return;
    };
    let Some(&position) = plan.positions.get(index) else {
        return;
    };
    for (ix, entity) in split_dividers(registry, split)
        .into_iter()
        .take(plan.positions.len())
        .enumerate()
    {
        let offset = plan.positions[ix] - plan.bases[ix];
        if registry
            .get::<UiSplitDivider>(entity)
            .is_some_and(|divider| divider.offset != offset)
        {
            registry.get_mut::<UiSplitDivider>(entity).unwrap().offset = offset;
        }
    }
    layout::invalidate(registry, split);
    let mut event = events::event(registry, SPLIT_DRAGGED, cause, split);
    event.item = Some(divider);
    event.i = [(position - plan.bases[index]).round() as i64, index as i64];
    event.f[0] = f64::from(if plan.rtl {
        plan.length - position - plan.gap
    } else {
        position
    });
    events::emit(registry, event, &[]);
}

impl SplitInputs {
    pub(crate) fn input(
        &mut self,
        registry: &mut Registry,
        source: Entity,
        split: Entity,
        event: UiEvent,
        payload: &[u8],
    ) {
        let Some(config) = registry
            .get::<UiSplit>(split)
            .copied()
            .filter(|config| config.dragging_enabled && !config.collapsed)
        else {
            return;
        };
        let Some(divider) = owned_divider(registry, split, source) else {
            return;
        };
        let Some(input) = input_record(registry, event, payload) else {
            return;
        };
        let axis = usize::from(config.vertical);
        let index = divider.index as usize;
        let position = registry
            .get::<UiRect>(source)
            .map_or(0.0, |rect| rect.position[axis])
            + event.f[axis] as f32;
        let rtl = !config.vertical
            && registry
                .get::<UiGlobal>(split)
                .is_some_and(|g| g.flags & GLOBAL_RTL != 0);
        let sign = if rtl { -1.0 } else { 1.0 };
        if input.kind == INPUT_MOUSE_BUTTON
            && registry.symbol_name(luna_ecs::Symbol(input.code)) == Some("Left")
        {
            if input.flags & INPUT_PRESSED != 0 {
                let offset = current_plan(registry, split, None)
                    .and_then(|plan| Some(plan.positions.get(index)? - plan.bases.get(index)?))
                    .unwrap_or(divider.offset);
                self.holds.insert(
                    source,
                    Hold {
                        split,
                        from: position,
                        offset,
                        cause: event.cause,
                    },
                );
                signal(
                    registry,
                    SPLIT_DRAG_STARTED,
                    split,
                    event.cause,
                    Some(source),
                    [index as i64, 0],
                );
            } else if self.holds.remove(&source).is_some() {
                signal(
                    registry,
                    SPLIT_DRAG_ENDED,
                    split,
                    event.cause,
                    Some(source),
                    [index as i64, 0],
                );
            }
        } else if input.kind == INPUT_POINTER_MOVED {
            if let Some(hold) = self.holds.get(&source) {
                moved(
                    registry,
                    split,
                    source,
                    index,
                    hold.offset + sign * (position - hold.from),
                    event.cause,
                );
            }
        } else if input.flags & INPUT_PRESSED != 0 {
            let [less, more] = if config.vertical {
                ["ui_up", "ui_down"]
            } else {
                ["ui_left", "ui_right"]
            };
            let less = luna_ui::input_matches(registry, &input, less, true);
            let more = luna_ui::input_matches(registry, &input, more, true);
            if less || more {
                let distance = registry
                    .get::<UiRect>(split)
                    .map_or(0.0, |rect| rect.size[axis] * 0.1);
                let step = if less { -distance } else { distance };
                moved(
                    registry,
                    split,
                    source,
                    index,
                    divider.offset + sign * step,
                    event.cause,
                );
            }
        }
    }

    pub(crate) fn sync(&mut self, registry: &mut Registry) {
        install_theme(registry);
        self.layout_settings
            .retain(|&split, _| registry.contains(split));
        self.offsets
            .retain(|&divider, _| registry.contains(divider));
        self.panes.retain(|&split, _| registry.contains(split));
        for (split, config) in instances::<UiSplit>(registry) {
            let panes = pane_nodes(registry, split);
            let dividers = sync_dividers(registry, split, config, panes.len());
            if self.panes.get(&split) != Some(&panes) {
                let previous = self.panes.insert(split, panes.clone()).unwrap_or_else(|| {
                    let mut ordered: Vec<_> = registry
                        .children(split)
                        .filter_map(|pane| {
                            let state = registry.get::<UiSplitPane>(pane)?;
                            (state.split == Some(split) && state.order != HIDDEN_PANE)
                                .then_some((state.order, pane))
                        })
                        .collect();
                    ordered.sort_unstable();
                    ordered.into_iter().map(|(_, pane)| pane).collect()
                });
                keep_pane_sizes(registry, split, config, &previous, &panes, &dividers);
                for pane in previous.into_iter().filter(|pane| !panes.contains(pane)) {
                    if registry.get::<UiSplitPane>(pane).is_some_and(|state| {
                        state.split == Some(split) && state.order != HIDDEN_PANE
                    }) {
                        let state = registry.get_mut::<UiSplitPane>(pane).unwrap();
                        state.order = HIDDEN_PANE;
                    }
                }
                for (order, &pane) in panes.iter().enumerate() {
                    let state = UiSplitPane {
                        split: Some(split),
                        order: order as u32,
                        hidden_size: -1.0,
                        vertical: config.vertical,
                    };
                    if registry.get::<UiSplitPane>(pane) != Some(&state) {
                        registry.insert(pane, (state,));
                    }
                }
            }
            let separator = separator(registry, split, config);
            let settings = (
                separator.gap,
                separator.grab,
                config.vertical,
                config.collapsed,
            );
            let mut changed = self.layout_settings.insert(split, settings) != Some(settings);
            for divider in dividers {
                if let Some(divider_state) = registry.get::<UiSplitDivider>(divider) {
                    let bits = divider_state.offset.to_bits();
                    changed |= self.offsets.insert(divider, bits) != Some(bits);
                }
            }
            if changed {
                layout::invalidate(registry, split);
            }
        }
        let held = registry
            .find_singleton(PLATFORM)
            .and_then(|platform| registry.get::<PointerState>(platform))
            .is_some_and(|pointer| pointer.buttons & 1 != 0);
        self.holds.retain(|&divider, hold| {
            if !registry.contains(hold.split) {
                return false;
            }
            let active = held
                && registry
                    .get::<UiSplit>(hold.split)
                    .is_some_and(|config| config.dragging_enabled && !config.collapsed)
                && registry
                    .get::<UiCanvas>(divider)
                    .is_some_and(|canvas| canvas.visible);
            if !active {
                signal(
                    registry,
                    SPLIT_DRAG_ENDED,
                    hold.split,
                    hold.cause,
                    Some(divider),
                    [0; 2],
                );
            }
            active
        });
    }
}
