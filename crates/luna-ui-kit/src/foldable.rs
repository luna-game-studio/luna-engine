use luna_ecs::{Entity, Registry, component};
use luna_i18n::Text;
use luna_ui::widgets::button::{self, ACTION_MODE_BUTTON_PRESS, UiPressable};
use luna_ui::{SIZE_EXPAND, SIZE_FILL, UiEvent};
use luna_ui::{UiA11y, a11y, text};

use crate::{define, instances, part, set_visible, signal, spawn_part};

pub const FOLDABLE: &str = "luna.ui_kit.foldable";
pub const FOLDED: &str = "luna.ui_kit.foldable.folded";
pub const GROUP_EXPANDED: &str = "luna.ui_kit.foldable.group_expanded";

component! {
    /// A foldable section. Its `title` button is followed by its `content` box.
    #[derive(Default)]
    pub struct UiFoldable {
        pub group: Option<Entity>,
        pub folded: bool,
    }
}

component! {
    /// Opening a member closes the other sections in this group.
    #[derive(Default)]
    pub struct UiFoldableGroup {
        pub allow_folding_all: bool,
    }
}

pub(crate) fn register(registry: &mut Registry) {
    registry.register::<UiFoldableGroup>();
    if let Some(definition) = define(registry, FOLDABLE, "VBoxContainer") {
        registry.insert(
            definition,
            (
                UiFoldable::default(),
                luna_ui::UiBox {
                    vertical: true,
                    ..Default::default()
                },
            ),
        );
    }
}

pub fn spawn_foldable(
    registry: &mut Registry,
    parent: Option<Entity>,
    title: impl Into<Text>,
) -> Result<Entity, String> {
    let node = luna_ui::spawn(registry, FOLDABLE, parent)?;
    let bar = spawn_part(registry, node, node, "title_bar", "hbox")?;
    let title_button = spawn_part(registry, node, bar, "title", "button")?;
    text::set_text(registry, title_button, title);
    let button = registry.get_mut::<UiPressable>(title_button).unwrap();
    button.action_mode = ACTION_MODE_BUTTON_PRESS;
    button.toggle_mode = true;
    luna_ui::set_size_flags(registry, title_button, 0, SIZE_FILL | SIZE_EXPAND)?;
    let panel = spawn_part(registry, node, node, "panel", "panel_container")?;
    let content = spawn_part(registry, node, panel, "content", "vbox")?;
    luna_ui::set_size_flags(registry, panel, 1, SIZE_FILL | SIZE_EXPAND)?;
    luna_ui::set_size_flags(registry, content, 1, SIZE_FILL | SIZE_EXPAND)?;
    sync_one(registry, node, false);
    Ok(node)
}

/// Sets the state and reports a change. A group may keep its sole open member expanded.
pub fn set_folded(registry: &mut Registry, node: Entity, folded: bool) -> Result<(), String> {
    change(registry, node, folded, luna_ui::events::CAUSE_API)
}

/// Joins a group, respecting the member already expanded and the group's minimum open count.
pub fn set_foldable_group(
    registry: &mut Registry,
    node: Entity,
    group: Option<Entity>,
) -> Result<(), String> {
    let mut state = *registry
        .get::<UiFoldable>(node)
        .ok_or("the node is no foldable section")?;
    if let Some(group) = group {
        let group_state = *registry
            .get::<UiFoldableGroup>(group)
            .ok_or("the entity is no foldable group")?;
        let another_open = instances::<UiFoldable>(registry)
            .into_iter()
            .any(|(other, section)| {
                other != node && section.group == Some(group) && !section.folded
            });
        if another_open {
            state.folded = true;
        } else if !group_state.allow_folding_all {
            state.folded = false;
        }
    }
    state.group = group;
    registry.insert(node, (state,));
    sync_one(registry, node, state.folded);
    Ok(())
}

fn change(registry: &mut Registry, node: Entity, folded: bool, cause: u32) -> Result<(), String> {
    let state = registry
        .get::<UiFoldable>(node)
        .ok_or("the node is no foldable section")?;
    let group = state.group;
    if state.folded == folded {
        return Ok(());
    }
    let others = group.map_or_else(Vec::new, |group| {
        instances::<UiFoldable>(registry)
            .into_iter()
            .filter(|(entity, state)| {
                *entity != node && state.group == Some(group) && !state.folded
            })
            .map(|(entity, _)| entity)
            .collect()
    });
    if folded
        && others.is_empty()
        && group
            .and_then(|group| registry.get::<UiFoldableGroup>(group))
            .is_some_and(|group| !group.allow_folding_all)
    {
        sync_one(registry, node, false);
        return Ok(());
    }
    set_state(registry, node, folded, cause);
    if !folded {
        if let Some(group) = group {
            signal(registry, GROUP_EXPANDED, group, cause, Some(node), [0; 2]);
        }
        for other in others {
            set_state(registry, other, true, cause);
        }
    }
    Ok(())
}

fn set_state(registry: &mut Registry, node: Entity, folded: bool, cause: u32) {
    registry.get_mut::<UiFoldable>(node).unwrap().folded = folded;
    sync_one(registry, node, folded);
    signal(registry, FOLDED, node, cause, None, [i64::from(folded), 0]);
}

fn sync_one(registry: &mut Registry, node: Entity, folded: bool) {
    if let Some(panel) = part(registry, node, "panel") {
        set_visible(registry, panel, !folded);
    }
    if let Some(content) = part(registry, node, "content") {
        set_visible(registry, content, !folded);
    }
    if let Some(title) = part(registry, node, "title") {
        button::set_pressed_silent(registry, title, !folded);
        let description = registry.get::<UiA11y>(title).copied().unwrap_or_default();
        let state = if folded {
            a11y::STATE_COLLAPSED
        } else {
            a11y::STATE_EXPANDED
        };
        let actions = a11y::ACTION_CLICK
            | if folded {
                a11y::ACTION_EXPAND
            } else {
                a11y::ACTION_COLLAPSE
            };
        let state = (description.state & !(a11y::STATE_COLLAPSED | a11y::STATE_EXPANDED)) | state;
        let actions =
            (description.actions & !(a11y::ACTION_EXPAND | a11y::ACTION_COLLAPSE)) | actions;
        if (state, actions) != (description.state, description.actions) {
            registry.insert(
                title,
                (UiA11y {
                    state,
                    actions,
                    ..description
                },),
            );
        }
    }
}

pub(crate) fn sync(registry: &mut Registry) {
    for (entity, state) in instances::<UiFoldable>(registry) {
        sync_one(registry, entity, state.folded);
    }
}

pub(crate) fn input(
    registry: &mut Registry,
    source: Entity,
    owner: Entity,
    name: u32,
    event: UiEvent,
) {
    if name != registry.intern("title").0 || registry.get::<UiPressable>(source).is_none() {
        return;
    }
    let Some(state) = registry.get::<UiFoldable>(owner).copied() else {
        return;
    };
    let folded = if event.kind == registry.intern("pressed").0 {
        !state.folded
    } else if event.kind == registry.intern("action").0 {
        match registry.symbol_name(luna_ecs::Symbol(event.i[0] as u32)) {
            Some("expand") => false,
            Some("collapse") => true,
            _ => return,
        }
    } else {
        return;
    };
    let _ = change(registry, owner, folded, event.cause);
}
