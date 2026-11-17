//! Inline caches and feedback: what each feedback slot of a function's code remembers.
//!
//! A property site remembers up to four shapes with where the property is for each: an own
//! slot, a slot or an accessor of a prototype, or nowhere on the chain; a fifth shape makes
//! it megamorphic, and it then looks in the runtime's table of shapes and keys to own slots.
//! A handler through prototypes holds while no prototype it read through changed: those
//! objects are watched, and a change of a watched object's shape starts a new prototype
//! epoch, which every such handler checks. Shapes are told apart by their identities, which
//! are never reused, so a cache holds no reference into the heap.
//!
//! A hit gives what the lookup gives and charges what it charges: the fuel of each prototype
//! stepped to, so a program uses the same fuel with or without caches.

#![forbid(unsafe_code)]

use std::cell::{Cell, RefCell};
use std::ops::Sub;

use crate::atom::{Atom, Name};
use crate::bytecode::{Code, SlotKind};
use crate::heap::Value;
use crate::object::{Class, Completion, Descriptor, Flags, JsObject, Object};
use crate::runtime::{Exception, Runtime};

/// The hits and misses of one kind of site.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct Counts {
    pub hits: u64,
    pub misses: u64,
}

/// The property sites' counts, and how many of their lookups a megamorphic site made.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct PropertyCounts {
    pub hits: u64,
    pub misses: u64,
    pub megamorphic: u64,
}

/// What a runtime's sites did: hits and misses of property, global and call sites.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct IcStats {
    pub property: PropertyCounts,
    pub global: Counts,
    pub call: Counts,
}

impl Sub for IcStats {
    type Output = IcStats;

    fn sub(self, before: IcStats) -> IcStats {
        let counts = |now: Counts, then: Counts| Counts {
            hits: now.hits - then.hits,
            misses: now.misses - then.misses,
        };
        IcStats {
            property: PropertyCounts {
                hits: self.property.hits - before.property.hits,
                misses: self.property.misses - before.property.misses,
                megamorphic: self.property.megamorphic - before.property.megamorphic,
            },
            global: counts(self.global, before.global),
            call: counts(self.call, before.call),
        }
    }
}

/// Where a property site's handler finds the property, for objects of one shape.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Handler {
    /// A data property in the receiver's slot.
    Own,
    /// A data property in the slot of the prototype `depth` steps up.
    Proto,
    /// An accessor in the slot of the object `depth` steps up, the receiver at 0.
    Accessor,
    /// Nowhere: the chain ends `depth` steps up.
    Absent,
    /// Nowhere, on an extensible ordinary receiver: a write adds the property.
    Add,
}

/// A shape and its handler.
#[derive(Clone, Copy, Debug)]
struct Entry {
    shape: u64,
    /// The prototype epoch the handler holds in, when it reads through prototypes.
    epoch: u64,
    /// The key, at a site whose key is a value.
    atom: Atom,
    slot: u32,
    depth: u32,
    handler: Handler,
}

const EMPTY: Entry = Entry {
    shape: 0,
    epoch: 0,
    atom: Atom::EMPTY,
    slot: 0,
    depth: 0,
    handler: Handler::Absent,
};

/// The shapes a property site remembers.
const WAYS: usize = 4;

/// A property read, write or `in`: its entries, and how many are used, or `MEGAMORPHIC`.
struct PropertySite {
    entries: [Cell<Entry>; WAYS],
    used: Cell<u8>,
}

const MEGAMORPHIC: u8 = WAYS as u8 + 1;

/// A global load or store: the realm's lexical binding, or the global object's slot.
#[derive(Clone, Copy, Default)]
enum Global {
    #[default]
    None,
    /// The lexical binding at `index` of the realm `realm`.
    Lexical { realm: u64, index: u32 },
    /// The data property in `slot` of the global object of the shape `shape`, while the
    /// realm has `lexicals` lexical bindings: one declared since may hide it.
    Property {
        shape: u64,
        slot: u32,
        lexicals: u32,
    },
}

