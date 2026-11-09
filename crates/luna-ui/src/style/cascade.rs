//! The lookup cascade: what a node's theme item is.
//!
//! 1. The node's own item (`theme_overrides`), when it looks up its own type or variation.
//! 2. The themes of the node and its ancestors (`UiStyle::theme`), nearest first; each theme
//!    tries the node's whole type chain before the next theme is asked.
//! 3. The project theme (`UiSettings::project_theme`), then the default theme, the same way.
//! 4. The default theme's answer for a missing item (black, 0, its default font and size, the
//!    fallback icon and style box).
//!
//! The type chain of a node's own type is its variation and the variation's bases, as declared
//! by the first theme (in the order above) that declares the variation, then its class and the
//! class's parents. An undeclared variation is not searched.

use luna_ecs::{Entity, World};

use super::theme::*;
use crate::*;

/// Node `e`'s value of item `name` of data type `dt`, looked up in `theme_type` (empty: the
/// node's own type).
pub fn resolve(world: &World, e: Entity, dt: u8, name: &str, theme_type: &str) -> ThemeValue {
    let c = Lookup::new(world, e, theme_type);
    if let Some(v) = id(world, name).and_then(|n| c.find(world, e, dt, n)) {
        return v;
    }
    match default_theme(world) {
        Some(d) => get_item(world, d, dt, name, ""),
        None => ThemeValue::missing(dt),
    }
}

/// [`resolve`] of each of `items` (data type, name) of node `e`'s own type, in their order.
pub(crate) fn resolve_each<'a>(
    world: &'a World,
    e: Entity,
    items: &'a [(u8, &'static str)],
) -> impl Iterator<Item = ThemeValue> + 'a {
    let c = Lookup::new(world, e, "");
    let d = default_theme(world);
    items.iter().map(move |&(dt, name)| {
        if let Some(v) = id(world, name).and_then(|n| c.find(world, e, dt, n)) {
            return v;
        }
        match d {
            Some(d) => get_item(world, d, dt, name, ""),
            None => ThemeValue::missing(dt),
        }
    })
}

/// Whether any of node `e`'s themes (or its own items) answers item `name`.
pub fn has(world: &World, e: Entity, dt: u8, name: &str, theme_type: &str) -> bool {
    let c = Lookup::new(world, e, theme_type);
    id(world, name).is_some_and(|n| c.find(world, e, dt, n).is_some())
}

fn id(world: &World, name: &str) -> Option<u32> {
    world.symbol(name).map(|s| s.0)
}

/// The themes and the type chain one lookup searches.
struct Lookup {
    own: bool,
    themes: Vec<Entity>,
    chain: Vec<u32>,
}

impl Lookup {
    fn new(world: &World, e: Entity, theme_type: &str) -> Lookup {
        let name_of = |id: u32| world.symbol_name(Symbol(id)).unwrap_or("");
        let style = world.get::<UiStyle>(e).copied().unwrap_or_default();
        let class = match style.type_name {
            0 => "Control",
            t => name_of(t),
        };
        let variation = name_of(style.variation);
        let own = theme_type.is_empty() || theme_type == class || theme_type == variation;
        let themes = themes(world, e);
        let native = |ty: &str| -> Vec<u32> {
            let chain = kinds::class_chain(ty).into_iter();
            chain.filter_map(|t| id(world, t)).collect()
        };
        let chain = if !own {
            native(theme_type)
        } else if style.variation == 0 {
            native(class)
        } else {
            let declaring = themes
                .iter()
                .find(|&&t| variation_base(world, t, style.variation).is_some());
            match declaring {
                Some(&t) => {
                    let mut chain = vec![];
                    let mut v = style.variation;
                    let class_id = id(world, class);
                    // A variation cycle stops once every link was taken.
                    while v != 0 && !chain.contains(&v) {
                        chain.push(v);
                        v = variation_base(world, t, v).unwrap_or(0);
                        if Some(v) == class_id {
                            break;
                        }
                    }
                    chain.extend(native(class));
                    chain
                }
                None => native(class),
            }
        };
        Lookup { own, themes, chain }
    }

    fn find(&self, world: &World, e: Entity, dt: u8, name: u32) -> Option<ThemeValue> {
        if self.own
            && let Some(v) = override_of(world, e, dt, name)
        {
            return Some(v);
        }
        for &t in &self.themes {
            for &ty in &self.chain {
                if has_id(world, t, dt, name, ty) {
                    return Some(get_id(world, t, dt, name, ty));
                }
            }
        }
        None
    }
}

/// The themes a node's lookups search: its own and its ancestors', nearest first (from a window
/// root on through its owner), then the project theme and the default theme.
pub(crate) fn themes(world: &World, e: Entity) -> Vec<Entity> {
    let mut out = vec![];
    let mut at = Some(e);
    // Owners may form a loop; no real tree is this deep.
    let mut hops = 0;
    while let Some(x) = at.filter(|_| hops < 4096) {
        hops += 1;
        let t = world.get::<UiStyle>(x).and_then(|s| s.theme);
        if let Some(t) = t.filter(|&t| world.get::<UiTheme>(t).is_some()) {
            out.push(t);
        }
        at = tree::parent(world, x).or_else(|| world.get::<UiWindow>(x)?.owner);
    }
    let settings = world.find_singleton(UI);
    let project = settings.and_then(|s| world.get::<UiSettings>(s)?.project_theme);
    if let Some(t) = project.filter(|&t| world.get::<UiTheme>(t).is_some()) {
        out.push(t);
    }
    out.extend(default_theme(world));
    out
}
