use luna_app::{Slot, SlotOwner};
use luna_ecs::{Entity, EntityMap, Registry, Symbol, component};
use luna_i18n::{Text, msg};
use luna_platform_module::{INPUT_GAMEPAD_BUTTON, INPUT_KEY, INPUT_MOUSE_BUTTON, INPUT_PRESSED};
use luna_scene::Name;
use luna_ui::events::CAUSE_API;
use luna_ui::layout::arrangers::{Arranger, Kid, Me, Panel};
use luna_ui::layout::{self, ArrangerChild, ArrangerFn, MeasureFn};
use luna_ui::style::{self, DATA_CONSTANT};
use luna_ui::text;
use luna_ui::widgets::button::{self, ACTION_MODE_BUTTON_PRESS, UiButtonGroup, UiPressable};
use luna_ui::{
    CONSUMES, GLOBAL_RTL, NODE_PART, NODE_TOP_LEVEL, SIZE_EXPAND, SIZE_FILL, UiArranger, UiBox,
    UiCanvas, UiDragSource, UiDropTarget, UiEvent, UiGlobal, UiInputLog, UiMeasure, UiNode, UiPart,
    UiPlace, UiRect, UiRoot, UiScroll,
};

use crate::{
    define, input_record, instances, mark_part, part, role, set_visible, signal, spawn_part,
};

pub const TAB_BAR: &str = "luna.ui_kit.tab_bar";
pub const TAB_CONTAINER: &str = "luna.ui_kit.tab_container";
pub const TAB_SELECTED: &str = "luna.ui_kit.tab_bar.selected";
pub const TAB_CHANGED: &str = "luna.ui_kit.tab_bar.changed";
pub const TAB_CLICKED: &str = "luna.ui_kit.tab_bar.clicked";
pub const TAB_HOVERED: &str = "luna.ui_kit.tab_bar.hovered";
pub const TAB_CLOSE_PRESSED: &str = "luna.ui_kit.tab_bar.close_pressed";
pub const TAB_CONTAINER_SELECTED: &str = "luna.ui_kit.tab_container.selected";
pub const TAB_CONTAINER_CHANGED: &str = "luna.ui_kit.tab_container.changed";
pub const TAB_CONTAINER_CLICKED: &str = "luna.ui_kit.tab_container.clicked";

pub const TAB_CLOSE_NEVER: u8 = 0;
pub const TAB_CLOSE_ACTIVE: u8 = 1;
pub const TAB_CLOSE_ALWAYS: u8 = 2;

type TabPositions = EntityMap<(Entity, usize)>;

pub(crate) static SELECTED_POSITIONS: Slot<TabPositions> = Slot::new();

component! {
    /// A tab strip with an entity selection, stable across moves and removals.
    pub struct UiTabBar {
        pub selected: Option<Entity>,
        pub previous: Option<Entity>,
        pub rearrange_group: i32,
        pub alignment: u8,
        pub close_policy: u8,
        pub clip_tabs: bool,
        pub deselect_enabled: bool,
        pub drag_to_rearrange: bool,
    }
}

impl Default for UiTabBar {
    fn default() -> Self {
        Self {
            selected: None,
            previous: None,
            rearrange_group: -1,
            alignment: luna_ui::ALIGN_BEGIN,
            close_policy: TAB_CLOSE_NEVER,
            clip_tabs: true,
            deselect_enabled: false,
            drag_to_rearrange: false,
        }
    }
}

component! {
    /// A tab in the strip. Its `tab_button` holds the tab's text and icon.
    #[derive(Default)]
    pub struct UiTab {
        pub page: Option<Entity>,
        pub disabled: bool,
        pub hidden: bool,
    }
}

component! {
    /// A tab strip and a panel showing the selected page.
    pub struct UiTabContainer {
        pub tabs_bottom: bool,
        pub tabs_visible: bool,
        pub use_hidden_tabs_for_min_size: bool,
    }
}

impl Default for UiTabContainer {
    fn default() -> Self {
        Self {
            tabs_bottom: false,
            tabs_visible: true,
            use_hidden_tabs_for_min_size: false,
        }
    }
}