/// The kinds of operands an operator site saw.
pub(crate) mod operand {
    pub const INT32: u8 = 1;
    pub const DOUBLE: u8 = 2;
    pub const STRING: u8 = 4;
    pub const OTHER: u8 = 8;
}

/// A function's feedback: a site for each feedback slot of its code.
#[derive(Default)]
pub struct Feedback {
    /// Each slot's position among the sites of its kind.
    index: Box<[u32]>,
    properties: Box<[PropertySite]>,
    globals: Box<[Cell<Global>]>,
    /// The bits of the value each call site called last.
    calls: Box<[Cell<u64>]>,
    /// The operand kinds each operator site saw.
    operators: Box<[Cell<u8>]>,
}

impl Feedback {
    /// The sites of the slots `kinds`, empty.
    pub fn new(kinds: &[SlotKind]) -> Feedback {
        let (mut properties, mut globals, mut calls, mut operators) = (0, 0, 0, 0);
        let index = kinds
            .iter()
            .map(|kind| {
                let counter = match kind {
                    SlotKind::Property => &mut properties,
                    SlotKind::Global => &mut globals,
                    SlotKind::Call => &mut calls,
                    SlotKind::Operator | SlotKind::InstanceOf => &mut operators,
                };
                *counter += 1;
                *counter - 1
            })
            .collect();
        Feedback {
            index,
            properties: (0..properties)
                .map(|_| PropertySite {
                    entries: [const { Cell::new(EMPTY) }; WAYS],
                    used: Cell::new(0),
                })
                .collect(),
            globals: (0..globals).map(|_| Cell::new(Global::None)).collect(),
            calls: (0..calls).map(|_| Cell::new(0)).collect(),
            operators: (0..operators).map(|_| Cell::new(0)).collect(),
        }
    }

    /// The bytes the feedback is counted as: what its sites take in the 64-bit layout.
    pub fn size(&self) -> u64 {
        let property = (WAYS * size_of::<Entry>() + 8) as u64;
        4 * self.index.len() as u64
            + property * self.properties.len() as u64
            + size_of::<Cell<Global>>() as u64 * self.globals.len() as u64
            + 8 * self.calls.len() as u64
            + self.operators.len() as u64
    }

    fn property(&self, slot: u32) -> &PropertySite {
        &self.properties[self.index[slot as usize] as usize]
    }

    fn global(&self, slot: u32) -> &Cell<Global> {
        &self.globals[self.index[slot as usize] as usize]
    }

    /// The operand kinds the operator site `slot` saw.
    #[allow(dead_code, reason = "what a later tier reads")]
    pub fn operands(&self, slot: u32) -> u8 {
        self.operators[self.index[slot as usize] as usize].get()
    }
}

/// The runtime's entries for megamorphic sites, found by shape and key.
const TABLE: usize = 1024;

/// The bytes of the megamorphic table, accounted from the runtime's start whether or not a
/// site uses it, so that the accounted size does not depend on what is cached.
pub(crate) const TABLE_BYTES: u64 = (TABLE * size_of::<(u64, Atom, u32)>()) as u64;

/// A runtime's caches: whether they are on, the prototype epoch, the megamorphic table and
/// the counts.
pub(crate) struct Caches {
    pub(crate) on: bool,
    /// Whether the interpreter takes its fast paths.
    pub(crate) fast: bool,
    /// Changes when the shape of an object a handler reads through changes.
    epoch: u64,
    /// For megamorphic sites: a shape and a key, and the receiver's slot of that key.
    table: RefCell<Vec<(u64, Atom, u32)>>,
    /// The table's bytes, held for the runtime's life.
    pub(crate) room: Option<crate::heap::Ref<crate::runtime::Room>>,
    pub(crate) stats: Cell<IcStats>,
}

thread_local! {
    /// Whether runtimes made on this thread start with their caches off.
    static OFF: Cell<bool> = const { Cell::new(false) };
    /// Whether runtimes made on this thread start with the interpreter's fast paths off.
    static SLOW: Cell<bool> = const { Cell::new(false) };
}

impl Caches {
    /// Counts a hit or a miss.
    #[inline(always)]
    fn count(&self, f: impl FnOnce(&mut IcStats)) {
        let mut stats = self.stats.get();
        f(&mut stats);
        self.stats.set(stats);
    }

