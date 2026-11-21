//! The kit operations that need to create parts, emit events or move focus.

use luna_abi::status::{FAILED, INVALID, NOT_FOUND, WRONG_PHASE};
use luna_app::{ApiCall, ModuleContext, ModuleError};
use luna_ecs::{Entity, Registry, Symbol, component};

use crate::{
    ACCEPT_DIALOG, CONFIRMATION_DIALOG, FOLDABLE, MENU_BUTTON, OPTION_BUTTON, SPIN_BOX, SPLIT,
    TAB_BAR, TAB_CONTAINER, UiDialog, UiTabBar, UiTabContainer, add_tab, add_tab_page, move_tab,
    set_current_tab, show_dialog, spawn_accept_dialog, spawn_confirmation_dialog, spawn_foldable,
    spawn_menu_button, spawn_option_button, spawn_spin_box, spawn_split, spawn_tab_bar,
    spawn_tab_container,
};

component! {
    /// A complete kit widget to create under a UI node, or on its own.
    #[derive(Default)]
    pub struct SpawnWidget {
        #[symbol] pub kind: u32,
        pub parent: Option<Entity>,
    }
}

component! {
    /// The created widget or tab.
    #[derive(Default)]
    pub struct KitNode { pub node: Option<Entity> }
}

component! {
    /// A tab to append, with a page when the target is a tab container.
    #[derive(Default)]
    pub struct TabInsert {
        pub node: Option<Entity>,
        pub page: Option<Entity>,
        #[symbol] pub title: u32,
    }
}

component! {
    /// The index to select in a tab strip.
    #[derive(Default)]
    pub struct TabSelect { pub node: Option<Entity>, pub index: i32 }
}

component! {
    /// The indices of a tab before and after a move.
    #[derive(Default)]
    pub struct TabMove { pub node: Option<Entity>, pub from: u32, pub to: u32 }
}

component! {
    /// A dialog to show centred at the requested size.
    #[derive(Default)]
    pub struct ShowDialog { pub dialog: Option<Entity>, pub size: [f32; 2] }
}

component! {
    /// Output of a kit operation with no data to return.
    #[derive(Default)]
    pub struct KitDone {}
}

luna_app::api! {
    /// Typed calls into the kit's widget API.
    pub mod kit_api = "luna.ui_kit.widgets.v1", minor 0 {
        0 => #[since(0)] #[thread(exclusive)] #[status(OK, NOT_FOUND, INVALID, FAILED)]
            fn spawn(SpawnWidget) -> KitNode;
        1 => #[since(0)] #[thread(exclusive)] #[status(OK, NOT_FOUND, INVALID)]
            fn add_tab(TabInsert) -> KitNode;
        2 => #[since(0)] #[thread(exclusive)] #[status(OK, NOT_FOUND, INVALID)]
            fn select_tab(TabSelect) -> KitDone;
        3 => #[since(0)] #[thread(exclusive)] #[status(OK, NOT_FOUND, INVALID)]
            fn move_tab(TabMove) -> KitDone;
        4 => #[since(0)] #[thread(exclusive)] #[status(OK, NOT_FOUND, INVALID, FAILED)]
            fn show_dialog(ShowDialog) -> KitDone;
    }
}

pub(crate) fn provide(ctx: &mut ModuleContext) -> Result<(), ModuleError> {
    ctx.provide(kit_api::table(), |call| {
        invoke(call).unwrap_or_else(|status| status)
    })
}

fn tab_strip(registry: &Registry, node: Option<Entity>) -> Result<Entity, i32> {
    node.filter(|&node| {
        registry.get::<UiTabBar>(node).is_some() || registry.get::<UiTabContainer>(node).is_some()
    })
    .ok_or(NOT_FOUND)
}

fn spawn(registry: &mut Registry, args: SpawnWidget) -> Result<Entity, i32> {
    if args
        .parent
        .is_some_and(|node| registry.get::<luna_ui::UiNode>(node).is_none())
    {
        return Err(NOT_FOUND);
    }
    match registry.symbol_name(Symbol(args.kind)) {
        Some(SPIN_BOX) => spawn_spin_box(registry, args.parent),
        Some(OPTION_BUTTON) => spawn_option_button(registry, args.parent),
        Some(MENU_BUTTON) => spawn_menu_button(registry, args.parent, ""),
        Some(TAB_BAR) => spawn_tab_bar(registry, args.parent),
        Some(TAB_CONTAINER) => spawn_tab_container(registry, args.parent),
        Some(ACCEPT_DIALOG) => spawn_accept_dialog(registry, args.parent, ""),
        Some(CONFIRMATION_DIALOG) => spawn_confirmation_dialog(registry, args.parent, ""),
        Some(FOLDABLE) => spawn_foldable(registry, args.parent, ""),
        Some(SPLIT) => spawn_split(registry, args.parent, false),
        _ => return Err(INVALID),
    }
    .map_err(|_| FAILED)
}

fn invoke(call: &mut ApiCall) -> Result<i32, i32> {
    match call.entry {
        0 => {
            let args = call.input::<SpawnWidget>()?;
            let registry = call.registry.write().ok_or(WRONG_PHASE)?;
            let node = spawn(registry, args)?;
            Ok(call.output(&KitNode { node: Some(node) }))
        }
        1 => {
            let args = call.input::<TabInsert>()?;
            let registry = call.registry.write().ok_or(WRONG_PHASE)?;
            let node = tab_strip(registry, args.node)?;
            let title = registry
                .symbol_name(Symbol(args.title))
                .ok_or(INVALID)?
                .to_owned();
            let container = registry.get::<UiTabContainer>(node).is_some();
            let tab = match args.page {
                Some(page) if container => add_tab_page(registry, node, page, title),
                None if !container => add_tab(registry, node, title),
                _ => return Err(INVALID),
            }
            .map_err(|_| INVALID)?;
            Ok(call.output(&KitNode { node: Some(tab) }))
        }
        2 => {
            let args = call.input::<TabSelect>()?;
            let registry = call.registry.write().ok_or(WRONG_PHASE)?;
            let node = tab_strip(registry, args.node)?;
            set_current_tab(registry, node, args.index).map_err(|_| INVALID)?;
            Ok(call.output(&KitDone {}))
        }
        3 => {
            let args = call.input::<TabMove>()?;
            let registry = call.registry.write().ok_or(WRONG_PHASE)?;
            let node = tab_strip(registry, args.node)?;
            move_tab(registry, node, args.from as usize, args.to as usize).map_err(|_| INVALID)?;
            Ok(call.output(&KitDone {}))
        }
        4 => {
            let args = call.input::<ShowDialog>()?;
            let registry = call.registry.write().ok_or(WRONG_PHASE)?;
            let dialog = args
                .dialog
                .filter(|&node| registry.get::<UiDialog>(node).is_some())
                .ok_or(NOT_FOUND)?;
            if !args
                .size
                .iter()
                .all(|size| size.is_finite() && *size >= 0.0)
            {
                return Err(INVALID);
            }
            show_dialog(registry, dialog, args.size).map_err(|_| FAILED)?;
            Ok(call.output(&KitDone {}))
        }
        _ => Err(INVALID),
    }
}
