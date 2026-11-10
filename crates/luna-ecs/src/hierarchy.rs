//! Parent and child links with ordered siblings, kept consistent by the Registry.

use crate::{ComponentId, EcsError, Entity, Registry, component};

component! {
    /// An entity's links in the hierarchy. Only [`Registry::attach`], [`Registry::detach`],
    /// [`Registry::move_before`] and despawning change them; queries cannot write them.
    pub struct Hierarchy {
        parent: Option<Entity>,
        first_child: Option<Entity>,
        last_child: Option<Entity>,
        next_sibling: Option<Entity>,
        prev_sibling: Option<Entity>,
    }
    flags: MANAGED
}

/// `Registry::new` registers `Hierarchy` first, so it has the smallest id and a table holds it iff
/// its sorted id list starts with it.
pub(crate) const HIERARCHY: ComponentId = ComponentId(0);

component! {
    /// Marks an entity of a prefab: queries skip it unless they name `Prefab`.
    pub struct Prefab {}
}

component! {
    /// Marks a switched-off entity: queries skip it unless they name `Disabled`.
    pub struct Disabled {}
}

/// Registered by `Registry::new` right after `Hierarchy`.
pub(crate) const PREFAB: ComponentId = ComponentId(1);
pub(crate) const DISABLED: ComponentId = ComponentId(2);

const UNLINKED: Hierarchy = Hierarchy {
    parent: None,
    first_child: None,
    last_child: None,
    next_sibling: None,
    prev_sibling: None,
};

impl Registry {
    fn links(&self, e: Entity) -> Hierarchy {
        match self.get_raw(e, HIERARCHY) {
            // SAFETY: the column holds `Hierarchy` values, aligned.
            Some(p) => unsafe { *(p as *const Hierarchy) },
            None => UNLINKED,
        }
    }

    /// The links of `e`, which must hold `Hierarchy`; marks them written.
    fn links_mut(&mut self, e: Entity) -> &mut Hierarchy {
        let p = self
            .get_raw_mut(e, HIERARCHY)
            .expect("a linked entity holds Hierarchy");
        // SAFETY: the column holds `Hierarchy` values and `&mut self` is exclusive.
        unsafe { &mut *(p as *mut Hierarchy) }
    }

    pub fn parent(&self, e: Entity) -> Option<Entity> {
        self.links(e).parent
    }