    pub(crate) fn new() -> Caches {
        Caches {
            on: !OFF.with(Cell::get),
            fast: !SLOW.with(Cell::get),
            epoch: 0,
            table: RefCell::new(Vec::new()),
            room: None,
            stats: Cell::new(IcStats::default()),
        }
    }
}

/// Runs `f` with the caches of every runtime it makes off: each site takes the lookup it
/// would take the first time.
pub fn without_caches<R>(f: impl FnOnce() -> R) -> R {
    let was = OFF.with(|off| off.replace(true));
    let result = f();
    OFF.with(|off| off.set(was));
    result
}

/// Runs `f` with the interpreter's fast paths off in every runtime it makes: each
/// instruction takes the general path.
pub fn without_fast_paths<R>(f: impl FnOnce() -> R) -> R {
    let was = SLOW.with(|slow| slow.replace(true));
    let result = f();
    SLOW.with(|slow| slow.set(was));
    result
}

/// Whether a lookup of a key that is not an index on an object of this class is the
/// ordinary one, over the shape.
fn ordinary(class: &Class) -> bool {
    !matches!(
        class,
        Class::Proxy(_) | Class::TypedArray(_) | Class::ModuleNamespace(_)
    )
}

/// What a site does with the property it finds.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Access {
    Get,
    Set,
    Has,
}

impl Runtime {
    /// The object `value` is when its lookups are the ordinary ones, with its shape's
    /// identity.
    fn receiver(&self, value: &Value) -> Option<u64> {
        let object = self.heap.payload::<JsObject>(value)?;
        ordinary(object.class()).then(|| self.heap.get(object.shape()).id())
    }

    /// The object `depth` prototypes above `object`.
    fn above(&self, object: &Value, depth: u32) -> Value {
        let mut current = object.clone();
        for _ in 0..depth {
            let payload = self.heap.payload::<JsObject>(&current);
            let shape = payload.expect("a prototype of a cached chain").shape();
            current = self.heap.get(shape).proto().clone();
        }
        current
    }

    /// The getter and the setter of the accessor in `slot` of `holder`.
    fn accessor_of(&self, holder: &Value, slot: u32) -> (Value, Value) {
        let object = self.heap.payload::<JsObject>(holder).expect("the holder");
        let cell = &object.slots()[slot as usize];
        let accessor = self.heap.payload::<crate::object::Accessor>(cell);
        let accessor = accessor.expect("an accessor property's slot holds its functions");
        (accessor.get.clone(), accessor.set.clone())
    }

    /// Notes that the shape of `object` changed: a handler reading through it no longer
    /// holds.
    pub(crate) fn reshaped(&mut self, object: &Object) {
        if self.heap.get(object).watched {
            self.ic.epoch += 1;
        }
    }

    /// Where the lookup of `atom` on `object` finds it, as a handler for objects of its
    /// shape; `None` when the lookup is not one a cache can take.
    fn locate(&mut self, object: &Value, atom: Atom, access: Access) -> Option<Entry> {
        if atom.index().is_some() {
            return None;
        }
        let mut current = object.clone();
        let mut depth = 0;
        let shape = self.receiver(object)?;
        loop {
            let payload = self.heap.payload::<JsObject>(&current)?;
            if !ordinary(payload.class()) {
                return None;
            }
            let found = self.heap.get(payload.shape()).find(atom);
            let proto = self.heap.get(payload.shape()).proto().clone();
            let handler = match found {
                Some((_, flags)) if flags.has(Flags::VARREF) => return None,
                Some((_, flags)) if flags.has(Flags::ACCESSOR) => Handler::Accessor,
                Some((_, flags)) if access == Access::Set => {
                    // Only an own writable data property is written in place; an array's
                    // length takes its elements with it.
                    if depth != 0 || !flags.has(Flags::WRITABLE) || atom == Atom::LENGTH {
                        return None;
                    }
                    Handler::Own
                }
                Some(_) if depth == 0 => Handler::Own,
                Some(_) => Handler::Proto,
                None if proto.is_null() && access == Access::Set => {
                    let receiver = self.heap.payload::<JsObject>(object)?;
                    if !matches!(receiver.class(), Class::Ordinary) || !receiver.extensible() {
                        return None;
                    }
                    Handler::Add
                }
                None if proto.is_null() => Handler::Absent,
                None => {
                    depth += 1;
                    // A long chain is walked each time anyway.
                    if depth > 64 {
                        return None;
                    }
                    let next = proto.to_ref::<JsObject>()?;
                    self.heap.get_mut(&next).watched = true;
                    current = proto;
                    continue;
                }
            };
            let slot = found.map_or(0, |(slot, _)| slot);
            return Some(Entry {
                shape,
                epoch: self.ic.epoch,
                atom,
                slot,
                depth,
                handler,
            });
        }
    }

