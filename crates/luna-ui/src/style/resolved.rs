//! Resolved styles: the values of the theme items a node's kind reads, kept in the node's
//! `style` blob and refreshed before layout from the change logs of everything the cascade
//! reads. Layout and drawing follow that blob, so a theme change relayouts and repaints only
//! the nodes whose values changed, and those nodes get `theme_changed`.

use std::collections::{BTreeSet, HashMap};

use luna_ecs::{ChangeCursor, Component, Entity, Hierarchy, World};

use super::cascade;
use super::theme::*;
use crate::*;

/// A node's resolved style: 16 bytes per item its kind reads, in the kind's order.
pub const RESOLVED_BLOB: &str = "luna-ui::style";

/// Node `e`'s value of item `name` of its own type: as last resolved when its kind reads the
/// item, else looked up now.
pub fn value(world: &World, e: Entity, dt: u8, name: &str) -> ThemeValue {
    let kind = world.get::<UiKind>(e).map_or(0, |k| k.kind);
    let kind = world.resource::<UiNames>().and_then(|n| n.name(kind));
    let items = kinds::theme_items(kind.unwrap_or(""));
    let at = items.iter().position(|&(d, n)| d == dt && n == name);
    let bytes = blob_bytes(world, e, RESOLVED_BLOB);
    match at {
        Some(i) if bytes.len() >= (i + 1) * 16 => {
            ThemeValue::from_bytes(dt, &bytes[i * 16..(i + 1) * 16])
        }
        _ => cascade::resolve(world, e, dt, name, ""),
    }
}

/// Which nodes a logged change can restyle.
#[derive(Clone, Copy)]
enum Scope {
    Node,
    Subtree,
    /// A node whose parent may have changed.
    Moved,
    /// A theme: the nodes under it, or all of them for the project and default themes.
    Theme,
    All,
}

/// The resolver's memory (a World resource): change-log cursors and each node's parent as of
/// the last refresh.
pub(crate) struct Styles {
    logs: Vec<(ChangeCursor, Scope)>,
    parents: HashMap<Entity, Option<Entity>>,
    ready: bool,
}

impl Styles {
    fn new(world: &mut World) -> Self {
        fn track<C: Component>(world: &mut World, scope: Scope) -> (ChangeCursor, Scope) {
            let id = world.register::<C>();
            (world.track_changes(id), scope)
        }
        let mut logs = vec![
            track::<UiStyle>(world, Scope::Subtree),
            track::<UiKind>(world, Scope::Node),
            track::<UiNode>(world, Scope::Subtree),
            track::<Hierarchy>(world, Scope::Moved),
            track::<UiTheme>(world, Scope::Theme),
            track::<UiSettings>(world, Scope::All),
            track::<UiThemeFallbacks>(world, Scope::All),
        ];
        for (blob, scope) in [
            (OVERRIDES_BLOB, Scope::Node),
            (ITEMS_BLOB, Scope::Theme),
            (VARIATIONS_BLOB, Scope::Theme),
        ] {
            let id = world.register_blob(blob);
            logs.push((world.track_blob_changes(id), scope));
        }
        Styles {
            logs,
            parents: HashMap::new(),
            ready: false,
        }
    }
}

/// Whether the default theme is missing or was built for another scale or default font.
fn stale_default_theme(world: &World, s: &UiSettings) -> bool {
    let Some(theme) = default_theme(world) else {
        return true;
    };
    let t = world.get::<UiTheme>(theme).unwrap();
    let font = match s.default_font {
        Some(f) => t.default_font == Some(f),
        // The built-in font is the theme's own.
        None => t
            .default_font
            .is_some_and(|f| world.parent(f) == Some(theme)),
    };
    t.default_base_scale != s.theme_scale.clamp(0.5, 8.0) || !font
}

/// Rebuilds the default theme when the settings ask for another one, then re-resolves the
/// nodes the logged changes can restyle. Layout calls it first.
pub(crate) fn sync(world: &mut World) {
    let mut st = match world.remove_resource::<Styles>() {
        Some(st) => st,
        None => Styles::new(world),
    };
    let settings = all::<UiSettings>(world).first().map(|(_, s)| *s);
    if let Some(s) = settings.filter(|s| stale_default_theme(world, s)) {
        super::default_theme::build(world, s.theme_scale, s.default_font);
    }
    let (mut everything, mut moved) = (!st.ready, false);
    let (mut nodes, mut subtrees, mut themes) = (BTreeSet::new(), vec![], vec![]);
    for (cursor, scope) in &mut st.logs {
        let Some(list) = world.read_changes(cursor) else {
            everything = true;
            continue;
        };
        for &e in list {
            match scope {
                Scope::Node => {
                    nodes.insert(e);
                }
                Scope::Subtree => subtrees.push(e),
                Scope::Moved if world.get::<UiNode>(e).is_none() => moved = true,
                Scope::Moved => {
                    moved = true;
                    let parent = tree::parent(world, e);
                    if st.parents.insert(e, parent) != Some(parent) {
                        subtrees.push(e);
                    }
                }
                Scope::Theme => themes.push(e),
                Scope::All => everything = true,
            }
        }
    }
    if !everything && !themes.is_empty() {
        let project = settings.and_then(|s| s.project_theme);
        let global = |t: &Entity| Some(*t) == default_theme(world) || Some(*t) == project;
        if themes.iter().any(global) {
            everything = true;
        } else {
            let owners = all::<UiStyle>(world).into_iter();
            let owners = owners.filter(|(_, s)| s.theme.is_some_and(|t| themes.contains(&t)));
            subtrees.extend(owners.map(|(e, _)| e));
        }
    }
    if everything {
        nodes = all::<UiNode>(world).into_iter().map(|(e, _)| e).collect();
        st.parents = nodes.iter().map(|&e| (e, tree::parent(world, e))).collect();
    } else {
        while let Some(e) = subtrees.pop() {
            if nodes.insert(e) {
                subtrees.extend(tree::children(world, e));
            }
        }
    }
    if moved {
        st.parents.retain(|&e, _| world.contains(e));
    }
    st.ready = true;
    let blob = world.register_blob(RESOLVED_BLOB);
    for e in nodes {
        let (Some(_), Some(kind)) = (world.get::<UiNode>(e), world.get::<UiKind>(e)) else {
            continue;
        };
        let kind = world.resource::<UiNames>().and_then(|n| n.name(kind.kind));
        let items = kinds::theme_items(kind.unwrap_or(""));
        if items.is_empty() {
            continue;
        }
        let values = items
            .iter()
            .flat_map(|&(dt, name)| cascade::resolve(world, e, dt, name, "").to_bytes());
        let values: Vec<u8> = values.collect();
        let old = world.blob(e, blob);
        if old != Some(&values[..]) {
            // A node's first style is not a change.
            let changed = old.is_some();
            world.set_blob(e, blob, values);
            if changed {
                events::queue(world, "theme_changed", events::CAUSE_API, e);
            }
        }
    }
    world.insert_resource(st);
}