pub(crate) fn register(registry: &mut Registry) -> bool {
    let tab_bar = registry.intern(TAB_BAR).0;
    let arranger = registry.intern(TAB_CONTAINER).0;
    registry.register::<UiTab>();
    if let Some(definition) = define(registry, TAB_BAR, "HBoxContainer") {
        registry.insert(
            definition,
            (
                UiTabBar::default(),
                UiBox::default(),
                UiButtonGroup {
                    allow_unpress: true,
                },
            ),
        );
        role(registry, definition, "tab_bar");
    }
    if let Some(definition) = define(registry, TAB_CONTAINER, "VBoxContainer") {
        registry.insert(
            definition,
            (
                UiTabContainer::default(),
                UiArranger { arranger },
                UiBox {
                    vertical: true,
                    ..UiBox::default()
                },
            ),
        );
    }
    layout::register_measure(
        registry,
        tab_bar,
        MeasureFn {
            min: tab_bar_min,
            height_for_width: false,
        },
    ) && layout::register_arranger(registry, arranger, ArrangerFn { measure, slots })
}

pub(crate) fn unload(registry: &Registry) {
    if let Some(kind) = registry.symbol(TAB_BAR) {
        layout::unregister_measure(registry, kind.0);
    }
    if let Some(arranger) = registry.symbol(TAB_CONTAINER) {
        layout::unregister_arranger(registry, arranger.0);
    }
}

fn tab_bar_min(registry: &Registry, bar: Entity, _: f32) -> [f32; 2] {
    if registry
        .get::<UiTabBar>(bar)
        .is_none_or(|bar| !bar.clip_tabs)
    {
        return [0.0; 2];
    }
    let width = |node| {
        let m = registry.get::<UiMeasure>(node).copied().unwrap_or_default();
        if m.max[0] >= 0.0 {
            m.min[0].min(m.max[0]).ceil()
        } else {
            m.min[0].ceil()
        }
    };
    let tabs = tab_entities(registry, bar);
    let widest = tabs
        .iter()
        .copied()
        .filter(|&tab| registry.get::<UiTab>(tab).is_some_and(|tab| !tab.hidden))
        .map(width)
        .fold(0.0, f32::max);
    let scroll = part(registry, bar, "scroll").map_or(0.0, width);
    let arrows = if tabs.len() > 1 {
        let gap = match Arranger::of(registry, bar) {
            Some(Arranger::Box(box_)) => box_.separation as f32,
            _ => 0.0,
        };
        ["previous", "next"]
            .into_iter()
            .filter_map(|name| part(registry, bar, name))
            .map(|node| width(node) + gap)
            .sum()
    } else {
        0.0
    };
    [widest + scroll + arrows, 0.0]
}

fn page_node(registry: &Registry, node: Entity) -> bool {
    registry
        .get::<UiNode>(node)
        .is_some_and(|node| node.flags & (NODE_PART | NODE_TOP_LEVEL) == 0)
        && registry.get::<UiPart>(node).is_none()
}

fn pages(
    registry: &Registry,
    container: Entity,
    panel: Entity,
) -> impl Iterator<Item = Entity> + '_ {
    registry
        .children(panel)
        .chain(registry.children(container))
        .filter(|&node| page_node(registry, node))
}

// Direct pages share the panel's content slot while keeping their place in the UI tree.
fn layout_stack(
    registry: &Registry,
    container: Entity,
    children: &[ArrangerChild],
) -> (UiBox, Panel, Vec<Kid>, Option<usize>) {
    let mut stack = registry.get::<UiBox>(container).copied().unwrap_or(UiBox {
        vertical: true,
        ..UiBox::default()
    });
    if stack.separation < 0 {
        stack.separation =
            style::resolve(registry, container, DATA_CONSTANT, "separation", "").int();
    }
    let panel = part(registry, container, "pages");
    let i = children
        .iter()
        .filter(|child| !page_node(registry, child.entity))
        .position(|child| Some(child.entity) == panel);
    let insets = panel.map_or(
        Panel {
            min: [0.0; 2],
            offset: [0.0; 2],
        },
        |panel| Panel::of(registry, panel),
    );
    let mut boxes: Vec<_> = children
        .iter()
        .filter(|child| !page_node(registry, child.entity))
        .map(|child| child.kid)
        .collect();
    if let Some(panel) = i {
        for child in children
            .iter()
            .filter(|child| page_node(registry, child.entity))
        {
            let kid = &mut boxes[panel];
            for (axis, min) in child.kid.bound_min().into_iter().enumerate() {
                let inset = insets.min[axis];
                kid.measure.min[axis] = kid.measure.min[axis].max(min + inset);
                kid.measure.desired[axis] =
                    kid.measure.desired[axis].max(child.kid.measure.desired[axis] + inset);
            }
        }
    }
    (stack, insets, boxes, i)
}

fn measure(
    registry: &Registry,
    container: Entity,
    _: [f32; 2],
    children: &[ArrangerChild],
) -> ([f32; 2], [f32; 2]) {
    let (stack, _, boxes, _) = layout_stack(registry, container, children);
    stack.measure(&boxes)
}