    /// The handler of `site` for an object of the shape `shape` and the key `atom`.
    fn lookup(&self, site: &PropertySite, shape: u64, atom: Atom) -> Option<Entry> {
        let used = site.used.get();
        if used == MEGAMORPHIC {
            self.ic.count(|stats| stats.property.megamorphic += 1);
            let table = self.ic.table.borrow();
            let found = table.get(table_index(shape, atom));
            return found
                .filter(|(at, key, _)| *at == shape && *key == atom)
                .map(|(_, _, slot)| Entry {
                    shape,
                    slot: *slot,
                    handler: Handler::Own,
                    ..EMPTY
                });
        }
        let entries = &site.entries[..used as usize];
        let entry = entries
            .iter()
            .map(Cell::get)
            .find(|entry| entry.shape == shape && entry.atom == atom)?;
        let through = !matches!(entry.handler, Handler::Own)
            && !(entry.handler == Handler::Accessor && entry.depth == 0);
        (!through || entry.epoch == self.ic.epoch).then_some(entry)
    }

    /// Remembers `entry` at `site`, or the site goes megamorphic.
    fn remember(&mut self, site: &PropertySite, entry: Entry) {
        let used = site.used.get();
        if used == MEGAMORPHIC {
            if entry.handler == Handler::Own {
                let mut table = self.ic.table.borrow_mut();
                if table.is_empty() {
                    table.resize(TABLE, (0, Atom::EMPTY, 0));
                }
                table[table_index(entry.shape, entry.atom)] = (entry.shape, entry.atom, entry.slot);
            }
            return;
        }
        // An entry of the shape whose handler no longer holds is replaced.
        let entries = &site.entries[..used as usize];
        if let Some(stale) = entries.iter().find(|old| {
            let old = old.get();
            old.shape == entry.shape && old.atom == entry.atom
        }) {
            stale.set(entry);
        } else if (used as usize) < WAYS {
            site.entries[used as usize].set(entry);
            site.used.set(used + 1);
        } else {
            site.used.set(MEGAMORPHIC);
            self.remember(site, entry);
        }
    }

    /// The data property the named site `slot` of `code`, whose key is the name `name`, reads
    /// from the value at `base` on the value stack, when a handler of the site holds and a
    /// charge is all its lookup costs; `None` sends the read to [`Runtime::get_cached`].
    #[inline]
    pub(crate) fn get_quick(
        &mut self,
        code: &Code,
        slot: u32,
        name: u32,
        base: usize,
    ) -> Option<Value> {
        let (depth, index) = self.quick_entry(code, slot, name, &self.stack[base], Access::Get)?;
        if depth != 0 && !self.charge_quick(u64::from(depth)) {
            return None;
        }
        self.ic.count(|stats| stats.property.hits += 1);
        let holder = self.holder(&self.stack[base], depth)?;
        Some(self.heap.payload::<JsObject>(holder)?.slots()[index as usize].clone())
    }

