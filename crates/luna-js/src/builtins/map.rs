//! `Map` (ECMA-262 24.1), the ordered table it and `Set` keep their entries in, their
//! iterators, and `Map.groupBy` with `Object.groupBy`.
//!
//! The table is official QuickJS's: entries in a list in the order they were added, a deleted
//! entry left as a hole so that a walk in progress skips it, and the list compacted once the
//! holes outnumber the entries and no native walk is in progress, the open iterators moved to
//! where their next entry went. Keys are found through a hash of their SameValueZero class.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};

use super::{HIDDEN, arg};
use crate::atom::{Atom, Name};
use crate::bigint::BigInt;
use crate::heap::{Copier, Ref, Tracer, Value, Weak};
use crate::limits::{BYTES_PER_UNIT, LIMB_OPS_PER_UNIT};
use crate::object::{Call, Class, Completion, Descriptor, Flags, JsObject, Object};
use crate::realm::Intrinsic;
use crate::runtime::{Exception, Room, Runtime};
use crate::string::{CodeUnits, JsString};

/// A canonical key as the index finds it: keys that are SameValueZero are equal and hash
/// alike. A string hashes by its code units and a BigInt by its limbs, read where they are,
/// through the table's own keyed hasher, so that no script can make keys that collide.
struct Key(Value);

impl Hash for Key {
    fn hash<H: Hasher>(&self, state: &mut H) {
        let key = &self.0;
        if let Some(number) = key.as_number() {
            state.write_u8(0);
            state.write_u64(number.to_bits());
        } else if let Some(string) = JsString::from_value(key) {
            // Equal strings are stored alike: one byte a unit when every unit fits one.
            match string.code_units() {
                CodeUnits::Latin1(units) => {
                    state.write_u8(1);
                    state.write(units);
                }
                CodeUnits::Utf16(units) => {
                    state.write_u8(2);
                    units.iter().for_each(|unit| state.write_u16(*unit));
                }
            }
        } else if let Some(big) = BigInt::from_value(key) {
            state.write_u8(3);
            big.limbs().iter().for_each(|limb| state.write_u64(*limb));
        } else {
            state.write_u8(4);
            state.write_u64(key.bits());
        }
    }
}

impl PartialEq for Key {
    fn eq(&self, other: &Key) -> bool {
        let (a, b) = (&self.0, &other.0);
        if let (Some(x), Some(y)) = (a.as_number(), b.as_number()) {
            return x.to_bits() == y.to_bits();
        }
        if let (Some(x), Some(y)) = (JsString::from_value(a), JsString::from_value(b)) {
            return x == y;
        }
        if let (Some(x), Some(y)) = (BigInt::from_value(a), BigInt::from_value(b)) {
            return x.limbs() == y.limbs();
        }
        a.bits() == b.bits()
    }
}

impl Eq for Key {}

/// The units of fuel finding `key` in a table costs: hashing it and comparing it with the
/// entry of an equal key, a unit for each 64 code units of a string both ways, and for each
/// [`LIMB_OPS_PER_UNIT`] limbs of a BigInt.
pub(crate) fn key_units(key: &Value) -> u64 {
    if let Some(string) = JsString::from_value(key) {
        return 2 * string.len() as u64 / BYTES_PER_UNIT;
    }
    match BigInt::from_value(key) {
        Some(big) => 2 * big.limb_count() as u64 / LIMB_OPS_PER_UNIT,
        None => 0,
    }
}

/// ECMA-262's CanonicalizeKeyedCollectionKey: `-0` as `+0`.
pub(crate) fn canonical(key: Value) -> Value {
    match key.as_number() {
        Some(0.0) => Value::int32(0),
        Some(number) if number.is_nan() => Value::number(f64::NAN),
        _ => key,
    }
}

