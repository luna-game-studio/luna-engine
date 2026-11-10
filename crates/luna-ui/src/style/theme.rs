//! Themes: entities with [`UiTheme`] holding styling items keyed by (theme type, item name,
//! data type) in the `theme_items` blob, and type variations in the `theme_variations` blob.
//! A node's own items (Godot's `add_theme_*_override`) are its `theme_overrides` blob, in the
//! same record format.
//!
//! Names are Registry symbols. A type name is ASCII letters, digits and `_` (empty allowed); an
//! item name is the same and not empty. A resource item (font, icon, style box) may hold no
//! entity and a font size may be -1: such a placeholder means "the theme's default".

use luna_ecs::{Entity, Registry, component};

use crate::*;

/// The data types of theme items (Godot's `Theme.DataType`).
pub const DATA_COLOR: u8 = 0;
pub const DATA_CONSTANT: u8 = 1;
pub const DATA_FONT: u8 = 2;
pub const DATA_FONT_SIZE: u8 = 3;
pub const DATA_ICON: u8 = 4;
pub const DATA_STYLEBOX: u8 = 5;

/// A theme's items: sorted 28-byte records `type: u32, item: u32, data type: u8, 3 bytes
/// padding, value: [u8; 16]` (little endian; a colour is four f32, a constant or font size an
/// i32, a resource an entity as u64 with 0 for none).
pub const ITEMS_BLOB: &str = "luna-ui::theme_items";
/// A theme's type variations: 8-byte records `variation: u32, base: u32`.
pub const VARIATIONS_BLOB: &str = "luna-ui::theme_variations";
/// A node's own items, records as in [`ITEMS_BLOB`] with type 0.
pub const OVERRIDES_BLOB: &str = "luna-ui::theme_overrides";

/// The fallback font size when no theme sets one.
pub const FALLBACK_FONT_SIZE: i32 = 16;

component! {
    /// A theme resource entity. `default_font` answers every font a non-variation type looks
    /// up in this theme; `default_font_size` (when > 0) every font size; `default_base_scale`
    /// (when > 0) is the scale the theme was made for.
    pub struct UiTheme {
        pub default_font: Option<Entity>,
        pub default_font_size: i32,
        pub default_base_scale: f32,
    }
}

impl Default for UiTheme {
    fn default() -> Self {
        UiTheme {
            default_font: None,
            default_font_size: -1,
            default_base_scale: 0.0,
        }
    }
}

component! {
    /// What any theme answers for a missing icon or style box; held by the default theme.
    #[derive(Default)]
    pub struct UiThemeFallbacks { pub icon: Option<Entity>, pub stylebox: Option<Entity> }
}

/// One theme item's value.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ThemeValue {
    Color([f32; 4]),
    Constant(i32),
    Font(Option<Entity>),
    FontSize(i32),
    Icon(Option<Entity>),
    StyleBox(Option<Entity>),
}

impl ThemeValue {
    pub fn data_type(&self) -> u8 {
        match self {
            ThemeValue::Color(_) => DATA_COLOR,
            ThemeValue::Constant(_) => DATA_CONSTANT,
            ThemeValue::Font(_) => DATA_FONT,
            ThemeValue::FontSize(_) => DATA_FONT_SIZE,
            ThemeValue::Icon(_) => DATA_ICON,
            ThemeValue::StyleBox(_) => DATA_STYLEBOX,
        }
    }

    /// The colour; black for other types.
    pub fn color(&self) -> [f32; 4] {
        match self {
            ThemeValue::Color(c) => *c,
            _ => [0.0, 0.0, 0.0, 1.0],
        }
    }

    /// The constant or font size; 0 for other types.
    pub fn int(&self) -> i32 {
        match self {
            ThemeValue::Constant(v) | ThemeValue::FontSize(v) => *v,
            _ => 0,
        }
    }

    /// The font, icon or style box entity.
    pub fn entity(&self) -> Option<Entity> {
        match self {
            ThemeValue::Font(e) | ThemeValue::Icon(e) | ThemeValue::StyleBox(e) => *e,
            _ => None,
        }
    }

    /// Whether this is a real value rather than a "use the default" placeholder.
    fn is_set(&self) -> bool {
        match self {
            ThemeValue::Font(e) | ThemeValue::Icon(e) | ThemeValue::StyleBox(e) => e.is_some(),
            ThemeValue::FontSize(v) => *v > 0,
            _ => true,
        }
    }