    /// Writes the value at `value` on the value stack to the property the named site `slot`
    /// of `code` writes on the object at `base`, when the site's handler for its shape is an
    /// own writable data property. Whether it did; when not, [`Runtime::set_cached`] writes.
    #[inline]
    pub(crate) fn set_quick(&mut self, code: &Code, slot: u32, base: usize, value: usize) -> bool {
        let Some((_, index)) = self.quick_entry(code, slot, 0, &self.stack[base], Access::Set)
        else {
            return false;
        };
        self.ic.count(|stats| stats.property.hits += 1);
        let value = self.stack[value].clone();
        match self.heap.payload_mut::<JsObject>(&self.stack[base]) {
            Some(object) => object.slots_mut()[index as usize] = value,
            None => unreachable!("the site found an object"),
        }
        true
    }

    /// The depth and the slot of the data property the named site `slot` of `code` finds on
    /// `base`: its entry for the shape of `base`, compared by shape alone, as every entry of
    /// the site is of its one key. A write takes only an own property, and no megamorphic
    /// entry.
    #[inline(always)]
    fn quick_entry(
        &self,
        code: &Code,
        slot: u32,
        name: u32,
        base: &Value,
        access: Access,
    ) -> Option<(u32, u32)> {
        if !self.ic.on {
            return None;
        }
        let object = self.heap.payload::<JsObject>(base)?;
        if !ordinary(object.class()) {
            return None;
        }
        let shape = self.heap.get(object.shape()).id();
        let site = code.ic.property(slot);
        let entry = match site.used.get() {
            MEGAMORPHIC if access == Access::Get => {
                self.lookup(site, shape, code.name(name).atom())?
            }
            MEGAMORPHIC => return None,
            used => site.entries[..used as usize]
                .iter()
                .map(Cell::get)
                .find(|entry| entry.shape == shape)?,
        };
        match entry.handler {
            Handler::Own => Some((0, entry.slot)),
            Handler::Proto if access == Access::Get && entry.epoch == self.ic.epoch => {
                Some((entry.depth, entry.slot))
            }
            _ => None,
        }
    }

    /// The object `depth` prototypes above `object`.
    #[inline(always)]
    fn holder<'a>(&'a self, object: &'a Value, depth: u32) -> Option<&'a Value> {
        let mut current = object;
        for _ in 0..depth {
            let payload = self.heap.payload::<JsObject>(current)?;
            current = self.heap.get(payload.shape()).proto();
        }
        Some(current)
    }

    /// Assigns the value at `value` on the value stack to the global binding the site `slot`
    /// of `code` stores to, when its entry holds. Whether it did.
    #[inline]
    pub(crate) fn set_global_quick(&mut self, code: &Code, slot: u32, value: usize) -> bool {
        if !self.ic.on {
            return false;
        }
        let Some(place) = self.global_place(code.ic.global(slot).get()) else {
            return false;
        };
        self.ic.count(|stats| stats.global.hits += 1);
        let value = self.stack[value].clone();
        match place {
            Place::Cell(cell) => self.store_cell(&cell, value),
            Place::Slot(global, slot) => {
                self.heap.get_mut(&global).slots_mut()[slot as usize] = value
            }
        }
        true
    }

    /// The value of the global binding the site `slot` of `code` loads, when its entry holds.
    #[inline]
    pub(crate) fn global_quick(&mut self, code: &Code, slot: u32) -> Option<Value> {
        if !self.ic.on {
            return None;
        }
        let value = self.global_hit(code.ic.global(slot).get())?;
        self.ic.count(|stats| stats.global.hits += 1);
        Some(value)
    }

    /// The property `atom` of `base`, read at the site `slot` of `code`.
    pub(crate) fn get_cached(
        &mut self,
        code: &Code,
        slot: u32,
        base: &Value,
        atom: Atom,
    ) -> Completion {
        let shape = match self.ic.on {
            true => self.receiver(base),
            false => None,
        };
        let Some(shape) = shape else {
            self.ic.count(|stats| stats.property.misses += 1);
            return self.get_v(base, atom);
        };
        let site = code.ic.property(slot);
        if let Some(entry) = self.lookup(site, shape, atom) {
            self.ic.count(|stats| stats.property.hits += 1);
            if entry.depth != 0 {
                self.charge(entry.depth as u64)?;
            }
            return match entry.handler {
                Handler::Own | Handler::Proto => {
                    let holder = self.above(base, entry.depth);
                    let object = self.heap.payload::<JsObject>(&holder);
                    Ok(object.expect("the holder").slots()[entry.slot as usize].clone())
                }
                Handler::Accessor => {
                    let holder = self.above(base, entry.depth);
                    let (get, _) = self.accessor_of(&holder, entry.slot);
                    match get.is_undefined() {
                        true => Ok(get),
                        false => self.call(&get, base, &[]),
                    }
                }
                Handler::Absent | Handler::Add => Ok(Value::UNDEFINED),
            };
        }
        self.ic.count(|stats| stats.property.misses += 1);
        let value = self.get_v(base, atom)?;
        if let Some(entry) = self.locate(base, atom, Access::Get) {
            self.remember(site, entry);
        }
        Ok(value)
    }