/// The entries of a `Map` or a `Set`, in the order they were added.
#[derive(Default)]
pub struct Table {
    /// Each entry's key and value (a set's value is `undefined`), or a hole where one was
    /// deleted.
    entries: Vec<Option<(Value, Value)>>,
    /// Where each key's entry is.
    index: HashMap<Key, usize>,
    /// How many entries are not holes.
    live: usize,
    /// The iterators over the table, so that a compaction moves them with their entries;
    /// those that died are taken out each time the list doubles.
    iterators: Vec<Weak>,
    /// How many iterators were left the last time the dead ones were taken out.
    pruned: usize,
    /// How many native walks over the table are in progress: none may compact it.
    walks: u32,
    /// The most keys the index held at once, which its counted size follows.
    most: usize,
}

/// What a hash table that held at most `most` entries of `entry` bytes at once holds: the
/// buckets std's table makes for that many (a power of two with an eighth spare) and a
/// control byte each. It follows what the script did, not where the table's random key
/// put the entries, so a script's counted size is the same in every run.
pub(crate) fn table_bytes(most: usize, entry: usize) -> u64 {
    let buckets = match most {
        0 => 0,
        1..=3 => 4,
        4..=7 => 8,
        _ => (most * 8 / 7).next_power_of_two(),
    };
    (buckets * (entry + 1)) as u64
}

impl Table {
    /// The table's copy for the heap `copier` copies into, without its iterators: a
    /// template holds none.
    pub(crate) fn copy(&self, copier: &mut Copier<'_>) -> Table {
        let entries: Vec<Option<(Value, Value)>> = (self.entries.iter())
            .map(|entry| {
                (entry.as_ref()).map(|(key, value)| (copier.value(key), copier.value(value)))
            })
            .collect();
        let index = (entries.iter().enumerate())
            .filter_map(|(at, entry)| entry.as_ref().map(|(key, _)| (Key(key.clone()), at)))
            .collect();
        Table {
            entries,
            index,
            live: self.live,
            iterators: Vec::new(),
            pruned: 0,
            walks: 0,
            most: self.most,
        }
    }

    /// The number of entries that are not holes.
    pub(crate) fn len(&self) -> usize {
        self.live
    }

    /// The length of the list, holes included: where a walk ends.
    pub(crate) fn end(&self) -> usize {
        self.entries.len()
    }

    /// The entry at `position` of the list, unless it is a hole.
    pub(crate) fn at(&self, position: usize) -> Option<&(Value, Value)> {
        self.entries.get(position).and_then(Option::as_ref)
    }

    pub(crate) fn get(&self, key: &Value) -> Option<&Value> {
        let position = *self.index.get(&Key(canonical(key.clone())))?;
        self.at(position).map(|(_, value)| value)
    }

    pub(crate) fn has(&self, key: &Value) -> bool {
        self.index.contains_key(&Key(canonical(key.clone())))
    }

    /// Sets the value of `key`, adding an entry at the end when it has none.
    pub(crate) fn set(&mut self, key: Value, value: Value) {
        let key = canonical(key);
        match self.index.get(&Key(key.clone())) {
            Some(&position) => self.entries[position] = Some((key, value)),
            None => {
                self.index.insert(Key(key.clone()), self.entries.len());
                self.most = self.most.max(self.index.len());
                self.entries.push(Some((key, value)));
                self.live += 1;
            }
        }
    }

    /// Deletes the entry of `key`, leaving a hole; whether there was one.
    pub(crate) fn delete(&mut self, key: &Value) -> bool {
        let Some(position) = self.index.remove(&Key(canonical(key.clone()))) else {
            return false;
        };
        self.entries[position] = None;
        self.live -= 1;
        true
    }

    /// The table's entries in order, holes left out.
    pub(crate) fn entries(&self) -> impl Iterator<Item = &(Value, Value)> {
        self.entries.iter().flatten()
    }

    pub(crate) fn trace(&self, tracer: &mut Tracer<'_>) {
        for (key, value) in self.entries() {
            tracer.value(key);
            tracer.value(value);
        }
    }

    /// The bytes the list, the index and the iterators' list take, as allocated.
    pub(crate) fn accounted(&self) -> u64 {
        let entries = self.entries.capacity() * size_of::<Option<(Value, Value)>>();
        // A bucket of the index and its control byte.
        let index = table_bytes(self.most, size_of::<(Key, usize)>());
        (entries + self.iterators.capacity() * size_of::<Weak>()) as u64 + index
    }
}