fn slots(
    registry: &Registry,
    container: Entity,
    size: [f32; 2],
    me: &Me,
    children: &[ArrangerChild],
) -> Vec<UiRect> {
    let (stack, insets, boxes, panel) = layout_stack(registry, container, children);
    let mut slots = stack.slots(size, me, &boxes).into_iter();
    let page = panel
        .and_then(|i| slots.as_slice().get(i))
        .map_or_else(UiRect::default, |panel| UiRect {
            position: std::array::from_fn(|axis| panel.position[axis] + insets.offset[axis]),
            size: std::array::from_fn(|axis| (panel.size[axis] - insets.min[axis]).max(0.0)),
        });
    children
        .iter()
        .map(|child| {
            if page_node(registry, child.entity) {
                page
            } else {
                slots.next().unwrap()
            }
        })
        .collect()
}

pub fn spawn_tab_bar(registry: &mut Registry, parent: Option<Entity>) -> Result<Entity, String> {
    let bar = luna_ui::spawn(registry, TAB_BAR, parent)?;
    let scroll = spawn_part(registry, bar, bar, "scroll", "scroll_container")?;
    luna_ui::set_size_flags(registry, scroll, 0, SIZE_EXPAND | SIZE_FILL)?;
    let style = registry.get_mut::<UiScroll>(scroll).unwrap();
    style.horizontal_mode = luna_ui::SCROLL_MODE_SHOW_NEVER;
    style.vertical_mode = luna_ui::SCROLL_MODE_DISABLED;
    style.horizontal_by_default = true;
    style.follow_focus = true;
    let row = spawn_part(registry, bar, scroll, "row", "hbox")?;
    luna_ui::set_size_flags(registry, row, 0, SIZE_EXPAND | SIZE_FILL)?;
    for (name, label, description) in [
        ("previous", "‹", "ui_kit.tabs.previous"),
        ("next", "›", "ui_kit.tabs.more"),
    ] {
        let arrow = spawn_part(registry, bar, bar, name, "button")?;
        text::set_text(registry, arrow, label);
        luna_ui::a11y::set_name(registry, arrow, msg(description));
        set_visible(registry, arrow, false);
    }
    Ok(bar)
}

pub fn spawn_tab_container(
    registry: &mut Registry,
    parent: Option<Entity>,
) -> Result<Entity, String> {
    let node = luna_ui::spawn(registry, TAB_CONTAINER, parent)?;
    let bar = spawn_tab_bar(registry, Some(node))?;
    mark_part(registry, node, bar, "tab_bar");
    let panel = spawn_part(registry, node, node, "pages", "panel_container")?;
    luna_ui::set_size_flags(registry, panel, 1, SIZE_EXPAND | SIZE_FILL)?;
    role(registry, panel, "tab_panel");
    Ok(node)
}

fn bar_of(registry: &Registry, node: Entity) -> Option<Entity> {
    if registry.get::<UiTabBar>(node).is_some() {
        Some(node)
    } else {
        part(registry, node, "tab_bar")
    }
}

pub fn tab_entities(registry: &Registry, node: Entity) -> Vec<Entity> {
    bar_of(registry, node)
        .and_then(|bar| part(registry, bar, "row"))
        .map(|row| {
            registry
                .children(row)
                .filter(|&tab| registry.get::<UiTab>(tab).is_some())
                .collect()
        })
        .unwrap_or_default()
}

fn tab_button(registry: &Registry, tab: Entity, name: &str) -> Option<Entity> {
    let part_name = registry.symbol(name)?.0;
    registry.children(tab).find(|&button| {
        registry
            .get::<UiPart>(button)
            .is_some_and(|part| part.part == part_name)
    })
}

fn insert_tab(
    registry: &mut Registry,
    bar: Entity,
    row: Entity,
    title: impl Into<Text>,
    page: Option<Entity>,
) -> Result<Entity, String> {
    let tab = spawn_part(registry, bar, row, "tab", "hbox")?;
    let buttons = spawn_part(registry, bar, tab, "tab_button", "button").and_then(|button| {
        let close = spawn_part(registry, bar, tab, "tab_close", "button")?;
        Ok((button, close))
    });
    let (button, close) = match buttons {
        Ok(buttons) => buttons,
        Err(error) => {
            registry.despawn(tab);
            return Err(error);
        }
    };
    registry.insert(
        tab,
        (UiTab {
            page,
            ..UiTab::default()
        },),
    );
    text::set_text(registry, button, title);
    role(registry, button, "tab");
    let pressable = registry.get_mut::<UiPressable>(button).unwrap();
    pressable.toggle_mode = true;
    pressable.action_mode = ACTION_MODE_BUTTON_PRESS;
    pressable.group = Some(bar);
    registry.insert(button, (UiInputLog {},));
    let consumes = registry.register_blob(CONSUMES);
    registry.set_blob(button, consumes, b"ui_left\nui_right".to_vec());
    text::set_text(registry, close, "×");
    luna_ui::a11y::set_name(registry, close, msg("ui_kit.tabs.close"));
    set_visible(registry, close, false);
    layout::invalidate(registry, bar);
    Ok(tab)
}

