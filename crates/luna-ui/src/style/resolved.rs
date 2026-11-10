//! Resolved styles: the values of the theme items a node's kind reads, kept in the node's
//! `style` blob and refreshed before layout from the change logs of everything the cascade
//! reads. Layout and drawing follow that blob, so a theme change relayouts and repaints only
//! the nodes whose values changed, and those nodes get `theme_changed`.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU16, Ordering};
use std::sync::{Mutex, OnceLock};

use luna_ecs::{ChangeCursor, Component, Entity, Hierarchy, Registry};

use super::cascade;
use super::theme::*;
use crate::*;

/// A node's resolved style: 16 bytes naming the item list its components read, then 16 bytes
/// per item of that list, in its order.
pub const RESOLVED_BLOB: &str = "luna-ui::style";

/// The item lists nodes read (`kinds::theme_items`), by id.
type Items = &'static [(u8, &'static str)];
const MAX_LISTS: usize = 256;
static LISTS: [OnceLock<Items>; MAX_LISTS] = [const { OnceLock::new() }; MAX_LISTS];

/// The id of item list `items`, given on its first use.
fn list_id(items: Items) -> u16 {
    static IDS: Mutex<Vec<(usize, usize)>> = Mutex::new(vec![]);
    let key = (items.as_ptr() as usize, items.len());
    let mut ids = IDS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(i) = ids.iter().position(|k| *k == key) {
        return i as u16;
    }
    let i = ids.len();
    assert!(i < MAX_LISTS, "more than {MAX_LISTS} theme item lists");
    let _ = LISTS[i].set(items);
    ids.push(key);
    i as u16
}

/// A theme item read by index: where it sits in each item list is found once.
pub(crate) struct Item {
    dt: u8,
    name: &'static str,
    /// Per list id: 0 not looked up yet, `u16::MAX` absent, else its index + 1.
    at: [AtomicU16; MAX_LISTS],
}

impl Item {
    pub(crate) const fn new(dt: u8, name: &'static str) -> Self {
        Item {
            dt,
            name,
            at: [const { AtomicU16::new(0) }; MAX_LISTS],
        }
    }

    fn index(&self, list: usize) -> Option<usize> {
        match self.at[list].load(Ordering::Relaxed) {
            0 => {
                let items = LISTS[list].get()?;
                let at = position(items, self.dt, self.name);
                let n = at.map_or(u16::MAX, |i| i as u16 + 1);
                self.at[list].store(n, Ordering::Relaxed);
                at
            }
            u16::MAX => None,
            n => Some(n as usize - 1),
        }
    }
}

fn position(items: Items, dt: u8, name: &str) -> Option<usize> {
    items.iter().position(|&(d, n)| d == dt && n == name)
}

/// Node `e`'s resolved values: its list id and the values' bytes.
fn resolved(registry: &Registry, e: Entity) -> Option<(usize, &[u8])> {
    let bytes = blob_bytes(registry, e, RESOLVED_BLOB);
    let (head, values) = bytes.split_at_checked(16)?;
    Some((u16::from_le_bytes([head[0], head[1]]) as usize, values))
}

fn at(values: &[u8], dt: u8, i: usize) -> Option<ThemeValue> {
    let b = values.get(i * 16..(i + 1) * 16)?;
    Some(ThemeValue::from_bytes(dt, b))
}

/// Node `e`'s value of item `name` of its own type: as last resolved when its components read
/// the item, else looked up now.
pub fn value(registry: &Registry, e: Entity, dt: u8, name: &str) -> ThemeValue {
    let kept = resolved(registry, e).and_then(|(list, values)| {
        let i = position(LISTS[list].get()?, dt, name)?;
        at(values, dt, i)
    });
    kept.unwrap_or_else(|| cascade::resolve(registry, e, dt, name, ""))
}