/// What a `Map` or `Set` iterator gives for each entry.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Keys,
    Values,
    Entries,
}

/// The state of a `Map` or `Set` iterator: the map or set, `undefined` once it is done, and
/// the position of the next entry.
pub struct Iteration {
    pub(crate) target: Value,
    pub(crate) position: usize,
    pub(crate) kind: Kind,
    /// Whether it iterates a `Set`, whose entries are each value twice.
    pub(crate) set: bool,
}

impl Runtime {
    /// The table of the `Map` (or, with `set`, the `Set`) `value`, or a `TypeError` naming
    /// `method` when it is none.
    pub(crate) fn table<'a>(
        &'a mut self,
        value: &'a Value,
        set: bool,
        method: &str,
    ) -> Result<&'a mut Table, Exception> {
        let found = match self.heap.payload::<JsObject>(value).map(JsObject::class) {
            Some(Class::Map(_)) => !set,
            Some(Class::Set(_)) => set,
            _ => false,
        };
        if !found {
            let which = if set { "Set" } else { "Map" };
            let message = format!("{which}.prototype.{method} needs a {which} as its this");
            return Err(self.type_error(&message));
        }
        match self
            .heap
            .payload_mut::<JsObject>(value)
            .map(JsObject::class_mut)
        {
            Some(Class::Map(table) | Class::Set(table)) => Ok(table),
            _ => unreachable!("checked above"),
        }
    }

    /// [`Runtime::table`], after charging for finding `key` in it.
    pub(crate) fn keyed_table<'a>(
        &'a mut self,
        value: &'a Value,
        set: bool,
        method: &str,
        key: &Value,
    ) -> Result<&'a mut Table, Exception> {
        self.charge(key_units(key))?;
        self.table(value, set, method)
    }

    fn table_of<'a>(&'a mut self, object: &'a Value) -> &'a mut Table {
        match self
            .heap
            .payload_mut::<JsObject>(object)
            .map(JsObject::class_mut)
        {
            Some(Class::Map(table) | Class::Set(table)) => table,
            _ => unreachable!("a map or a set"),
        }
    }

    /// Counts the table of `object` again after it grew or shrank, and compacts it when its
    /// holes outnumber its entries and no walk is in progress.
    pub(crate) fn table_changed(&mut self, object: &Value) {
        let table = self.table_of(object);
        let holes = table.entries.len() - table.live;
        // A compaction walks the entries and the iterators: the holes it takes out pay.
        let compacts = holes > 8 && holes > table.live && holes > table.iterators.len();
        if table.walks == 0 && compacts {
            self.compact(object);
        }
        if let Some(object) = object.to_ref::<JsObject>() {
            self.heap.reaccount(&object);
        }
    }

    /// Takes the holes out of the table of `object`, and moves each open iterator to where
    /// its next entry went.
    fn compact(&mut self, object: &Value) {
        let table = self.table_of(object);
        // The new position of each old one: the entries before it that stay.
        let mut moved = Vec::with_capacity(table.entries.len() + 1);
        let mut kept = 0;
        for entry in &table.entries {
            moved.push(kept);
            kept += usize::from(entry.is_some());
        }
        moved.push(kept);
        table.entries.retain(Option::is_some);
        // The keys keep their places in the index, which only their positions change in.
        table
            .index
            .values_mut()
            .for_each(|position| *position = moved[*position]);
        table.iterators.retain(Weak::is_alive);
        table.pruned = table.iterators.len();
        let iterators: Vec<Value> = table.iterators.iter().filter_map(Weak::upgrade).collect();
        for iterator in iterators {
            if let Some(Class::MapIterator(state)) = self
                .heap
                .payload_mut::<JsObject>(&iterator)
                .map(JsObject::class_mut)
            {
                state.position = moved[state.position.min(moved.len() - 1)];
            }
        }
    }

    /// Empties the table of `object`; a walk in progress or an open iterator then finds the
    /// entries added after.
    pub(crate) fn clear_table(&mut self, object: &Value) {
        let table = self.table_of(object);
        table.index.clear();
        table.live = 0;
        match table.walks {
            0 => {
                table.entries.clear();
                table.iterators.retain(Weak::is_alive);
                table.pruned = table.iterators.len();
                // Each open iterator is moved to the start: a unit of fuel each.
                self.owed += table.iterators.len() as u64;
                let table = self.table_of(object);
                let iterators: Vec<Value> =
                    table.iterators.iter().filter_map(Weak::upgrade).collect();
                for iterator in iterators {
                    if let Some(Class::MapIterator(state)) = self
                        .heap
                        .payload_mut::<JsObject>(&iterator)
                        .map(JsObject::class_mut)
                    {
                        state.position = 0;
                    }
                }
            }
            _ => {
                // The walk keeps every position, so each clear passes them all: a unit each.
                let positions = table.entries.len() as u64;
                table.entries.iter_mut().for_each(|entry| *entry = None);
                self.owed += positions;
            }
        }
        if let Some(object) = object.to_ref::<JsObject>() {
            self.heap.reaccount(&object);
        }
    }

    /// Runs `walk` with the table of `object` kept from compacting, so that positions in it
    /// stay where they are while `walk` calls back into scripts.
    pub(crate) fn walking<T>(
        &mut self,
        object: &Value,
        walk: impl FnOnce(&mut Runtime) -> Result<T, Exception>,
    ) -> Result<T, Exception> {
        self.table_of(object).walks += 1;
        let result = walk(self);
        self.table_of(object).walks -= 1;
        self.table_changed(object);
        result
    }

    /// The entry at `position` of the table of `object`, unless it is a hole; `None` past
    /// the end too.
    pub(crate) fn table_entry(
        &mut self,
        object: &Value,
        position: usize,
    ) -> Option<(Value, Value)> {
        self.table_of(object).at(position).cloned()
    }

    /// The end of the table of `object`, holes included.
    pub(crate) fn table_end(&mut self, object: &Value) -> usize {
        self.table_of(object).end()
    }

    /// A new `Map` or `Set` iterator over `target`.
    pub(crate) fn collection_iterator(&mut self, target: Value, kind: Kind, set: bool) -> Value {
        let which = match set {
            true => Intrinsic::SetIteratorPrototype,
            false => Intrinsic::MapIteratorPrototype,
        };
        let proto = self.intrinsic(which);
        let iteration = Iteration {
            target: target.clone(),
            position: 0,
            kind,
            set,
        };
        let class = Class::MapIterator(Box::new(iteration));
        let iterator: Value = self
            .alloc_object(&proto, Vec::new(), Vec::new(), class)
            .into();
        let weak = self.heap.downgrade(&iterator).expect("an object");
        let table = self.table_of(&target);
        if table.iterators.len() >= 2 * table.pruned.max(8) {
            let walked = table.iterators.len() as u64;
            table.iterators.retain(Weak::is_alive);
            table.pruned = table.iterators.len();
            self.owed += walked;
        }
        self.table_of(&target).iterators.push(weak);
        if let Some(object) = target.to_ref::<JsObject>() {
            self.heap.reaccount(&object);
        }
        iterator
    }
}