fn in_tree(registry: &Registry, bar: Entity) -> bool {
    std::iter::successors(Some(bar), |&node| luna_ui::tree::parent(registry, node))
        .last()
        .is_some_and(|root| registry.get::<UiRoot>(root).is_some())
}

fn sync_new_tab(registry: &mut Registry, bar: Entity, tab: Entity) {
    let state = registry.get::<UiTabBar>(bar).unwrap();
    if state.selected.is_none()
        && !state.deselect_enabled
        && tab_entities(registry, bar) == [tab]
        && in_tree(registry, bar)
    {
        select(registry, bar, Some(tab), CAUSE_API);
    } else {
        sync_bar(registry, bar);
    }
}

pub fn add_tab(
    registry: &mut Registry,
    bar: Entity,
    title: impl Into<Text>,
) -> Result<Entity, String> {
    let row = part(registry, bar, "row").ok_or("the node has no tab strip")?;
    let tab = insert_tab(registry, bar, row, title, None)?;
    sync_new_tab(registry, bar, tab);
    Ok(tab)
}

/// Attaches an existing UI node as a page, and creates its corresponding tab.
pub fn add_tab_page(
    registry: &mut Registry,
    container: Entity,
    page: Entity,
    title: impl Into<Text>,
) -> Result<Entity, String> {
    let panel = part(registry, container, "pages").ok_or("the node has no page panel")?;
    let bar = bar_of(registry, container).ok_or("the node has no tab strip")?;
    let row = part(registry, bar, "row").ok_or("the node has no tab strip")?;
    if !page_node(registry, page) {
        return Err("a tab page must be a UI node that is neither a part nor top-level".into());
    }
    if let Some(tab) = tab_entities(registry, bar).into_iter().find(|&tab| {
        registry
            .get::<UiTab>(tab)
            .is_some_and(|state| state.page == Some(page))
    }) {
        if let Some(button) = tab_button(registry, tab, "tab_button") {
            text::set_text(registry, button, title);
        }
        return Ok(tab);
    }
    let parent = if registry
        .children(container)
        .any(|node| page_node(registry, node))
    {
        container
    } else {
        panel
    };
    let tab = insert_tab(registry, bar, row, title, Some(page))?;
    if let Err(error) = registry.attach(page, parent, None) {
        registry.despawn(tab);
        return Err(error.to_string());
    }
    sync_new_tab(registry, bar, tab);
    Ok(tab)
}

pub fn current_tab(registry: &Registry, node: Entity) -> i32 {
    bar_of(registry, node)
        .and_then(|bar| registry.get::<UiTabBar>(bar))
        .and_then(|state| state.selected)
        .and_then(|tab| {
            tab_entities(registry, node)
                .iter()
                .position(|&other| other == tab)
        })
        .map_or(-1, |index| index as i32)
}

fn available(registry: &Registry, tab: Entity) -> bool {
    registry
        .get::<UiTab>(tab)
        .is_some_and(|state| !state.hidden && !state.disabled)
}

fn report_tab(registry: &mut Registry, bar: Entity, kind: &str, tab: Option<Entity>, cause: u32) {
    let index = tab
        .and_then(|tab| {
            tab_entities(registry, bar)
                .iter()
                .position(|&other| other == tab)
        })
        .map_or(-1, |index| index as i64);
    signal(registry, kind, bar, cause, tab, [index, 0]);
    let container_kind = match kind {
        TAB_CHANGED => TAB_CONTAINER_CHANGED,
        TAB_SELECTED => TAB_CONTAINER_SELECTED,
        TAB_CLICKED => TAB_CONTAINER_CLICKED,
        _ => return,
    };
    if let Some(container) = registry.get::<UiPart>(bar).and_then(|part| part.owner)
        && registry.get::<UiTabContainer>(container).is_some()
    {
        let page = tab.and_then(|tab| registry.get::<UiTab>(tab)?.page);
        signal(registry, container_kind, container, cause, page, [index, 0]);
    }
}