    pub(crate) fn to_bytes(self) -> [u8; 16] {
        let mut b = [0u8; 16];
        match self {
            ThemeValue::Color(c) => {
                for (i, v) in c.iter().enumerate() {
                    b[i * 4..i * 4 + 4].copy_from_slice(&v.to_le_bytes());
                }
            }
            ThemeValue::Constant(v) | ThemeValue::FontSize(v) => {
                b[..4].copy_from_slice(&v.to_le_bytes())
            }
            ThemeValue::Font(e) | ThemeValue::Icon(e) | ThemeValue::StyleBox(e) => {
                b[..8].copy_from_slice(&e.map_or(0, Entity::to_bits).to_le_bytes())
            }
        }
        b
    }

    pub(crate) fn from_bytes(dt: u8, b: &[u8]) -> ThemeValue {
        let word = |i: usize| <[u8; 4]>::try_from(&b[i * 4..i * 4 + 4]).unwrap();
        let entity = || Entity::from_bits(u64::from_le_bytes(b[..8].try_into().unwrap()));
        match dt {
            DATA_COLOR => ThemeValue::Color(std::array::from_fn(|i| f32::from_le_bytes(word(i)))),
            DATA_CONSTANT => ThemeValue::Constant(i32::from_le_bytes(word(0))),
            DATA_FONT => ThemeValue::Font(entity()),
            DATA_FONT_SIZE => ThemeValue::FontSize(i32::from_le_bytes(word(0))),
            DATA_ICON => ThemeValue::Icon(entity()),
            _ => ThemeValue::StyleBox(entity()),
        }
    }

    /// The value of a missing item of type `dt`, before the theme's defaults apply.
    pub(crate) fn missing(dt: u8) -> ThemeValue {
        match dt {
            DATA_COLOR => ThemeValue::Color([0.0, 0.0, 0.0, 1.0]),
            DATA_CONSTANT => ThemeValue::Constant(0),
            DATA_FONT => ThemeValue::Font(None),
            DATA_FONT_SIZE => ThemeValue::FontSize(-1),
            DATA_ICON => ThemeValue::Icon(None),
            _ => ThemeValue::StyleBox(None),
        }
    }
}

/// One record of an items blob.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Item {
    pub ty: u32,
    pub name: u32,
    pub dt: u8,
    pub value: [u8; 16],
}

const RECORD: usize = 28;

impl Item {
    fn key(&self) -> (u32, u32, u8) {
        (self.ty, self.name, self.dt)
    }

    pub fn value(&self) -> ThemeValue {
        ThemeValue::from_bytes(self.dt, &self.value)
    }
}

pub(crate) fn read_items(bytes: &[u8]) -> Vec<Item> {
    bytes
        .as_chunks::<RECORD>()
        .0
        .iter()
        .map(|r| Item {
            ty: u32::from_le_bytes(r[0..4].try_into().unwrap()),
            name: u32::from_le_bytes(r[4..8].try_into().unwrap()),
            dt: r[8],
            value: r[12..28].try_into().unwrap(),
        })
        .collect()
}

fn write_items(items: &[Item]) -> Vec<u8> {
    let mut out = Vec::with_capacity(items.len() * RECORD);
    for i in items {
        out.extend_from_slice(&i.ty.to_le_bytes());
        out.extend_from_slice(&i.name.to_le_bytes());
        out.extend_from_slice(&[i.dt, 0, 0, 0]);
        out.extend_from_slice(&i.value);
    }
    out
}

/// The record of (`ty`, `name`, `dt`) in a sorted items blob.
pub(crate) fn find(bytes: &[u8], ty: u32, name: u32, dt: u8) -> Option<ThemeValue> {
    let n = bytes.len() / RECORD;
    let key = |i: usize| {
        let r = &bytes[i * RECORD..(i + 1) * RECORD];
        let word = |o: usize| u32::from_le_bytes(r[o..o + 4].try_into().unwrap());
        (word(0), word(4), r[8])
    };
    let (mut lo, mut hi) = (0, n);
    while lo < hi {
        let mid = (lo + hi) / 2;
        match key(mid).cmp(&(ty, name, dt)) {
            std::cmp::Ordering::Less => lo = mid + 1,
            std::cmp::Ordering::Greater => hi = mid,
            std::cmp::Ordering::Equal => {
                let r = &bytes[mid * RECORD..(mid + 1) * RECORD];
                return Some(ThemeValue::from_bytes(dt, &r[12..28]));
            }
        }
    }
    None
}

