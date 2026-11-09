use luna_ecs::{Entity, Symbol, World, component};

/// How many tags an entity holds inline, in [`Tags`].
pub const TAGS_MAX: usize = 15;

/// The blob holding the tags beyond [`TAGS_MAX`]: their symbols as sorted little-endian `u32`s.
/// An entity holds it only while its [`Tags`] are full.
pub const TAGS_BLOB: &str = "luna-logic::tags";

component! {
    /// An entity's tags: symbols with dotted names (`status.burning`), the first `count` of
    /// `ids`, sorted. Adding or removing a tag writes this component and never moves the entity
    /// between tables. With all `TAGS_MAX` places taken, more tags spill into the blob
    /// [`TAGS_BLOB`]; [`add_tag`], [`remove_tag`], [`has_tag`], [`tags_of`] and
    /// [`TagQuery::matches_entity`] see both, the methods of `Tags` only the inline ones.
    #[derive(Default)]
    pub struct Tags {
        pub count: u32,
        pub ids: [u32; TAGS_MAX],
    }
    flags: ROLLBACK
}

impl Tags {
    fn held(&self) -> &[u32] {
        &self.ids[..(self.count as usize).min(TAGS_MAX)]
    }

    pub fn iter(&self) -> impl Iterator<Item = Symbol> + '_ {
        self.held().iter().map(|&s| Symbol(s))
    }

    /// Holds exactly `tag` inline (no subtree matching; see [`TagQuery`]).
    pub fn has(&self, tag: Symbol) -> bool {
        self.held().binary_search(&tag.0).is_ok()
    }

    /// Adds `tag` inline; false if it is not there and all `TAGS_MAX` places are taken
    /// ([`add_tag`] spills instead).
    pub fn insert(&mut self, tag: Symbol) -> bool {
        let Err(at) = self.held().binary_search(&tag.0) else {
            return true;
        };
        let n = self.held().len();
        if n == TAGS_MAX {
            return false;
        }
        self.ids.copy_within(at..n, at + 1);
        self.ids[at] = tag.0;
        self.count = n as u32 + 1;
        true
    }

    /// Removes the inline `tag`; false if it was not there. Leaves spilled tags alone: use
    /// [`remove_tag`] on an entity that may hold some.
    pub fn remove(&mut self, tag: Symbol) -> bool {
        let Ok(at) = self.held().binary_search(&tag.0) else {
            return false;
        };
        let n = self.held().len();
        self.ids.copy_within(at + 1..n, at);
        self.ids[n - 1] = 0;
        self.count = n as u32 - 1;
        true
    }
}

/// A filter over [`Tags`]: all of, any of and none of a set of tags, each matching its whole
/// subtree (`status` matches `status.burning`). Terms are resolved against the symbols interned
/// when they are added, so build the query where it is used.
#[derive(Clone, Debug, Default)]
pub struct TagQuery {
    all: Vec<Vec<u32>>,
    any: Option<Vec<u32>>,
    none: Vec<u32>,
}

impl TagQuery {
    pub fn new() -> Self {
        Self::default()
    }

    /// Requires a tag in `tag`'s subtree.
    pub fn all(mut self, world: &World, tag: &str) -> Self {
        self.all.push(subtree(world, tag));
        self
    }

    /// Requires a tag in the subtree of at least one of the `any` terms.
    pub fn any(mut self, world: &World, tag: &str) -> Self {
        let any = self.any.get_or_insert_default();
        any.extend(subtree(world, tag));
        any.sort_unstable();
        self
    }

    /// Rejects every tag in `tag`'s subtree.
    pub fn none(mut self, world: &World, tag: &str) -> Self {
        self.none.extend(subtree(world, tag));
        self.none.sort_unstable();
        self
    }

    /// Whether the inline `tags` match: complete unless all `TAGS_MAX` places are taken, when
    /// more may have spilled (see [`TagQuery::matches_entity`]).
    pub fn matches(&self, tags: &Tags) -> bool {
        self.matches_ids(tags.held().iter().copied())
    }

