//! `Map` (ECMA-262 24.1), the ordered table it and `Set` keep their entries in, their
//! iterators, and `Map.groupBy` with `Object.groupBy`.
//!
//! The table is official QuickJS's: entries in a list in the order they were added, a deleted
//! entry left as a hole so that a walk in progress skips it, and the list compacted once the
//! holes outnumber the entries and no native walk is in progress, the open iterators moved to
//! where their next entry went. Keys are found through a hash of their SameValueZero class.

use std::collections::HashMap;

use super::{HIDDEN, arg};
use crate::atom::{Atom, Name};
use crate::bigint::BigInt;
use crate::heap::{Ref, Tracer, Value, Weak};
use crate::object::{Call, Class, Completion, Descriptor, Flags, JsObject, Object};
use crate::realm::Intrinsic;
use crate::runtime::{Exception, Room, Runtime};
use crate::string::JsString;

/// What a key is found by: values that are SameValueZero have the same `Hashed`.
#[derive(PartialEq, Eq, Hash)]
enum Hashed {
    /// A Number's bits, `-0` as `+0` and every NaN as one.
    Number(u64),
    String(JsString),
    BigInt(Vec<u64>),
    /// Anything else, by its bits: the same object, symbol or primitive.
    Bits(u64),
}

fn hashed(key: &Value) -> Hashed {
    if let Some(number) = key.as_number() {
        let number = if number == 0.0 { 0.0 } else { number };
        let number = if number.is_nan() { f64::NAN } else { number };
        return Hashed::Number(number.to_bits());
    }
    if let Some(string) = JsString::from_value(key) {
        return Hashed::String(string);
    }
    if let Some(big) = BigInt::from_value(key) {
        return Hashed::BigInt(big.limbs().into_owned());
    }
    Hashed::Bits(key.bits())
}

/// ECMA-262's CanonicalizeKeyedCollectionKey: `-0` as `+0`.
pub(crate) fn canonical(key: Value) -> Value {
    match key.as_number() {
        Some(number) if number == 0.0 => Value::int32(0),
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
    index: HashMap<Hashed, usize>,
    /// How many entries are not holes.
    live: usize,
    /// The iterators over the table, so that a compaction moves them with their entries.
    iterators: Vec<Weak>,
    /// How many native walks over the table are in progress: none may compact it.
    walks: u32,
}

impl Table {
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
        let position = *self.index.get(&hashed(key))?;
        self.at(position).map(|(_, value)| value)
    }

    pub(crate) fn has(&self, key: &Value) -> bool {
        self.index.contains_key(&hashed(key))
    }

    /// Sets the value of `key`, adding an entry at the end when it has none.
    pub(crate) fn set(&mut self, key: Value, value: Value) {
        let key = canonical(key);
        match self.index.get(&hashed(&key)) {
            Some(&position) => self.entries[position] = Some((key, value)),
            None => {
                self.index.insert(hashed(&key), self.entries.len());
                self.entries.push(Some((key, value)));
                self.live += 1;
            }
        }
    }

    /// Deletes the entry of `key`, leaving a hole; whether there was one.
    pub(crate) fn delete(&mut self, key: &Value) -> bool {
        let Some(position) = self.index.remove(&hashed(key)) else {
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

    pub(crate) fn accounted(&self) -> u64 {
        // A key and a value in the list, and a place in the index.
        48 * self.entries.len() as u64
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
        if table.walks == 0 && holes > 8 && holes > table.live {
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
        for (position, (key, _)) in table.entries.iter().flatten().enumerate() {
            table.index.insert(hashed(key), position);
        }
        let iterators: Vec<Value> = table.iterators.iter().filter_map(Weak::upgrade).collect();
        table.iterators.retain(Weak::is_alive);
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
                let iterators: Vec<Value> =
                    table.iterators.iter().filter_map(Weak::upgrade).collect();
                table.iterators.retain(Weak::is_alive);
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
            _ => table.entries.iter_mut().for_each(|entry| *entry = None),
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
        table.iterators.retain(Weak::is_alive);
        table.iterators.push(weak);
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
    rt.table(&this, false, "set")?
        .set(arg(args, 0), arg(args, 1));
    rt.table_changed(&this);
    Ok(this)
}

fn get(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let table = call.rt.table(&this, false, "get")?;
    Ok(table
        .get(&arg(args, 0))
        .cloned()
        .unwrap_or(Value::UNDEFINED))
}

fn has(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let table = call.rt.table(&this, false, "has")?;
    Ok(Value::boolean(table.has(&arg(args, 0))))
}

fn delete(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let deleted = rt.table(&this, false, "delete")?.delete(&arg(args, 0));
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
        let need = (index + 1 + groups.len() as u64) * Room::VALUE;
        if room.as_ref().is_none_or(|room| room.bytes() < need) {
            drop(room.take());
            room = Some(rt.room(need + 4096 * Room::VALUE)?);
        }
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
        rt.charge(1)?;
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