pub(crate) fn read_pairs(bytes: &[u8]) -> Vec<(u32, u32)> {
    bytes
        .as_chunks::<8>()
        .0
        .iter()
        .map(|r| {
            let word = |o: usize| u32::from_le_bytes(r[o..o + 4].try_into().unwrap());
            (word(0), word(4))
        })
        .collect()
}

fn write_pairs(pairs: &[(u32, u32)]) -> Vec<u8> {
    pairs
        .iter()
        .flat_map(|(a, b)| [a.to_le_bytes(), b.to_le_bytes()].concat())
        .collect()
}

fn valid_type(name: &str) -> bool {
    name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

fn check_type(name: &str) -> Result<(), String> {
    if valid_type(name) {
        Ok(())
    } else {
        Err(format!(
            "invalid theme type name `{name}`: use ASCII letters, digits and `_`"
        ))
    }
}

fn check_item(name: &str) -> Result<(), String> {
    if !name.is_empty() && valid_type(name) {
        Ok(())
    } else {
        Err(format!(
            "invalid theme item name `{name}`: use ASCII letters, digits and `_`, not empty"
        ))
    }
}

fn check_theme(registry: &Registry, theme: Entity) -> Result<(), String> {
    match registry.get::<UiTheme>(theme) {
        Some(_) => Ok(()),
        None => Err(format!("entity {} is not a theme", theme.to_bits())),
    }
}

pub(crate) fn blob_bytes<'a>(registry: &'a Registry, e: Entity, blob: &str) -> &'a [u8] {
    let id = registry.blob_id(blob);
    id.and_then(|id| registry.blob(e, id)).unwrap_or(&[])
}

fn set_blob(registry: &mut Registry, e: Entity, blob: &str, bytes: Vec<u8>) {
    let id = registry.register_blob(blob);
    if registry.blob(e, id) != Some(&bytes[..]) {
        registry.set_blob(e, id, bytes);
    }
}

pub(crate) fn register(registry: &mut Registry) {
    registry.register::<UiTheme>();
    registry.register::<UiThemeFallbacks>();
    for b in [ITEMS_BLOB, VARIATIONS_BLOB, OVERRIDES_BLOB] {
        registry.register_blob(b);
    }
}

/// Spawns an empty theme.
pub fn spawn_theme(registry: &mut Registry) -> Entity {
    registry.spawn((UiTheme::default(),))
}

fn id(registry: &Registry, name: &str) -> Option<u32> {
    registry.symbol(name).map(|s| s.0)
}

/// Edits the item records of `e`'s `blob`.
fn edit_items<R>(
    registry: &mut Registry,
    e: Entity,
    blob: &str,
    f: impl FnOnce(&mut Vec<Item>) -> Result<R, String>,
) -> Result<R, String> {
    let mut items = read_items(blob_bytes(registry, e, blob));
    let r = f(&mut items)?;
    items.sort_by_key(Item::key);
    set_blob(registry, e, blob, write_items(&items));
    Ok(r)
}

fn put(items: &mut Vec<Item>, item: Item) {
    match items.iter_mut().find(|i| i.key() == item.key()) {
        Some(i) => *i = item,
        None => items.push(item),
    }
}

/// Sets item `name` of `ty` (Godot's `set_theme_item`).
pub fn set_item(
    registry: &mut Registry,
    theme: Entity,
    name: &str,
    ty: &str,
    value: ThemeValue,
) -> Result<(), String> {
    check_theme(registry, theme)?;
    check_type(ty)?;
    check_item(name)?;
    let (ty, name) = (registry.intern(ty).0, registry.intern(name).0);
    edit_items(registry, theme, ITEMS_BLOB, |items| {
        let (dt, value) = (value.data_type(), value.to_bytes());
        put(
            items,
            Item {
                ty,
                name,
                dt,
                value,
            },
        );
        Ok(())
    })
}