pub(super) fn install(rt: &mut Runtime) {
    let object_prototype = rt.intrinsic(Intrinsic::ObjectPrototype);
    let prototype = rt.object_with_proto(&object_prototype);
    rt.set_intrinsic(Intrinsic::MapPrototype, prototype.clone().into());
    let map = rt.native_constructor("Map", 0, constructor_call, construct, Value::UNDEFINED);
    rt.set_intrinsic(Intrinsic::Map, map.clone().into());
    rt.method(&map, "groupBy", 2, map_group_by);
    species(rt, &map);
    rt.methods(
        &prototype,
        &[
            ("set", 2, set),
            ("get", 1, get),
            ("has", 1, has),
            ("delete", 1, delete),
            ("clear", 0, clear),
        ],
    );
    rt.getter(&prototype, "size", size);
    rt.methods(
        &prototype,
        &[
            ("forEach", 1, for_each),
            ("values", 0, values),
            ("keys", 0, keys),
        ],
    );
    let entries = rt.method(&prototype, "entries", 0, entries);
    rt.define(
        &prototype,
        &Name::fixed(Atom::SYMBOL_ITERATOR),
        entries.into(),
        HIDDEN,
    );
    super::iterator::to_string_tag(rt, &prototype, "Map");
    rt.link(&map, &prototype);

    let iterator_prototype = rt.intrinsic(Intrinsic::IteratorPrototype);
    for (which, tag) in [
        (Intrinsic::MapIteratorPrototype, "Map Iterator"),
        (Intrinsic::SetIteratorPrototype, "Set Iterator"),
    ] {
        let prototype = rt.object_with_proto(&iterator_prototype);
        rt.set_intrinsic(which, prototype.clone().into());
        rt.method(&prototype, "next", 0, iterator_next);
        super::iterator::to_string_tag(rt, &prototype, tag);
    }
}