fn select(registry: &mut Registry, bar: Entity, tab: Option<Entity>, cause: u32) {
    let state = registry.get_mut::<UiTabBar>(bar).unwrap();
    let previous = state.selected;
    state.previous = previous;
    state.selected = tab;
    sync_bar(registry, bar);
    report_tab(registry, bar, TAB_SELECTED, tab, cause);
    if previous != tab {
        report_tab(registry, bar, TAB_CHANGED, tab, cause);
    }
    if let (Some(scroll), Some(tab)) = (part(registry, bar, "scroll"), tab) {
        let _ = luna_ui::ensure_control_visible(registry, scroll, tab);
    }
}

pub fn set_current_tab(registry: &mut Registry, node: Entity, index: i32) -> Result<(), String> {
    let bar = bar_of(registry, node).ok_or("the node has no tab strip")?;
    let tabs = tab_entities(registry, bar);
    let state = registry.get::<UiTabBar>(bar).unwrap();
    let tab = if index == -1
        && (state.deselect_enabled || !tabs.iter().any(|&tab| available(registry, tab)))
    {
        None
    } else {
        Some(
            *tabs
                .get(index as usize)
                .ok_or_else(|| format!("tab {index} is out of range"))?,
        )
    };
    select(registry, bar, tab, CAUSE_API);
    Ok(())
}

pub fn move_tab(
    registry: &mut Registry,
    node: Entity,
    from: usize,
    to: usize,
) -> Result<(), String> {
    let bar = bar_of(registry, node).ok_or("the node has no tab strip")?;
    let tabs = tab_entities(registry, bar);
    let tab = *tabs
        .get(from)
        .ok_or("the source tab index is out of range")?;
    if from == to {
        return Ok(());
    }
    if to >= tabs.len() {
        return Err("the target tab index is out of range".into());
    }
    let row = registry.parent(tab).ok_or("the source tab has no row")?;
    let before = tabs.get(to + usize::from(from < to)).copied();
    place_tab(registry, row, tab, before)?;
    sync_bar(registry, bar);
    Ok(())
}

fn tab_page(registry: &Registry, tab: Entity) -> Option<Entity> {
    registry.get::<UiTab>(tab)?.page
}

fn place_tab(
    registry: &mut Registry,
    row: Entity,
    tab: Entity,
    before: Option<Entity>,
) -> Result<(), String> {
    if let Some(page) = tab_page(registry, tab) {
        let before_page = before.and_then(|other| tab_page(registry, other));
        let neighbor = before_page.or_else(|| {
            registry
                .children(row)
                .filter_map(|tab| tab_page(registry, tab))
                .filter(|&other| other != page)
                .last()
        });
        if let Some(parent) = neighbor.and_then(|other| registry.parent(other)) {
            registry
                .attach(page, parent, before_page)
                .map_err(|err| err.to_string())?;
        }
    }
    registry
        .attach(tab, row, before)
        .map_err(|err| err.to_string())
}

fn sync_drag(registry: &mut Registry, bar: Entity, state: UiTabBar, button: Entity) {
    if state.drag_to_rearrange {
        let kind = if state.rearrange_group < 0 {
            registry
                .intern(&format!("luna.ui_kit.tab.{}", bar.to_bits()))
                .0
        } else {
            registry
                .intern(&format!("luna.ui_kit.tab.group.{}", state.rearrange_group))
                .0
        };
        if registry
            .get::<UiDragSource>(button)
            .is_none_or(|source| source.kind != kind)
        {
            registry.insert(
                button,
                (
                    UiDragSource {
                        kind,
                        ..UiDragSource::default()
                    },
                    UiDropTarget {
                        kinds: [kind, 0, 0, 0],
                        ..UiDropTarget::default()
                    },
                ),
            );
        }
    } else if registry.get::<UiDragSource>(button).is_some() {
        registry.remove::<UiDragSource>(button);
        registry.remove::<UiDropTarget>(button);
    }
}