/// [`value`] of `item`, found by index.
pub(crate) fn item_value(registry: &Registry, e: Entity, item: &Item) -> ThemeValue {
    let kept =
        resolved(registry, e).and_then(|(list, values)| at(values, item.dt, item.index(list)?));
    kept.unwrap_or_else(|| cascade::resolve(registry, e, item.dt, item.name, ""))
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

/// The resolver's memory (part of the module cache): change-log cursors and each node's parent
/// as of the last refresh.
pub(crate) struct Styles {
    logs: Vec<(ChangeCursor, Scope)>,
    parents: luna_ecs::EntityMap<Option<Entity>>,
    ready: bool,
}

impl Styles {
    pub(crate) fn new(registry: &mut Registry) -> Self {
        fn track<C: Component>(registry: &mut Registry, scope: Scope) -> (ChangeCursor, Scope) {
            let id = registry.register::<C>();
            (registry.track_changes(id), scope)
        }
        let mut logs = vec![
            track::<UiStyle>(registry, Scope::Subtree),
            // The components whose systems read theme items decide which items a node holds.
            track::<UiBox>(registry, Scope::Node),
            track::<text::UiLabel>(registry, Scope::Node),
            track::<UiPanelBox>(registry, Scope::Node),
            track::<UiPanel>(registry, Scope::Node),
            track::<UiSeparator>(registry, Scope::Node),
            track::<UiMargin>(registry, Scope::Node),
            track::<UiGrid>(registry, Scope::Node),
            track::<UiFlow>(registry, Scope::Node),
            track::<UiSplit>(registry, Scope::Node),
            track::<widgets::range::UiSlider>(registry, Scope::Node),
            track::<widgets::range::UiScrollBar>(registry, Scope::Node),
            track::<widgets::range::UiProgress>(registry, Scope::Node),
            track::<crate::widgets::button::UiButton>(registry, Scope::Node),
            track::<crate::widgets::button::UiCheck>(registry, Scope::Node),
            track::<crate::widgets::button::UiLink>(registry, Scope::Node),
            track::<crate::widgets::foldable::UiFoldable>(registry, Scope::Node),
            track::<crate::widgets::tabs::UiTabBar>(registry, Scope::Node),
            track::<crate::widgets::tab_container::UiTabContainer>(registry, Scope::Node),
            track::<crate::widgets::scroll::UiScroll>(registry, Scope::Node),
            track::<crate::widgets::item_list::UiItemList>(registry, Scope::Node),
            track::<crate::widgets::item_list::UiListItem>(registry, Scope::Node),
            track::<crate::widgets::rich_text::UiRichText>(registry, Scope::Node),
            track::<crate::widgets::tree::UiTree>(registry, Scope::Node),
            track::<UiNode>(registry, Scope::Subtree),
            track::<Hierarchy>(registry, Scope::Moved),
            track::<UiTheme>(registry, Scope::Theme),
            track::<UiSettings>(registry, Scope::All),
            track::<UiThemeFallbacks>(registry, Scope::All),
        ];
        for (blob, scope) in [
            (OVERRIDES_BLOB, Scope::Node),
            (ITEMS_BLOB, Scope::Theme),
            (VARIATIONS_BLOB, Scope::Theme),
        ] {
            let id = registry.register_blob(blob);
            logs.push((registry.track_blob_changes(id), scope));
        }
        Styles {
            logs,
            parents: Default::default(),
            ready: false,
        }
    }
}

/// What a node's resolved values depend on: its item list, its type, its own items and the
/// themes it looks in.
#[derive(PartialEq, Eq, Hash)]
struct Shared {
    items: (usize, usize),
    type_name: u32,
    variation: u32,
    overrides: Vec<u8>,
    themes: Vec<Entity>,
}

/// The items node `e` reads and what resolves them; none when it reads none.
fn shared(registry: &Registry, e: Entity) -> Option<(Items, Shared)> {
    registry.get::<UiNode>(e)?;
    let items = kinds::theme_items(registry, e);
    if items.is_empty() {
        return None;
    }
    let s = registry.get::<UiStyle>(e).copied().unwrap_or_default();
    let key = Shared {
        items: (items.as_ptr() as usize, items.len()),
        type_name: s.type_name,
        variation: s.variation,
        overrides: blob_bytes(registry, e, OVERRIDES_BLOB).to_vec(),
        themes: cascade::themes(registry, e),
    };
    Some((items, key))
}

/// Whether the default theme is missing or was built for another scale or default font.
fn stale_default_theme(registry: &Registry, s: &UiSettings) -> bool {
    let Some(theme) = default_theme(registry) else {
        return true;
    };
    let t = registry.get::<UiTheme>(theme).unwrap();
    let font = match s.default_font {
        Some(f) => t.default_font == Some(f),
        // The built-in font is the theme's own.
        None => t
            .default_font
            .is_some_and(|f| registry.parent(f) == Some(theme)),
    };
    t.default_base_scale != s.theme_scale.clamp(0.5, 8.0) || !font
}

/// Rebuilds the default theme when the settings ask for another one, then re-resolves the
/// nodes the logged changes can restyle. Layout calls it first.
pub(crate) fn sync(registry: &mut Registry, st: &mut Styles, pending: &mut events::Pending) {
    let settings = all::<UiSettings>(registry).first().map(|(_, s)| *s);
    if let Some(s) = settings.filter(|s| stale_default_theme(registry, s)) {
        super::default_theme::build(registry, s.theme_scale, s.default_font);
    }
    let (mut everything, mut moved) = (!st.ready, false);
    let mut nodes = luna_ecs::EntitySet::default();
    let (mut subtrees, mut themes) = (vec![], vec![]);
    for (cursor, scope) in &mut st.logs {
        let Some(list) = registry.read_changes(cursor) else {
            everything = true;
            continue;
        };
        for &e in list {
            match scope {
                Scope::Node => {
                    nodes.insert(e);
                }
                Scope::Subtree => subtrees.push(e),
                Scope::Moved if registry.get::<UiNode>(e).is_none() => moved = true,
                Scope::Moved => {
                    moved = true;
                    let parent = tree::parent(registry, e);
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
        let global = |t: &Entity| Some(*t) == default_theme(registry) || Some(*t) == project;
        if themes.iter().any(global) {
            everything = true;
        } else {
            let owners = all::<UiStyle>(registry).into_iter();
            let owners = owners.filter(|(_, s)| s.theme.is_some_and(|t| themes.contains(&t)));
            subtrees.extend(owners.map(|(e, _)| e));
        }
    }
    if everything {
        nodes = all::<UiNode>(registry)
            .into_iter()
            .map(|(e, _)| e)
            .collect();
        st.parents = nodes
            .iter()
            .map(|&e| (e, tree::parent(registry, e)))
            .collect();
    } else {
        while let Some(e) = subtrees.pop() {
            if nodes.insert(e) {
                subtrees.extend(tree::children(registry, e));
            }
        }
    }
    if moved {
        st.parents.retain(|&e, _| registry.contains(e));
    }
    st.ready = true;
    // In entity order, as before the set was hashed.
    let mut nodes: Vec<Entity> = nodes.into_iter().collect();
    nodes.sort_unstable();
    restyle(registry, nodes, Some(pending));
}

/// Resolves the styles of those of `nodes` that have none yet: a node's first style is not a
/// change.
pub(crate) fn resolve_new(registry: &mut Registry, nodes: &[Entity]) {
    let id = registry.register_blob(RESOLVED_BLOB);
    let new = nodes
        .iter()
        .copied()
        .filter(|&e| registry.blob(e, id).is_none());
    let new: Vec<Entity> = new.collect();
    restyle(registry, new, None);
}

/// Resolves the values of the items each of `nodes` reads into its resolved style, and queues
/// `theme_changed` on `pending` for a node whose values changed.
fn restyle(
    registry: &mut Registry,
    nodes: impl IntoIterator<Item = Entity>,
    mut pending: Option<&mut events::Pending>,
) {
    let id = registry.register_blob(RESOLVED_BLOB);
    let nodes: Vec<Entity> = nodes.into_iter().collect();
    // What each node reads, worked out in parallel.
    let keys = crate::layout::par_map(registry, &nodes, |e| shared(registry, e));
    // Nodes that read the same items of the same type, with the same own items, under the same
    // themes resolve the same values.
    let mut shared: HashMap<Shared, Vec<u8>> = HashMap::new();
    let mut ids: HashMap<(usize, usize), u16> = HashMap::new();
    for (e, key) in nodes.into_iter().zip(keys) {
        let Some((items, key)) = key else {
            continue;
        };
        let list = key.items;
        let values = shared.entry(key).or_insert_with(|| {
            let n = *ids.entry(list).or_insert_with(|| list_id(items));
            let mut head = [0; 16];
            head[..2].copy_from_slice(&n.to_le_bytes());
            let values = cascade::resolve_each(registry, e, items).flat_map(ThemeValue::to_bytes);
            head.into_iter().chain(values).collect()
        });
        let old = registry.blob(e, id);
        if old != Some(&values[..]) {
            // A node's first style is not a change.
            let changed = old.is_some();
            registry.set_blob(e, id, values.clone());
            if let Some(p) = pending.as_deref_mut().filter(|_| changed) {
                p.queue(registry, "theme_changed", events::CAUSE_API, e);
            }
        }
    }
}