/// Gives `constructor` its `[Symbol.species]` getter, which gives `this`.
pub(super) fn species(rt: &mut Runtime, constructor: &Object) {
    fn this_value(_: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
        Ok(this)
    }
    let getter = rt.native_function("get [Symbol.species]", 0, this_value, Value::UNDEFINED);
    let accessor = Descriptor::accessor(getter.into(), Value::UNDEFINED, Flags::CONFIGURABLE);
    let defined =
        rt.define_own_property(constructor, &Name::fixed(Atom::SYMBOL_SPECIES), &accessor);
    debug_assert!(matches!(defined, Ok(true)));
}

fn constructor_call(call: &mut Call<'_>, _: Value, _: &[Value]) -> Completion {
    Err(call.rt.type_error("Map must be called with new"))
}

/// The object `new` makes for a keyed collection: its prototype from `new.target`, `class`.
pub(super) fn made(
    call: &mut Call<'_>,
    default: Intrinsic,
    class: Class,
) -> Result<Value, Exception> {
    let rt = &mut *call.rt;
    let proto = rt.prototype_from_constructor(&call.new_target, default)?;
    Ok(rt
        .alloc_object(&proto, Vec::new(), Vec::new(), class)
        .into())
}

/// Adds the values of `iterable` to the new collection `object` through its method `adder`,
/// each entry as `[key, value]` when `pairs`: ECMA-262's AddEntriesFromIterable and the
/// loop of the `Set` and `WeakSet` constructors.
pub(super) fn add_from(
    rt: &mut Runtime,
    object: &Value,
    iterable: &Value,
    adder: &str,
    pairs: bool,
) -> Result<(), Exception> {
    if iterable.is_undefined() || iterable.is_null() {
        return Ok(());
    }
    let key = rt.name(adder);
    let adder = rt.get_v(object, key.atom())?;
    if !rt.is_callable(&adder) {
        let message = format!(
            "the collection's {} is not a function",
            rt.describe(key.atom())
        );
        return Err(rt.type_error(&message));
    }
    let (iterator, next) = rt.get_iterator(iterable)?;
    while let Some(item) = rt.iterator_step(&iterator, &next)? {
        let added = match pairs {
            false => rt.call(&adder, object, &[item]),
            true if !item.is::<JsObject>() => {
                Err(rt.type_error("an entry of a map is not an object"))
            }
            true => (|| {
                let key = rt.get_v(&item, Atom::from_index(0).expect("index 0"))?;
                let value = rt.get_v(&item, Atom::from_index(1).expect("index 1"))?;
                rt.call(&adder, object, &[key, value])
            })(),
        };
        if let Err(error) = added {
            if error.terminated.is_none() {
                rt.iterator_close_quietly(&iterator)?;
            }
            return Err(error);
        }
    }
    Ok(())
}