    /// Assigns the property `key` of `base` at the site `slot` of `code`.
    pub(crate) fn set_cached(
        &mut self,
        code: &Code,
        slot: u32,
        base: &Value,
        key: &Name,
        value: Value,
    ) -> Result<(), Exception> {
        let shape = match self.ic.on {
            true => self.receiver(base),
            false => None,
        };
        let Some(shape) = shape else {
            self.ic.count(|stats| stats.property.misses += 1);
            return self.set_v(base, key, value, code.strict);
        };
        let site = code.ic.property(slot);
        let atom = key.atom();
        // The megamorphic table holds the slots read sites found, writable or not: a write
        // site past its four shapes takes the general path.
        let entry = match site.used.get() {
            MEGAMORPHIC => None,
            _ => self.lookup(site, shape, atom),
        };
        if let Some(entry) = entry {
            let object = base.to_ref::<JsObject>().expect("an object");
            match entry.handler {
                Handler::Own => {
                    self.ic.count(|stats| stats.property.hits += 1);
                    self.heap.get_mut(&object).slots_mut()[entry.slot as usize] = value;
                    return Ok(());
                }
                Handler::Accessor => {
                    self.ic.count(|stats| stats.property.hits += 1);
                    if entry.depth != 0 {
                        self.charge(entry.depth as u64)?;
                    }
                    let holder = self.above(base, entry.depth);
                    let (_, set) = self.accessor_of(&holder, entry.slot);
                    if set.is_undefined() {
                        return self.refused(code, atom);
                    }
                    self.call(&set, base, &[value])?;
                    return Ok(());
                }
                // A receiver that stopped being extensible keeps its shape.
                Handler::Add if self.heap.get(&object).extensible() => {
                    self.ic.count(|stats| stats.property.hits += 1);
                    if entry.depth != 0 {
                        self.charge(entry.depth as u64)?;
                    }
                    self.add_property(&object, key, Flags::ALL, value);
                    return Ok(());
                }
                _ => {}
            }
        }
        self.ic.count(|stats| stats.property.misses += 1);
        // The handler describes the lookup the assignment makes, before it changes the
        // object.
        if let Some(entry) = self.locate(base, atom, Access::Set) {
            self.remember(site, entry);
        }
        self.set_v(base, key, value, code.strict)
    }

    /// A property of an object literal: a site that saw the literal's shape without the key
    /// adds it there without looking for it.
    pub(crate) fn define_cached(
        &mut self,
        code: &Code,
        slot: u32,
        object: &Object,
        key: &Name,
        value: Value,
    ) -> Result<(), Exception> {
        let base = Value::from(object.clone());
        let shape = match self.ic.on {
            true => self.receiver(&base),
            false => None,
        };
        let atom = key.atom();
        let plain = |rt: &Runtime| {
            let object = rt.heap.get(object);
            matches!(object.class(), Class::Ordinary) && object.extensible()
        };
        if let Some(shape) = shape {
            let site = code.ic.property(slot);
            let entry = self.lookup(site, shape, atom);
            if entry.is_some_and(|entry| entry.handler == Handler::Add) && plain(self) {
                self.ic.count(|stats| stats.property.hits += 1);
                self.add_property(object, key, Flags::ALL, value);
                return Ok(());
            }
            self.ic.count(|stats| stats.property.misses += 1);
            let absent = || {
                self.heap
                    .get(self.heap.get(object).shape())
                    .find(atom)
                    .is_none()
            };
            if atom.index().is_none() && plain(self) && absent() {
                let entry = Entry {
                    shape,
                    epoch: self.ic.epoch,
                    atom,
                    handler: Handler::Add,
                    ..EMPTY
                };
                self.remember(site, entry);
            }
        }
        self.define_own_property(object, key, &Descriptor::data(value, Flags::ALL))?;
        Ok(())
    }