    /// The children of `e` in sibling order.
    pub fn children(&self, e: Entity) -> impl Iterator<Item = Entity> + '_ {
        std::iter::successors(self.links(e).first_child, |&c| self.links(c).next_sibling)
    }

    /// The parent of `e`, its parent, and so on up to the root.
    pub fn ancestors(&self, e: Entity) -> impl Iterator<Item = Entity> + '_ {
        std::iter::successors(self.parent(e), |&p| self.parent(p))
    }

    /// The subtree below `e` (without `e`) in pre-order: each entity before its children,
    /// children in sibling order.
    pub fn descendants(&self, root: Entity) -> impl Iterator<Item = Entity> + '_ {
        let mut next = self.links(root).first_child;
        std::iter::from_fn(move || {
            let x = next?;
            next = self.links(x).first_child.or_else(|| {
                let mut y = x;
                loop {
                    let l = self.links(y);
                    if l.next_sibling.is_some() {
                        return l.next_sibling;
                    }
                    y = l.parent.filter(|&p| p != root)?;
                }
            });
            Some(x)
        })
    }

    fn live(&self, e: Entity) -> Result<(), EcsError> {
        if self.contains(e) {
            Ok(())
        } else {
            Err(EcsError::DeadEntity(e))
        }
    }

    /// Spawns one entity from `parts` under each of `parents`, attached last, as
    /// [`Registry::spawn_raw`] then [`Registry::attach`] would, but straight into its table.
    pub fn spawn_raw_under(
        &mut self,
        parts: &[(ComponentId, &[u8])],
        parents: &[Entity],
    ) -> Result<Vec<Entity>, EcsError> {
        self.check_raw(parts)?;
        self.refuse_managed(parts)?;
        for &p in parents {
            self.live(p)?;
        }
        let unlinked = UNLINKED;
        let ids: Vec<_> = (parts.iter().map(|p| p.0)).chain([HIERARCHY]).collect();
        let ptrs: Vec<_> = (parts.iter().map(|p| p.1.as_ptr()))
            .chain([(&unlinked as *const Hierarchy).cast()])
            .collect();
        Ok(self.one_tick(|w| {
            (parents.iter())
                .map(|&parent| {
                    if !w.has(parent, HIERARCHY) {
                        w.insert(parent, (UNLINKED,));
                    }
                    let child = w.spawn_empty();
                    // SAFETY: sizes checked above; `Hierarchy`'s bytes come from a value.
                    unsafe { w.insert_ptrs(child, &ids, &ptrs) };
                    let prev = w.links(parent).last_child;
                    match prev {
                        Some(p) => w.links_mut(p).next_sibling = Some(child),
                        None => w.links_mut(parent).first_child = Some(child),
                    }
                    w.links_mut(parent).last_child = Some(child);
                    let n = w.links_mut(child);
                    n.parent = Some(parent);
                    n.prev_sibling = prev;
                    child
                })
                .collect()
        }))
    }

    /// Makes `child` a child of `parent`, in front of `before` (another child of `parent`) or
    /// last. An entity that has a parent moves with its subtree.
    pub fn attach(
        &mut self,
        child: Entity,
        parent: Entity,
        before: Option<Entity>,
    ) -> Result<(), EcsError> {
        self.live(child)?;
        self.live(parent)?;
        if parent == child || self.ancestors(parent).any(|a| a == child) {
            return Err(EcsError::InvalidLink(format!(
                "cannot attach entity {} under itself or its descendant {}",
                child.to_bits(),
                parent.to_bits()
            )));
        }
        if let Some(b) = before
            && (b == child || self.parent(b) != Some(parent))
        {
            return Err(EcsError::InvalidLink(format!(
                "`before` {} is not another child of {}",
                b.to_bits(),
                parent.to_bits()
            )));
        }
        self.one_tick(|w| {
            for e in [child, parent] {
                if !w.has(e, HIERARCHY) {
                    w.insert(e, (UNLINKED,));
                }
            }
            w.unlink(child);
            let prev = match before {
                Some(b) => w.links(b).prev_sibling,
                None => w.links(parent).last_child,
            };
            match prev {
                Some(p) => w.links_mut(p).next_sibling = Some(child),
                None => w.links_mut(parent).first_child = Some(child),
            }
            match before {
                Some(b) => w.links_mut(b).prev_sibling = Some(child),
                None => w.links_mut(parent).last_child = Some(child),
            }
            let n = w.links_mut(child);
            n.parent = Some(parent);
            n.prev_sibling = prev;
            n.next_sibling = before;
        });
        Ok(())
    }

    /// Takes `e`, with its subtree, out of its parent's children. Does nothing to an entity
    /// without a parent.
    pub fn detach(&mut self, e: Entity) -> Result<(), EcsError> {
        self.live(e)?;
        self.one_tick(|w| w.unlink(e));
        Ok(())
    }

    /// Moves `e` in front of `before`, under `before`'s parent.
    pub fn move_before(&mut self, e: Entity, before: Entity) -> Result<(), EcsError> {
        self.live(before)?;
        let parent = self.parent(before).ok_or_else(|| {
            EcsError::InvalidLink(format!("`before` {} has no parent", before.to_bits()))
        })?;
        self.attach(e, parent, Some(before))
    }

    fn unlink(&mut self, e: Entity) {
        let n = self.links(e);
        let Some(parent) = n.parent else { return };
        match n.prev_sibling {
            Some(p) => self.links_mut(p).next_sibling = n.next_sibling,
            None => self.links_mut(parent).first_child = n.next_sibling,
        }
        match n.next_sibling {
            Some(x) => self.links_mut(x).prev_sibling = n.prev_sibling,
            None => self.links_mut(parent).last_child = n.prev_sibling,
        }
        let n = self.links_mut(e);
        n.parent = None;
        n.prev_sibling = None;
        n.next_sibling = None;
    }

    /// Despawns `e` and its subtree in pre-order, after taking `e` out of its parent.
    pub(crate) fn despawn_tree(&mut self, e: Entity) {
        self.one_tick(|w| {
            w.unlink(e);
            let subtree: Vec<Entity> = w.descendants(e).collect();
            w.despawn_one(e);
            for x in subtree {
                w.despawn_one(x);
            }
        });
    }
}
