use std::collections::HashMap;

use crate::{Entity, Registry};

/// An interned name in one Registry's symbol table.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Symbol(pub u32);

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
        let s = Symbol(t.names.len() as u32);
        t.names.push(name.to_string());
        t.parents.push(parent);
        t.by_name.insert(name.to_string(), s);
        s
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