    /// A refused assignment: a `TypeError` in strict code.
    fn refused(&mut self, code: &Code, atom: Atom) -> Result<(), Exception> {
        if !code.strict {
            return Ok(());
        }
        let message = format!("cannot assign to property '{}'", self.describe(atom));
        Err(self.type_error(&message))
    }

    /// `atom in object` at the site `slot` of `code`.
    pub(crate) fn has_cached(
        &mut self,
        code: &Code,
        slot: u32,
        object: &Object,
        atom: Atom,
    ) -> Result<bool, Exception> {
        let base: Value = object.clone().into();
        let shape = match self.ic.on {
            true => self.receiver(&base),
            false => None,
        };
        let Some(shape) = shape else {
            self.ic.count(|stats| stats.property.misses += 1);
            return self.has_property(object, atom);
        };
        let site = code.ic.property(slot);
        if let Some(entry) = self.lookup(site, shape, atom) {
            self.ic.count(|stats| stats.property.hits += 1);
            if entry.depth != 0 {
                self.charge(entry.depth as u64)?;
            }
            return Ok(!matches!(entry.handler, Handler::Absent | Handler::Add));
        }
        self.ic.count(|stats| stats.property.misses += 1);
        let has = self.has_property(object, atom)?;
        if let Some(entry) = self.locate(&base, atom, Access::Has) {
            self.remember(site, entry);
        }
        Ok(has)
    }

    /// The value of the global binding `name`, or `None` when there is none, loaded at the
    /// site `slot` of `code`.
    pub(crate) fn get_global_cached(
        &mut self,
        code: &Code,
        slot: u32,
        name: &Name,
    ) -> Result<Option<Value>, Exception> {
        if self.ic.on {
            let site = code.ic.global(slot);
            if let Some(value) = self.global_hit(site.get()) {
                self.ic.count(|stats| stats.global.hits += 1);
                return Ok(Some(value));
            }
            self.ic.count(|stats| stats.global.misses += 1);
            let value = self.get_global(name)?;
            site.set(self.global_entry(name, false));
            return Ok(value);
        }
        self.ic.count(|stats| stats.global.misses += 1);
        self.get_global(name)
    }

    /// Assigns the global binding `name` at the site `slot` of `code`.
    pub(crate) fn set_global_cached(
        &mut self,
        code: &Code,
        slot: u32,
        name: &Name,
        value: Value,
    ) -> Result<(), Exception> {
        if self.ic.on {
            let site = code.ic.global(slot);
            if let Some(place) = self.global_place(site.get()) {
                self.ic.count(|stats| stats.global.hits += 1);
                match place {
                    Place::Cell(cell) => self.store_cell(&cell, value),
                    Place::Slot(global, slot) => {
                        self.heap.get_mut(&global).slots_mut()[slot as usize] = value;
                    }
                }
                return Ok(());
            }
            self.ic.count(|stats| stats.global.misses += 1);
            self.set_global(name, value, code.strict)?;
            site.set(self.global_entry(name, true));
            return Ok(());
        }
        self.ic.count(|stats| stats.global.misses += 1);
        self.set_global(name, value, code.strict)
    }

    /// What a global site's entry finds now, while it holds.
    fn global_hit(&self, entry: Global) -> Option<Value> {
        let realm = self.heap.get(self.realm.as_ref()?);
        match entry {
            Global::None => None,
            Global::Lexical { realm: id, index } => {
                let held = realm.lexical_at(index).filter(|_| realm.id() == id)?;
                let value = self.heap.payload::<crate::interp::VarRef>(held)?.0.clone();
                (!value.is_uninitialized()).then_some(value)
            }
            Global::Property {
                shape,
                slot,
                lexicals,
            } => {
                let global = self.heap.payload::<JsObject>(realm.global_value())?;
                let holds = self.heap.get(global.shape()).id() == shape
                    && realm.lexical_count() == lexicals;
                holds.then(|| global.slots()[slot as usize].clone())
            }
        }
    }