fn sync_bar(registry: &mut Registry, bar: Entity) {
    let state = *registry.get::<UiTabBar>(bar).unwrap();
    let tabs = tab_entities(registry, bar);
    let selected_index = state
        .selected
        .and_then(|chosen| tabs.iter().position(|&tab| tab == chosen))
        .or_else(|| {
            if state.deselect_enabled {
                None
            } else {
                tabs.iter().position(|&tab| available(registry, tab))
            }
        });
    let selected = selected_index.map(|index| tabs[index]);
    if let Some(mut positions) = SELECTED_POSITIONS.write(registry) {
        if let Some(position) = selected.zip(selected_index) {
            positions.insert(bar, position);
        } else {
            positions.remove(&bar);
        }
    }
    if selected != state.selected {
        registry.get_mut::<UiTabBar>(bar).unwrap().selected = selected;
    }
    let max = part(registry, bar, "row")
        .and_then(|row| registry.get::<UiMeasure>(row))
        .map_or(0.0, |m| m.min[0]);
    let width = registry.get::<UiRect>(bar).map_or(0.0, |rect| rect.size[0]);
    let overflow = state.clip_tabs && max > width && width > 0.0;
    for arrow in ["previous", "next"] {
        if let Some(arrow) = part(registry, bar, arrow) {
            set_visible(registry, arrow, overflow);
        }
    }
    if let Some(scroll) = part(registry, bar, "scroll") {
        let mode = if state.clip_tabs {
            luna_ui::SCROLL_MODE_SHOW_NEVER
        } else {
            luna_ui::SCROLL_MODE_DISABLED
        };
        if registry
            .get::<UiScroll>(scroll)
            .is_some_and(|scroll| scroll.horizontal_mode != mode)
        {
            registry
                .get_mut::<UiScroll>(scroll)
                .unwrap()
                .horizontal_mode = mode;
            layout::invalidate(registry, bar);
        }
    }
    if let Some(row) = part(registry, bar, "row")
        && registry
            .get::<UiBox>(row)
            .is_some_and(|row| row.alignment != state.alignment)
    {
        registry.get_mut::<UiBox>(row).unwrap().alignment = state.alignment;
    }
    for tab in tabs {
        let config = *registry.get::<UiTab>(tab).unwrap();
        let active = selected == Some(tab);
        set_visible(registry, tab, !config.hidden);
        if let Some(page) = config.page {
            set_visible(registry, page, active && !config.hidden);
        }
        if let Some(button) = tab_button(registry, tab, "tab_button") {
            button::set_pressed_silent(registry, button, active);
            if registry
                .get::<UiPressable>(button)
                .is_some_and(|b| b.disabled != config.disabled)
            {
                button::set_disabled(registry, button, config.disabled);
            }
            sync_drag(registry, bar, state, button);
        }
        if let Some(close) = tab_button(registry, tab, "tab_close") {
            set_visible(
                registry,
                close,
                state.close_policy == TAB_CLOSE_ALWAYS
                    || (active && state.close_policy == TAB_CLOSE_ACTIVE),
            );
        }
    }
}

fn page_visible(registry: &Registry, page: Entity) -> bool {
    registry
        .get::<UiCanvas>(page)
        .is_some_and(|canvas| canvas.visible)
}

fn reconcile_pages(
    registry: &mut Registry,
    container: Entity,
    panel: Entity,
    bar: Entity,
    tabs: &mut Vec<Entity>,
) {
    if pages(registry, container, panel).eq(tabs.iter().filter_map(|&tab| tab_page(registry, tab)))
    {
        return;
    }
    let pages: Vec<_> = pages(registry, container, panel).collect();
    tabs.retain(|&tab| {
        if tab_page(registry, tab).is_some_and(|page| !pages.contains(&page)) {
            registry.despawn(tab);
            false
        } else {
            true
        }
    });
    let Some(row) = part(registry, bar, "row") else {
        return;
    };
    for page in pages {
        if let Some(tab) = tabs
            .iter()
            .copied()
            .find(|&tab| tab_page(registry, tab) == Some(page))
        {
            let _ = registry.attach(tab, row, None);
        } else {
            let title = registry
                .get::<Name>(page)
                .and_then(|name| registry.symbol_name(Symbol(name.name)))
                .unwrap_or_default()
                .to_owned();
            if insert_tab(registry, bar, row, title, Some(page)).is_ok() {
                set_visible(registry, page, false);
            }
        }
    }
    *tabs = tab_entities(registry, bar);
}