    /// Whether `e`'s tags match, the spilled ones included.
    pub fn matches_entity(&self, world: &World, e: Entity) -> bool {
        self.matches_ids(held(world, e))
    }

    fn matches_ids(&self, tags: impl Iterator<Item = u32> + Clone) -> bool {
        let hit = |set: &[u32]| tags.clone().any(|t| set.binary_search(&t).is_ok());
        self.all.iter().all(|s| hit(s))
            && self.any.as_ref().is_none_or(|s| hit(s))
            && !hit(&self.none)
    }
}

/// Every tag `e` holds: the inline ones, then the spilled ones.
pub fn tags_of(world: &World, e: Entity) -> impl Iterator<Item = Symbol> + '_ {
    held(world, e).map(Symbol)
}

/// Whether `e` holds exactly `tag`, inline or spilled.
pub fn has_tag(world: &World, e: Entity, tag: Symbol) -> bool {
    held(world, e).any(|t| t == tag.0)
}

/// Adds `tag` to `e` (giving it [`Tags`] if it has none), spilling into [`TAGS_BLOB`] when the
/// inline places are taken. False if `e` is dead.
pub fn add_tag(world: &mut World, e: Entity, tag: Symbol) -> bool {
    match world.get_mut::<Tags>(e) {
        Some(t) => {
            if t.insert(tag) {
                return true;
            }
        }
        None => {
            let mut t = Tags::default();
            t.insert(tag);
            return world.insert(e, (t,));
        }
    }
    let mut more = spilled(world, e);
    if let Err(at) = more.binary_search(&tag.0) {
        more.insert(at, tag.0);
        set_spilled(world, e, &more);
    }
    true
}

/// Removes `tag` from `e`, inline or spilled; false if `e` did not hold it. A spilled tag moves
/// into a freed inline place.
pub fn remove_tag(world: &mut World, e: Entity, tag: Symbol) -> bool {
    let mut more = spilled(world, e);
    let Some(t) = world.get_mut::<Tags>(e) else {
        return false;
    };
    if t.remove(tag) {
        if more.is_empty() {
            return true;
        }
        t.insert(Symbol(more.remove(0)));
    } else {
        let Ok(at) = more.binary_search(&tag.0) else {
            return false;
        };
        more.remove(at);
    }
    set_spilled(world, e, &more);
    true
}

/// The tags of `e`, inline then spilled.
fn held(world: &World, e: Entity) -> impl Iterator<Item = u32> + Clone + '_ {
    let inline = world.get::<Tags>(e).map_or(&[][..], Tags::held);
    let blob = world.blob_id(TAGS_BLOB).and_then(|b| world.blob(e, b));
    let more = blob.unwrap_or_default().chunks_exact(4);
    inline
        .iter()
        .copied()
        .chain(more.map(|c| u32::from_le_bytes(c.try_into().expect("4 bytes"))))
}

fn spilled(world: &World, e: Entity) -> Vec<u32> {
    let inline = world.get::<Tags>(e).map_or(0, |t| t.held().len());
    held(world, e).skip(inline).collect()
}

fn set_spilled(world: &mut World, e: Entity, tags: &[u32]) {
    let blob = world.register_blob(TAGS_BLOB);
    if tags.is_empty() {
        world.remove_blob(e, blob);
    } else {
        let bytes: Vec<u8> = tags.iter().flat_map(|t| t.to_le_bytes()).collect();
        world.set_blob(e, blob, bytes);
    }
}

/// `name` and every symbol below it, sorted; empty if `name` is not interned.
fn subtree(world: &World, name: &str) -> Vec<u32> {
    let Some(root) = world.symbol(name) else {
        return Vec::new();
    };
    // A dotted name is interned after its parent, so the subtree starts at `root`.
    let below =
        |s: Symbol| std::iter::successors(Some(s), |&x| world.symbol_parent(x)).any(|x| x == root);
    world
        .symbols()
        .skip(root.0 as usize)
        .map(|(s, _)| s)
        .filter(|&s| below(s))
        .map(|s| s.0)
        .collect()
}