/// Every item of `theme`, placeholders included: (type, item name, value), sorted by type
/// and item.
pub fn items(registry: &Registry, theme: Entity) -> Vec<(String, String, ThemeValue)> {
    let name = |id: u32| registry.symbol_name(Symbol(id)).unwrap_or("").to_string();
    let mut out: Vec<_> = read_items(blob_bytes(registry, theme, ITEMS_BLOB))
        .into_iter()
        .map(|i| (name(i.ty), name(i.name), i.value()))
        .collect();
    out.sort_by(|a, b| (&a.0, &a.1).cmp(&(&b.0, &b.1)));
    out
}

/// The stored value of an item, placeholders included.
pub fn item(
    registry: &Registry,
    theme: Entity,
    dt: u8,
    name: &str,
    ty: &str,
) -> Option<ThemeValue> {
    let (ty, name) = (id(registry, ty)?, id(registry, name)?);
    find(blob_bytes(registry, theme, ITEMS_BLOB), ty, name, dt)
}

/// Whether `theme` answers item `name` of `ty` (Godot's `has_theme_item`): a stored value
/// that is not a placeholder, or for fonts and font sizes of a type that is not a variation,
/// the theme's default.
pub fn has_item(registry: &Registry, theme: Entity, dt: u8, name: &str, ty: &str) -> bool {
    match (id(registry, ty), id(registry, name)) {
        (Some(ty), Some(name)) => has_id(registry, theme, dt, name, ty),
        (ty, _) => {
            // An unknown item name holds nothing, but the defaults still answer.
            let variation = ty.is_some_and(|ty| variation_base(registry, theme, ty).is_some());
            let t = registry.get::<UiTheme>(theme);
            !variation && t.is_some_and(|t| default_answers(t, dt))
        }
    }
}

fn default_answers(t: &UiTheme, dt: u8) -> bool {
    match dt {
        DATA_FONT => t.default_font.is_some(),
        DATA_FONT_SIZE => t.default_font_size > 0,
        _ => false,
    }
}

pub(crate) fn has_id(registry: &Registry, theme: Entity, dt: u8, name: u32, ty: u32) -> bool {
    let Some(t) = registry.get::<UiTheme>(theme) else {
        return false;
    };
    let stored = find(blob_bytes(registry, theme, ITEMS_BLOB), ty, name, dt);
    stored.is_some_and(|v| v.is_set())
        || (default_answers(t, dt) && variation_base(registry, theme, ty).is_none())
}

/// The value `theme` gives item `name` of `ty` (Godot's `get_theme_item`): the stored value,
/// else the theme's default font or size, else the fallback (black, 0, the default theme's
/// font and size, its fallback icon and style box).
pub fn get_item(registry: &Registry, theme: Entity, dt: u8, name: &str, ty: &str) -> ThemeValue {
    match (id(registry, ty), id(registry, name)) {
        (Some(ty), Some(name)) => get_id(registry, theme, dt, name, ty),
        _ => with_defaults(registry, theme, ThemeValue::missing(dt)),
    }
}

pub(crate) fn get_id(registry: &Registry, theme: Entity, dt: u8, name: u32, ty: u32) -> ThemeValue {
    let stored = find(blob_bytes(registry, theme, ITEMS_BLOB), ty, name, dt);
    with_defaults(registry, theme, stored.unwrap_or(ThemeValue::missing(dt)))
}

/// Fills a placeholder from `theme`'s defaults, then from the fallbacks.
fn with_defaults(registry: &Registry, theme: Entity, v: ThemeValue) -> ThemeValue {
    if v.is_set() {
        return v;
    }
    let t = registry.get::<UiTheme>(theme).copied().unwrap_or_default();
    let base = default_theme(registry);
    let d = base.and_then(|d| registry.get::<UiTheme>(d).copied());
    let d = d.unwrap_or_default();
    let f = base.and_then(|d| registry.get::<UiThemeFallbacks>(d).copied());
    let f = f.unwrap_or_default();
    match v {
        ThemeValue::Font(_) => ThemeValue::Font(t.default_font.or(d.default_font)),
        ThemeValue::FontSize(_) => ThemeValue::FontSize(
            [t.default_font_size, d.default_font_size]
                .into_iter()
                .find(|&s| s > 0)
                .unwrap_or(FALLBACK_FONT_SIZE),
        ),
        ThemeValue::Icon(_) => ThemeValue::Icon(f.icon),
        ThemeValue::StyleBox(_) => ThemeValue::StyleBox(f.stylebox),
        v => v,
    }
}

