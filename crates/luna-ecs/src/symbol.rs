use std::collections::HashMap;

use crate::{Entity, Registry};

/// An interned name in one Registry's symbol table.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Symbol(pub u32);

impl Symbol {
    pub(crate) const PROVISIONAL: u32 = 1 << 31;
}

/// The bytes a Registry keeps for one name of its symbol table or of its blobs: the name twice
/// (in id order and by name) and its entries.
pub fn name_size(name: &str) -> usize {
    2 * name.len() + NAME_ENTRY
}

/// What a name's entries take beside its bytes: its two strings, its parent and its slot in
/// the table by name.
const NAME_ENTRY: usize = 96;

/// Interned names in first-interned order, with each dotted name's parent.
#[derive(Default)]
pub(crate) struct Symbols {
    pub(crate) names: Vec<String>,
    parents: Vec<Option<Symbol>>,
    by_name: HashMap<String, Symbol>,
    /// Singleton entities by name, in first-created order.
    pub(crate) singletons: Vec<(Symbol, Entity)>,
}

impl Registry {
    /// The symbol of `name`, interning it (and first its dotted parents: `a` before `a.b`) if it
    /// is new. Ids follow first-interned order, so the same sequence of calls gives the same ids.
    pub fn intern(&mut self, name: &str) -> Symbol {
        if let Some(&s) = self.symbols.by_name.get(name) {
            return s;
        }
        let parent = name.rsplit_once('.').map(|(p, _)| self.intern(p));
        let t = &mut self.symbols;
        assert!(
            t.names.len() < Symbol::PROVISIONAL as usize,
            "symbol table is full"
        );
        let s = Symbol(t.names.len() as u32);
        t.names.push(name.to_string());
        t.parents.push(parent);
        t.by_name.insert(name.to_string(), s);
        s
    }

    /// The bytes interning `name` would add: the [`name_size`] of it and of each of its dotted
    /// parents not interned yet.
    pub fn intern_size(&self, name: &str) -> usize {
        let mut size = 0;
        let mut name = Some(name);
        while let Some(n) = name.filter(|n| !self.symbols.by_name.contains_key(*n)) {
            size += name_size(n);
            name = n.rsplit_once('.').map(|(p, _)| p);
        }
        size
    }

    /// The bytes the Registry keeps for the names of its symbols and blobs, by [`name_size`].
    pub fn names_size(&self) -> usize {
        let symbols = self.symbols.names.iter().map(|n| name_size(n));
        symbols
            .chain(self.blob_names.iter().map(|n| name_size(n)))
            .sum()
    }

    /// The symbol of `name` if it is interned.
    pub fn symbol(&self, name: &str) -> Option<Symbol> {
        self.symbols.by_name.get(name).copied()
    }

    pub fn symbol_name(&self, s: Symbol) -> Option<&str> {
        self.symbols.names.get(s.0 as usize).map(String::as_str)
    }

    /// The symbol of the name before the last `.` (`status` for `status.burning`).
    pub fn symbol_parent(&self, s: Symbol) -> Option<Symbol> {
        self.symbols.parents.get(s.0 as usize).copied().flatten()
    }

    /// Every symbol with its name, in id order.
    pub fn symbols(&self) -> impl Iterator<Item = (Symbol, &str)> {
        self.symbols
            .names
            .iter()
            .enumerate()
            .map(|(i, n)| (Symbol(i as u32), n.as_str()))
    }

    /// The singleton entity named `name`, spawned (empty) if there is none or it was despawned.
    pub fn singleton(&mut self, name: &str) -> Entity {
        if let Some(e) = self.find_singleton(name) {
            return e;
        }
        let s = self.intern(name);
        let e = self.spawn_empty();
        let list = &mut self.symbols.singletons;
        match list.iter_mut().find(|(n, _)| *n == s) {
            Some(slot) => slot.1 = e,
            None => list.push((s, e)),
        }
        e
    }

    /// The live singleton entity named `name`.
    pub fn find_singleton(&self, name: &str) -> Option<Entity> {
        let s = self.symbol(name)?;
        let &(_, e) = self.symbols.singletons.iter().find(|(n, _)| *n == s)?;
        self.contains(e).then_some(e)
    }

    /// Every live singleton with its name, in first-created order.
    pub fn singletons(&self) -> impl Iterator<Item = (&str, Entity)> {
        self.symbols
            .singletons
            .iter()
            .filter(|(_, e)| self.contains(*e))
            .map(|&(s, e)| (self.symbols.names[s.0 as usize].as_str(), e))
    }
}