fn construct(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let map = made(call, Intrinsic::MapPrototype, Class::Map(Box::default()))?;
    add_from(call.rt, &map, &arg(args, 0), "set", true)?;
    Ok(map)
}

fn set(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    rt.keyed_table(&this, false, "set", &arg(args, 0))?
        .set(arg(args, 0), arg(args, 1));
    rt.table_changed(&this);
    Ok(this)
}

fn get(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let table = call.rt.keyed_table(&this, false, "get", &arg(args, 0))?;
    Ok(table
        .get(&arg(args, 0))
        .cloned()
        .unwrap_or(Value::UNDEFINED))
}

fn has(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let table = call.rt.keyed_table(&this, false, "has", &arg(args, 0))?;
    Ok(Value::boolean(table.has(&arg(args, 0))))
}

fn delete(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let deleted = rt
        .keyed_table(&this, false, "delete", &arg(args, 0))?
        .delete(&arg(args, 0));
    rt.table_changed(&this);
    Ok(Value::boolean(deleted))
}

fn clear(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    call.rt.table(&this, false, "clear")?;
    call.rt.clear_table(&this);
    Ok(Value::UNDEFINED)
}

fn size(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    let table = call.rt.table(&this, false, "size")?;
    Ok(super::number(table.len() as f64))
}

/// `forEach` of a `Map` or a `Set`: the callback with each entry's value, key and the
/// collection, entries added meanwhile included and those deleted left out.
pub(super) fn for_each_of(
    call: &mut Call<'_>,
    this: Value,
    args: &[Value],
    set: bool,
) -> Completion {
    let rt = &mut *call.rt;
    rt.table(&this, set, "forEach")?;
    let (callback, this_arg) = (arg(args, 0), arg(args, 1));
    if !rt.is_callable(&callback) {
        return Err(rt.type_error("forEach needs a function"));
    }
    rt.walking(&this, |rt| {
        let mut position = 0;
        while position < rt.table_end(&this) {
            rt.charge(1)?;
            if let Some((key, value)) = rt.table_entry(&this, position) {
                let value = if set { key.clone() } else { value };
                rt.call(&callback, &this_arg, &[value, key, this.clone()])?;
            }
            position += 1;
        }
        Ok(Value::UNDEFINED)
    })
}

fn for_each(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    for_each_of(call, this, args, false)
}

fn iterator_of(
    call: &mut Call<'_>,
    this: Value,
    kind: Kind,
    set: bool,
    method: &str,
) -> Completion {
    call.rt.table(&this, set, method)?;
    Ok(call.rt.collection_iterator(this, kind, set))
}

fn values(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    iterator_of(call, this, Kind::Values, false, "values")
}

fn keys(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    iterator_of(call, this, Kind::Keys, false, "keys")
}

fn entries(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    iterator_of(call, this, Kind::Entries, false, "entries")
}

pub(super) fn set_values(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    iterator_of(call, this, Kind::Keys, true, "values")
}

pub(super) fn set_entries(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    iterator_of(call, this, Kind::Entries, true, "entries")
}

/// `%MapIteratorPrototype%.next()` and `%SetIteratorPrototype%.next()`.
fn iterator_next(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let state = match rt.heap.payload::<JsObject>(&this).map(JsObject::class) {
        Some(Class::MapIterator(state)) => {
            Some((state.target.clone(), state.position, state.kind, state.set))
        }
        _ => None,
    };
    let Some((target, mut position, kind, set)) = state else {
        return Err(rt.type_error("next needs a Map Iterator or a Set Iterator as its this"));
    };
    let mut found = None;
    if !target.is_undefined() {
        while position < rt.table_end(&target) {
            rt.charge(1)?;
            let entry = rt.table_entry(&target, position);
            position += 1;
            if entry.is_some() {
                found = entry;
                break;
            }
        }
    }
    if let Some(Class::MapIterator(state)) = rt
        .heap
        .payload_mut::<JsObject>(&this)
        .map(JsObject::class_mut)
    {
        state.position = position;
        if found.is_none() {
            state.target = Value::UNDEFINED;
        }
    }
    let Some((key, value)) = found else {
        return Ok(rt.iterator_result(Value::UNDEFINED, true));
    };
    let value = match kind {
        Kind::Keys => key,
        Kind::Values => value,
        Kind::Entries if set => rt.new_array(vec![key.clone(), key]).into(),
        Kind::Entries => rt.new_array(vec![key, value]).into(),
    };
    Ok(rt.iterator_result(value, false))
}