    /// Where a global site's entry stores now, while it holds.
    fn global_place(&self, entry: Global) -> Option<Place> {
        let realm = self.heap.get(self.realm.as_ref()?);
        match entry {
            Global::None => None,
            Global::Lexical { realm: id, index } => {
                let held = realm.lexical_at(index).filter(|_| realm.id() == id)?;
                let value = &self.heap.payload::<crate::interp::VarRef>(held)?.0;
                (!value.is_uninitialized()).then(|| Place::Cell(held.clone()))
            }
            Global::Property {
                shape,
                slot,
                lexicals,
            } => {
                let value = realm.global_value();
                let global = self.heap.payload::<JsObject>(value)?;
                let holds = self.heap.get(global.shape()).id() == shape
                    && realm.lexical_count() == lexicals;
                holds.then(|| Place::Slot(value.to_ref().expect("an object"), slot))
            }
        }
    }

    /// The entry of the global binding `name` as it is now: for a store, only a binding a
    /// store may change in place.
    fn global_entry(&mut self, name: &Name, store: bool) -> Global {
        let realm_ref = self.realm();
        let realm = self.heap.get(&realm_ref);
        if let Some((index, constant)) = realm.lexical_index(name.atom()) {
            return match store && constant {
                true => Global::None,
                false => Global::Lexical {
                    realm: realm.id(),
                    index,
                },
            };
        }
        let lexicals = realm.lexical_count();
        let Some(global) = self.heap.payload::<JsObject>(realm.global_value()) else {
            return Global::None;
        };
        if !matches!(global.class(), Class::Ordinary) {
            return Global::None;
        }
        let shape = self.heap.get(global.shape());
        match shape.find(name.atom()) {
            Some((slot, flags))
                if !flags.has(Flags::ACCESSOR)
                    && !flags.has(Flags::VARREF)
                    && (!store || flags.has(Flags::WRITABLE)) =>
            {
                Global::Property {
                    shape: shape.id(),
                    slot,
                    lexicals,
                }
            }
            _ => Global::None,
        }
    }

    fn store_cell(&mut self, cell: &Value, value: Value) {
        let cell = self.heap.payload_mut::<crate::interp::VarRef>(cell);
        cell.expect("a variable reference").0 = value;
    }

    /// Records the callee of the call site `slot` of `code`.
    pub(crate) fn note_call(&self, code: &Code, slot: u32, callee: &Value) {
        if !self.ic.on {
            return;
        }
        let site = &code.ic.calls[code.ic.index[slot as usize] as usize];
        match site.replace(callee.bits()) == callee.bits() {
            true => self.ic.count(|stats| stats.call.hits += 1),
            false => self.ic.count(|stats| stats.call.misses += 1),
        }
    }

    /// Records the kinds of the operands of the operator site `slot` of `code`.
    pub(crate) fn note_operands(&self, code: &Code, slot: u32, a: &Value, b: &Value) {
        if !self.ic.on {
            return;
        }
        let site = &code.ic.operators[code.ic.index[slot as usize] as usize];
        let kinds = kind_of(a) | kind_of(b);
        if site.get() & kinds != kinds {
            site.set(site.get() | kinds);
        }
    }
}

/// Where a global store goes.
enum Place {
    Cell(Value),
    Slot(Object, u32),
}

fn kind_of(value: &Value) -> u8 {
    if value.as_int32().is_some() {
        operand::INT32
    } else if value.as_double().is_some() {
        operand::DOUBLE
    } else if value.kind() == Some(crate::heap::Kind::String) {
        operand::STRING
    } else {
        operand::OTHER
    }
}

fn table_index(shape: u64, atom: Atom) -> usize {
    let mixed = (shape ^ u64::from(atom.id()).rotate_left(32)).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    (mixed >> 52) as usize % TABLE
}