/// The name of the default theme's singleton entity.
pub const DEFAULT_THEME: &str = "luna.ui.default_theme";

/// The default theme entity.
pub fn default_theme(registry: &Registry) -> Option<Entity> {
    let t = registry.find_singleton(DEFAULT_THEME);
    t.filter(|&t| registry.get::<UiTheme>(t).is_some())
}

/// Removes item `name` of `ty`.
pub fn clear_item(
    registry: &mut Registry,
    theme: Entity,
    dt: u8,
    name: &str,
    ty: &str,
) -> Result<(), String> {
    check_theme(registry, theme)?;
    let missing = || format!("theme has no item `{name}` of type `{ty}`");
    let (Some(ty_id), Some(name_id)) = (id(registry, ty), id(registry, name)) else {
        return Err(missing());
    };
    edit_items(registry, theme, ITEMS_BLOB, |items| {
        let at = items.iter().position(|i| i.key() == (ty_id, name_id, dt));
        items.remove(at.ok_or_else(missing)?);
        Ok(())
    })
}

/// Renames item `old` of `ty` to `new`; fails when `old` is missing or `new` exists.
pub fn rename_item(
    registry: &mut Registry,
    theme: Entity,
    dt: u8,
    old: &str,
    new: &str,
    ty: &str,
) -> Result<(), String> {
    check_theme(registry, theme)?;
    check_type(ty)?;
    check_item(new)?;
    let missing = || format!("theme has no item `{old}` of type `{ty}`");
    let (Some(ty_id), Some(old_id)) = (id(registry, ty), id(registry, old)) else {
        return Err(missing());
    };
    let new_id = registry.intern(new).0;
    edit_items(registry, theme, ITEMS_BLOB, |items| {
        if items.iter().any(|i| i.key() == (ty_id, new_id, dt)) {
            return Err(format!("theme already has item `{new}` of type `{ty}`"));
        }
        let i = items.iter_mut().find(|i| i.key() == (ty_id, old_id, dt));
        i.ok_or_else(missing)?.name = new_id;
        Ok(())
    })
}

/// Checks a type name for a theme. A type exists while it has items, so an empty type is
/// not stored.
pub fn add_type(registry: &mut Registry, theme: Entity, ty: &str) -> Result<(), String> {
    check_theme(registry, theme)?;
    check_type(ty)
}

/// As [`add_type`], for one data type.
pub fn add_item_type(
    registry: &mut Registry,
    theme: Entity,
    _dt: u8,
    ty: &str,
) -> Result<(), String> {
    add_type(registry, theme, ty)
}

/// Declares `variation` a variation of `base`, replacing an earlier base.
pub fn set_type_variation(
    registry: &mut Registry,
    theme: Entity,
    variation: &str,
    base: &str,
) -> Result<(), String> {
    check_theme(registry, theme)?;
    check_type(variation)?;
    check_type(base)?;
    if variation.is_empty() || base.is_empty() {
        return Err("a type variation and its base need names".to_string());
    }
    if crate::kinds::is_class(variation) {
        return Err(format!("`{variation}` is a widget class, not a variation"));
    }
    let (v, b) = (registry.intern(variation).0, registry.intern(base).0);
    let mut pairs = read_pairs(blob_bytes(registry, theme, VARIATIONS_BLOB));
    pairs.retain(|p| p.0 != v);
    pairs.push((v, b));
    pairs.sort();
    set_blob(registry, theme, VARIATIONS_BLOB, write_pairs(&pairs));
    Ok(())
}

/// Removes the variation `variation`.
pub fn clear_type_variation(
    registry: &mut Registry,
    theme: Entity,
    variation: &str,
) -> Result<(), String> {
    check_theme(registry, theme)?;
    let v = id(registry, variation);
    let mut pairs = read_pairs(blob_bytes(registry, theme, VARIATIONS_BLOB));
    let n = pairs.len();
    pairs.retain(|p| Some(p.0) != v);
    if pairs.len() == n {
        return Err(format!("`{variation}` is not a type variation"));
    }
    set_blob(registry, theme, VARIATIONS_BLOB, write_pairs(&pairs));
    Ok(())
}