/// ECMA-262's GroupBy: the groups of the values of `items`, by the key `callback` gives each,
/// in the order each key was first given, with its values in theirs. Property keys when
/// `property`, else keys compared by SameValueZero.
fn group_by(
    rt: &mut Runtime,
    items: &Value,
    callback: &Value,
    property: bool,
) -> Result<Vec<(Value, Vec<Value>)>, Exception> {
    rt.require_object_coercible(items)?;
    if !rt.is_callable(callback) {
        return Err(rt.type_error("groupBy needs a function"));
    }
    let mut groups: Vec<(Value, Vec<Value>)> = Vec::new();
    let mut found = Table::default();
    // The groups are outside the heap while the callback runs: counted against the cap.
    let mut room: Option<Ref<Room>> = None;
    let (iterator, next) = rt.get_iterator(items)?;
    let mut index: u64 = 0;
    loop {
        if index >= (1 << 53) - 1 {
            let error = rt.type_error("too many values to group");
            rt.iterator_close_quietly(&iterator)?;
            return Err(error);
        }
        let Some(value) = rt.iterator_step(&iterator, &next)? else {
            return Ok(groups);
        };
        let key = rt
            .call(
                callback,
                &Value::UNDEFINED,
                &[value.clone(), super::number(index as f64)],
            )
            .and_then(|key| match property {
                true => rt
                    .to_property_key(&key)
                    .map(|key| rt.property_key_value(&key)),
                false => Ok(canonical(key)),
            });
        let key = match key {
            Ok(key) => key,
            Err(error) => {
                if error.terminated.is_none() {
                    rt.iterator_close_quietly(&iterator)?;
                }
                return Err(error);
            }
        };
        // The list of groups as allocated, each group's own list (at least four values, and
        // what the allocator keeps beside it), the values, and the table of keys.
        let group = size_of::<(Value, Vec<Value>)>() as u64;
        let need = groups.capacity() as u64 * group
            + groups.len() as u64 * 48
            + (index + 1) * 2 * Room::VALUE
            + found.accounted();
        if room.as_ref().is_none_or(|room| room.bytes() < need) {
            drop(room.take());
            room = Some(rt.room(need + 4096 * Room::VALUE)?);
        }
        rt.charge(key_units(&key))?;
        match found.get(&key).and_then(Value::as_int32) {
            Some(group) => groups[group as usize].1.push(value),
            None => {
                found.set(key.clone(), Value::int32(groups.len() as i32));
                groups.push((key, vec![value]));
            }
        }
        index += 1;
    }
}

fn map_group_by(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let groups = group_by(rt, &arg(args, 0), &arg(args, 1), false)?;
    let proto = rt.intrinsic(Intrinsic::MapPrototype);
    let map: Value = rt
        .alloc_object(&proto, Vec::new(), Vec::new(), Class::Map(Box::default()))
        .into();
    for (key, values) in groups {
        rt.charge(1 + key_units(&key))?;
        let array = rt.new_array(values);
        rt.table_of(&map).set(key, array.into());
    }
    rt.table_changed(&map);
    Ok(map)
}

/// `Object.groupBy(items, callback)`: an object without a prototype whose properties are
/// the groups.
pub(super) fn object_group_by(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let groups = group_by(rt, &arg(args, 0), &arg(args, 1), true)?;
    let object = rt.object_with_proto(&Value::NULL);
    for (key, values) in groups {
        rt.charge(1)?;
        let key = rt.to_property_key(&key)?;
        let array = rt.new_array(values);
        rt.create_data_property(&object, &key, array.into())?;
    }
    Ok(object.into())
}