pub(crate) fn sync(registry: &mut Registry, tab_positions: &SlotOwner<TabPositions>) {
    if let Some(positions) = tab_positions.write().as_mut() {
        positions.retain(|&bar, _| registry.get::<UiTabBar>(bar).is_some());
    }
    for (bar, state) in instances::<UiTabBar>(registry) {
        let container = registry
            .get::<UiPart>(bar)
            .and_then(|part| part.owner)
            .filter(|&container| registry.get::<UiTabContainer>(container).is_some());
        let panel = container.and_then(|container| part(registry, container, "pages"));
        let mut tabs = tab_entities(registry, bar);
        let old_index = tabs.iter().position(|&tab| Some(tab) == state.selected);
        let had_tabs = !tabs.is_empty();
        if let (Some(container), Some(panel)) = (container, panel) {
            reconcile_pages(registry, container, panel, bar, &mut tabs);
            if !had_tabs
                && state.selected.is_none()
                && !state.deselect_enabled
                && in_tree(registry, bar)
                && let Some(first) = tabs.iter().copied().find(|&tab| available(registry, tab))
            {
                select(registry, bar, Some(first), CAUSE_API);
                continue;
            }
        }
        if state.selected.is_some_and(|tab| !tabs.contains(&tab)) {
            let remembered = SELECTED_POSITIONS.read(registry).and_then(|positions| {
                let &(tab, index) = positions.get(&bar)?;
                (Some(tab) == state.selected).then_some(index)
            });
            let index = old_index.or(remembered).unwrap_or(0).min(tabs.len());
            let next = tabs[index..]
                .iter()
                .chain(tabs[..index].iter().rev())
                .copied()
                .find(|&tab| available(registry, tab));
            let state = registry.get_mut::<UiTabBar>(bar).unwrap();
            state.previous = state.selected;
            state.selected = next;
            sync_bar(registry, bar);
            report_tab(registry, bar, TAB_CHANGED, next, CAUSE_API);
            continue;
        }

        if let Some((tab, data)) = state
            .selected
            .and_then(|tab| Some((tab, *registry.get::<UiTab>(tab)?)))
            && let Some(page) = data.page
            && (data.hidden || !page_visible(registry, page))
            && tab_button(registry, tab, "tab_button")
                .is_some_and(|button| button::is_pressed(registry, button))
        {
            let candidates =
                old_index.map_or(tabs.as_slice(), |index| &tabs[index.min(tabs.len())..]);
            let next = candidates
                .iter()
                .chain(tabs.iter().rev())
                .copied()
                .find(|&other| other != tab && available(registry, other));
            if data.hidden || state.deselect_enabled || next.is_some() {
                select(registry, bar, next, CAUSE_API);
                continue;
            }
        } else if panel.is_some()
            && state.selected.is_none_or(|tab| {
                tab_button(registry, tab, "tab_button")
                    .is_some_and(|button| button::is_pressed(registry, button))
            })
            && let Some(shown) = tabs.iter().copied().find(|&tab| {
                Some(tab) != state.selected
                    && available(registry, tab)
                    && registry
                        .get::<UiTab>(tab)
                        .and_then(|tab| tab.page)
                        .is_some_and(|page| page_visible(registry, page))
            })
        {
            select(registry, bar, Some(shown), CAUSE_API);
            continue;
        }
        sync_bar(registry, bar);
    }
    for (container, state) in instances::<UiTabContainer>(registry) {
        let (Some(bar), Some(panel)) = (
            bar_of(registry, container),
            part(registry, container, "pages"),
        ) else {
            continue;
        };
        let first = registry.children(container).next();
        let want_first = if state.tabs_bottom { panel } else { bar };
        if let Some(first) = first.filter(|&first| first != want_first) {
            let _ = registry.move_before(want_first, first);
        }
        let second = registry.children(container).nth(1);
        if !state.tabs_bottom
            && let Some(second) = second.filter(|&child| child != panel)
        {
            let _ = registry.move_before(panel, second);
        }
        set_visible(registry, bar, state.tabs_visible);
        let mut minimum = [0.0f32; 2];
        if state.use_hidden_tabs_for_min_size {
            for page in pages(registry, container, panel) {
                if let Some(measure) = registry.get::<UiMeasure>(page) {
                    minimum = std::array::from_fn(|axis| minimum[axis].max(measure.min[axis]));
                }
            }
            let insets = Panel::of(registry, panel).min;
            minimum = std::array::from_fn(|axis| minimum[axis] + insets[axis]);
        }
        if registry
            .get::<UiPlace>(panel)
            .is_some_and(|place| place.min_size != minimum)
        {
            registry.get_mut::<UiPlace>(panel).unwrap().min_size = minimum;
        }
    }
}

fn drop_tab(registry: &mut Registry, bar: Entity, source: Entity, target: Entity, event: UiEvent) {
    let Some(drag) = event.other else { return };
    let Some(drag_tab) = registry.parent(drag) else {
        return;
    };
    let Some(data) = registry.get::<UiTab>(drag_tab).copied() else {
        return;
    };
    if drag_tab == target {
        return;
    }
    let from = registry.get::<UiPart>(drag).and_then(|part| part.owner);
    let Some(row) = registry.parent(target) else {
        return;
    };
    let width = registry
        .get::<UiRect>(source)
        .map_or(0.0, |size| size.size[0]);
    let rtl = registry
        .get::<UiGlobal>(bar)
        .is_some_and(|g| g.flags & GLOBAL_RTL != 0);
    let before = if (event.f[0] < f64::from(width) / 2.0) != rtl {
        Some(target)
    } else {
        registry
            .children(row)
            .skip_while(|&tab| tab != target)
            .nth(1)
    };
    if before == Some(drag_tab) || from.is_none() {
        return;
    }
    if from != Some(bar) {
        let target_container = registry.get::<UiPart>(bar).and_then(|part| part.owner);
        if data.page.is_some() != target_container.is_some() {
            return;
        }
    }
    if place_tab(registry, row, drag_tab, before).is_err() {
        return;
    }
    if from != Some(bar) {
        if let Some(button) = registry.get_mut::<UiPressable>(drag) {
            button.group = Some(bar);
        }
        let parts = registry.children(drag_tab).collect::<Vec<_>>();
        for part in parts.into_iter().chain([drag_tab]) {
            if let Some(part) = registry.get_mut::<UiPart>(part) {
                part.owner = Some(bar);
            }
        }
    }
    select(registry, bar, Some(drag_tab), event.cause);
}