/// The base of type variation `variation` in `theme`.
pub fn type_variation_base(registry: &Registry, theme: Entity, variation: &str) -> Option<String> {
    let b = variation_base(registry, theme, id(registry, variation)?)?;
    registry.symbol_name(Symbol(b)).map(str::to_string)
}

pub(crate) fn variation_base(registry: &Registry, theme: Entity, variation: u32) -> Option<u32> {
    let pairs = blob_bytes(registry, theme, VARIATIONS_BLOB)
        .as_chunks::<8>()
        .0;
    let word = |b: &[u8]| u32::from_le_bytes(b.try_into().unwrap());
    let pair = pairs.iter().find(|p| word(&p[..4]) == variation);
    pair.map(|p| word(&p[4..]))
}

/// Copies every item and variation of `from` into `into` (overwriting equal keys), and the
/// defaults `from` sets (Godot's `merge_with`).
pub fn merge(registry: &mut Registry, into: Entity, from: Entity) -> Result<(), String> {
    check_theme(registry, into)?;
    check_theme(registry, from)?;
    let theirs = read_items(blob_bytes(registry, from, ITEMS_BLOB));
    edit_items(registry, into, ITEMS_BLOB, |items| {
        for i in theirs {
            put(items, i);
        }
        Ok(())
    })?;
    let mut pairs = read_pairs(blob_bytes(registry, into, VARIATIONS_BLOB));
    for (v, b) in read_pairs(blob_bytes(registry, from, VARIATIONS_BLOB)) {
        pairs.retain(|p| p.0 != v);
        pairs.push((v, b));
    }
    pairs.sort();
    set_blob(registry, into, VARIATIONS_BLOB, write_pairs(&pairs));
    let f = *registry.get::<UiTheme>(from).unwrap();
    let t = registry.get_mut::<UiTheme>(into).unwrap();
    if f.default_font.is_some() {
        t.default_font = f.default_font;
    }
    if f.default_font_size > 0 {
        t.default_font_size = f.default_font_size;
    }
    if f.default_base_scale > 0.0 {
        t.default_base_scale = f.default_base_scale;
    }
    Ok(())
}

/// Removes every item and variation of `theme`.
pub fn clear(registry: &mut Registry, theme: Entity) -> Result<(), String> {
    check_theme(registry, theme)?;
    set_blob(registry, theme, ITEMS_BLOB, vec![]);
    set_blob(registry, theme, VARIATIONS_BLOB, vec![]);
    Ok(())
}

/// Gives node `e` its own item `name` (Godot's `add_theme_*_override`): it wins over every
/// theme when the node looks up its own type. A placeholder value removes it.
pub fn set_override(
    registry: &mut Registry,
    e: Entity,
    name: &str,
    value: ThemeValue,
) -> Result<(), String> {
    set_overrides(registry, e, [(name, value)])
}

/// Sets several of node `e`'s own items at once, each as [`set_override`] sets it.
pub fn set_overrides<'a>(
    registry: &mut Registry,
    e: Entity,
    values: impl IntoIterator<Item = (&'a str, ThemeValue)>,
) -> Result<(), String> {
    tree::node(registry, e)?;
    let mut named = vec![];
    for (name, value) in values {
        check_item(name)?;
        named.push((registry.intern(name).0, value));
    }
    edit_items(registry, e, OVERRIDES_BLOB, |items| {
        for (name, value) in named {
            let dt = value.data_type();
            items.retain(|i| i.key() != (0, name, dt));
            if value.is_set() {
                let value = value.to_bytes();
                items.push(Item {
                    ty: 0,
                    name,
                    dt,
                    value,
                });
            }
        }
        Ok(())
    })
}

/// Removes node `e`'s own item `name`.
pub fn clear_override(
    registry: &mut Registry,
    e: Entity,
    dt: u8,
    name: &str,
) -> Result<(), String> {
    tree::node(registry, e)?;
    let Some(name) = id(registry, name) else {
        return Ok(());
    };
    edit_items(registry, e, OVERRIDES_BLOB, |items| {
        items.retain(|i| i.key() != (0, name, dt));
        Ok(())
    })
}

/// Node `e`'s own item `name`.
pub(crate) fn override_of(registry: &Registry, e: Entity, dt: u8, name: u32) -> Option<ThemeValue> {
    let v = find(blob_bytes(registry, e, OVERRIDES_BLOB), 0, name, dt);
    v.filter(ThemeValue::is_set)
}
