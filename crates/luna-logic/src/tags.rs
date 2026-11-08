use luna_ecs::{Symbol, World, component};

/// How many tags an entity holds.
pub const TAGS_MAX: usize = 15;

component! {
    /// An entity's tags: symbols with dotted names (`status.burning`), the first `count` of
    /// `ids`, sorted. Adding or removing a tag writes this component and never moves the entity
    /// between tables.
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

    /// Holds exactly `tag` (no subtree matching; see [`TagQuery`]).
    pub fn has(&self, tag: Symbol) -> bool {
        self.held().binary_search(&tag.0).is_ok()
    }

    /// Adds `tag`; false if it is not there and all `TAGS_MAX` places are taken.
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

    /// Removes `tag`; false if it was not there.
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

    pub fn matches(&self, tags: &Tags) -> bool {
        let hit = |set: &[u32]| tags.held().iter().any(|t| set.binary_search(t).is_ok());
        self.all.iter().all(|s| hit(s))
            && self.any.as_ref().is_none_or(|s| hit(s))
            && !hit(&self.none)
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