pub(crate) fn input(
    registry: &mut Registry,
    source: Entity,
    bar: Entity,
    name: u32,
    ev: UiEvent,
    payload: &[u8],
) {
    let Some(state) = registry.get::<UiTabBar>(bar).copied() else {
        return;
    };
    if state.clip_tabs && registry.symbol_name(Symbol(ev.kind)) == Some("minimum_size_changed") {
        layout::invalidate(registry, bar);
        return;
    }
    let pressed = ev.kind == registry.intern("pressed").0;
    if pressed && [registry.intern("previous").0, registry.intern("next").0].contains(&name) {
        if let Some(scroll) = part(registry, bar, "scroll") {
            let from = luna_ui::scroll_offset(registry, scroll).map_or(0, |offset| offset[0]);
            let distance = registry
                .get::<UiRect>(scroll)
                .map_or(24, |rect| rect.size[0] as i32);
            let direction = if name == registry.intern("previous").0 {
                -1
            } else {
                1
            };
            let _ = luna_ui::set_scroll(
                registry,
                scroll,
                0,
                from.saturating_add(distance.saturating_mul(direction)),
            );
        }
        return;
    }
    let Some(tab) = registry
        .parent(source)
        .filter(|tab| registry.get::<UiTab>(*tab).is_some())
    else {
        return;
    };
    if name == registry.intern("tab_close").0 && pressed {
        report_tab(registry, bar, TAB_CLOSE_PRESSED, Some(tab), ev.cause);
    } else if name == registry.intern("tab_button").0 {
        if pressed {
            if available(registry, tab) {
                let new = if state.selected == Some(tab) && state.deselect_enabled {
                    None
                } else {
                    Some(tab)
                };
                select(registry, bar, new, ev.cause);
                report_tab(registry, bar, TAB_CLICKED, Some(tab), ev.cause);
            }
        } else if ev.kind == registry.intern("mouse_entered").0 {
            report_tab(registry, bar, TAB_HOVERED, Some(tab), ev.cause);
        } else if ev.kind == registry.intern("dropped").0 {
            drop_tab(registry, bar, source, tab, ev);
        } else if let Some(input) =
            input_record(registry, ev, payload).filter(|input| input.flags & INPUT_PRESSED != 0)
        {
            if input.kind == INPUT_MOUSE_BUTTON
                && registry.symbol_name(luna_ecs::Symbol(input.code)) == Some("Middle")
                && state.close_policy != TAB_CLOSE_NEVER
            {
                report_tab(registry, bar, TAB_CLOSE_PRESSED, Some(tab), ev.cause);
            } else if matches!(input.kind, INPUT_KEY | INPUT_GAMEPAD_BUTTON) {
                let rtl = registry
                    .get::<UiGlobal>(bar)
                    .is_some_and(|g| g.flags & GLOBAL_RTL != 0);
                let left = luna_ui::input_matches(registry, &input, "ui_left", true);
                let right = luna_ui::input_matches(registry, &input, "ui_right", true);
                if left || right {
                    let tabs = tab_entities(registry, bar);
                    let current = state.selected.unwrap_or(tab);
                    let index = tabs.iter().position(|&tab| tab == current).unwrap_or(0);
                    let next = if left != rtl {
                        tabs[..index]
                            .iter()
                            .rev()
                            .find(|&&tab| available(registry, tab))
                    } else {
                        tabs[index + 1..]
                            .iter()
                            .find(|&&tab| available(registry, tab))
                    };
                    if let Some(&next) = next {
                        if let Some(button) = tab_button(registry, next, "tab_button") {
                            let _ = luna_ui::grab_focus(registry, button);
                        }
                        select(registry, bar, Some(next), ev.cause);
                    }
                }
            }
        }
    }
}
