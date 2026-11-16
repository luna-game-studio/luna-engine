//! `Set` (ECMA-262 24.2) with ES2025's set methods, on the table `Map` keeps its entries in.
//! The set methods read the other set through `size`, `has` and `keys` as ECMA-262's
//! GetSetRecord does, and walk this set by position, so that entries a callback adds are
//! visited and those it deletes are not.

use super::map::{
    Table, add_from, canonical, for_each_of, key_units, made, set_entries, set_values, species,
};
use super::{HIDDEN, arg};
use crate::atom::{Atom, Name};
use crate::heap::{Ref, Value};
use crate::object::{Call, Class, Completion, JsObject};
use crate::realm::Intrinsic;
use crate::runtime::{Exception, Room, Runtime};

pub(super) fn install(rt: &mut Runtime) {
    let object_prototype = rt.intrinsic(Intrinsic::ObjectPrototype);
    let prototype = rt.object_with_proto(&object_prototype);
    rt.set_intrinsic(Intrinsic::SetPrototype, prototype.clone().into());
    let set = rt.native_constructor("Set", 0, constructor_call, construct, Value::UNDEFINED);
    rt.set_intrinsic(Intrinsic::Set, set.clone().into());
    species(rt, &set);
    rt.methods(
        &prototype,
        &[
            ("add", 1, add),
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
            ("isDisjointFrom", 1, is_disjoint_from),
            ("isSubsetOf", 1, is_subset_of),
            ("isSupersetOf", 1, is_superset_of),
            ("intersection", 1, intersection),
            ("difference", 1, difference),
            ("symmetricDifference", 1, symmetric_difference),
            ("union", 1, union),
        ],
    );
    let values = rt.method(&prototype, "values", 0, set_values);
    let key = rt.name("keys");
    rt.define(&prototype, &key, values.clone().into(), HIDDEN);
    rt.define(
        &prototype,
        &Name::fixed(Atom::SYMBOL_ITERATOR),
        values.into(),
        HIDDEN,
    );
    rt.method(&prototype, "entries", 0, set_entries);
    super::iterator::to_string_tag(rt, &prototype, "Set");
    rt.link(&set, &prototype);
}

fn constructor_call(call: &mut Call<'_>, _: Value, _: &[Value]) -> Completion {
    Err(call.rt.type_error("Set must be called with new"))
}

fn construct(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let set = made(call, Intrinsic::SetPrototype, Class::Set(Box::default()))?;
    add_from(call.rt, &set, &arg(args, 0), "add", false)?;
    Ok(set)
}

fn add(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    rt.keyed_table(&this, true, "add", &arg(args, 0))?
        .set(arg(args, 0), Value::UNDEFINED);
    rt.table_changed(&this);
    Ok(this)
}

fn has(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let table = call.rt.keyed_table(&this, true, "has", &arg(args, 0))?;
    Ok(Value::boolean(table.has(&arg(args, 0))))
}

fn delete(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let deleted = rt
        .keyed_table(&this, true, "delete", &arg(args, 0))?
        .delete(&arg(args, 0));
    rt.table_changed(&this);
    Ok(Value::boolean(deleted))
}

fn clear(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    call.rt.table(&this, true, "clear")?;
    call.rt.clear_table(&this);
    Ok(Value::UNDEFINED)
}

fn size(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    let table = call.rt.table(&this, true, "size")?;
    Ok(super::number(table.len() as f64))
}

fn for_each(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    for_each_of(call, this, args, true)
}

/// ECMA-262's Set Record of the other set: the object, its size, and its `has` and `keys`.
struct Other {
    set: Value,
    size: f64,
    has: Value,
    keys: Value,
}

/// ECMA-262's GetSetRecord.
fn other(rt: &mut Runtime, value: &Value) -> Result<Other, Exception> {
    if !value.is::<JsObject>() {
        return Err(rt.type_error("the other set is not an object"));
    }
    let size = rt.name("size");
    let raw = rt.get_v(value, size.atom())?;
    let number = rt.to_number(&raw)?;
    if number.is_nan() {
        return Err(rt.type_error("the other set's size is not a number"));
    }
    let size = rt.to_integer_or_infinity(&Value::number(number))?;
    if size < 0.0 {
        return Err(rt.range_error("the other set's size is negative"));
    }
    let mut method = |name: &'static str| {
        let key = rt.word(name);
        let method = rt.get_v(value, key.atom())?;
        match rt.is_callable(&method) {
            true => Ok(method),
            false => Err(rt.type_error(&format!("the other set's {name} is not a function"))),
        }
    };
    let has = method("has")?;
    let keys = method("keys")?;
    Ok(Other {
        set: value.clone(),
        size,
        has,
        keys,
    })
}

impl Other {
    /// ECMA-262's GetIteratorFromMethod over `keys`, whose `next` must be a function.
    fn keys(&self, rt: &mut Runtime) -> Result<(Value, Value), Exception> {
        let iterator = rt.call(&self.keys, &self.set, &[])?;
        if !iterator.is::<JsObject>() {
            return Err(rt.type_error("the other set's keys gave no object"));
        }
        let next = rt.word("next");
        let next = rt.get_v(&iterator, next.atom())?;
        if !rt.is_callable(&next) {
            return Err(rt.type_error("the other set's keys iterator has no next function"));
        }
        Ok((iterator, next))
    }

    fn has(&self, rt: &mut Runtime, value: &Value) -> Result<bool, Exception> {
        let found = rt.call(&self.has, &self.set, std::slice::from_ref(value))?;
        Ok(rt.to_boolean(&found))
    }
}

/// The table of `this` as it is now, and its size.
fn this_set(rt: &mut Runtime, this: &Value, method: &str) -> Result<usize, Exception> {
    Ok(rt.table(this, true, method)?.len())
}

/// A new `Set` of `table`'s entries.
fn new_set(rt: &mut Runtime, Building { table, .. }: Building) -> Value {
    let proto = rt.intrinsic(Intrinsic::SetPrototype);
    let set: Value = rt
        .alloc_object(&proto, Vec::new(), Vec::new(), Class::Set(Box::new(table)))
        .into();
    rt.table_changed(&set);
    set
}

/// A table a set method builds while it calls back, counted against the cap: six values an
/// entry.
#[derive(Default)]
struct Building {
    table: Table,
    room: Option<Ref<Room>>,
}

impl Building {
    fn add(&mut self, rt: &mut Runtime, value: Value) -> Result<(), Exception> {
        rt.charge(key_units(&value))?;
        self.table.set(value, Value::UNDEFINED);
        rt.room_for(&mut self.room, 6 * self.table.end() as u64)
    }
}

/// A copy of the entries of the table of `this`.
fn copy(rt: &mut Runtime, this: &Value) -> Result<Building, Exception> {
    let mut copied = Building::default();
    let keys: Vec<Value> = rt
        .table(this, true, "copy")?
        .entries()
        .map(|(key, _)| key.clone())
        .collect();
    rt.charge(keys.len() as u64)?;
    for key in keys {
        copied.add(rt, key)?;
    }
    Ok(copied)
}

/// Each value the other set's `keys` iterator gives, canonical, until `step` says to stop
/// (`Ok(false)`), which closes the iterator.
fn each_key(
    rt: &mut Runtime,
    other: &Other,
    mut step: impl FnMut(&mut Runtime, Value) -> Result<bool, Exception>,
) -> Result<bool, Exception> {
    let (iterator, next) = other.keys(rt)?;
    while let Some(value) = rt.iterator_step(&iterator, &next)? {
        if !step(rt, canonical(value))? {
            rt.iterator_close(&iterator)?;
            return Ok(false);
        }
    }
    Ok(true)
}

/// Each entry of this set by position, entries added meanwhile included, until `step`
/// says to stop (`Ok(false)`).
fn each_entry(
    rt: &mut Runtime,
    this: &Value,
    mut step: impl FnMut(&mut Runtime, Value) -> Result<bool, Exception>,
) -> Result<bool, Exception> {
    rt.walking(this, |rt| {
        let mut position = 0;
        while position < rt.table_end(this) {
            rt.charge(1)?;
            if let Some((key, _)) = rt.table_entry(this, position)
                && !step(rt, key)?
            {
                return Ok(false);
            }
            position += 1;
        }
        Ok(true)
    })
}

fn contains(rt: &mut Runtime, this: &Value, value: &Value) -> Result<bool, Exception> {
    Ok(rt.keyed_table(this, true, "has", value)?.has(value))
}

fn union(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    this_set(rt, &this, "union")?;
    let other = other(rt, &arg(args, 0))?;
    let (iterator, next) = other.keys(rt)?;
    let mut result = copy(rt, &this)?;
    while let Some(value) = rt.iterator_step(&iterator, &next)? {
        result.add(rt, canonical(value))?;
    }
    Ok(new_set(rt, result))
}

fn intersection(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let size = this_set(rt, &this, "intersection")?;
    let other = other(rt, &arg(args, 0))?;
    let mut result = Building::default();
    if size as f64 <= other.size {
        each_entry(rt, &this, |rt, value| {
            if other.has(rt, &value)? {
                result.add(rt, value)?;
            }
            Ok(true)
        })?;
    } else {
        each_key(rt, &other, |rt, value| {
            if contains(rt, &this, &value)? {
                result.add(rt, value)?;
            }
            Ok(true)
        })?;
    }
    Ok(new_set(rt, result))
}

fn difference(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let size = this_set(rt, &this, "difference")?;
    let other = other(rt, &arg(args, 0))?;
    let mut result = copy(rt, &this)?;
    if size as f64 <= other.size {
        each_entry(rt, &this, |rt, value| {
            if other.has(rt, &value)? {
                rt.charge(key_units(&value))?;
                result.table.delete(&value);
            }
            Ok(true)
        })?;
    } else {
        each_key(rt, &other, |rt, value| {
            rt.charge(key_units(&value))?;
            result.table.delete(&value);
            Ok(true)
        })?;
    }
    Ok(new_set(rt, result))
}

fn symmetric_difference(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    this_set(rt, &this, "symmetricDifference")?;
    let other = other(rt, &arg(args, 0))?;
    let (iterator, next) = other.keys(rt)?;
    let mut result = copy(rt, &this)?;
    while let Some(value) = rt.iterator_step(&iterator, &next)? {
        let value = canonical(value);
        rt.charge(key_units(&value))?;
        match contains(rt, &this, &value)? {
            true => {
                result.table.delete(&value);
            }
            false if !result.table.has(&value) => result.add(rt, value)?,
            false => {}
        }
    }
    Ok(new_set(rt, result))
}

fn is_subset_of(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let size = this_set(rt, &this, "isSubsetOf")?;
    let other = other(rt, &arg(args, 0))?;
    if size as f64 > other.size {
        return Ok(Value::boolean(false));
    }
    let all = each_entry(rt, &this, |rt, value| other.has(rt, &value))?;
    Ok(Value::boolean(all))
}

fn is_superset_of(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let size = this_set(rt, &this, "isSupersetOf")?;
    let other = other(rt, &arg(args, 0))?;
    if (size as f64) < other.size {
        return Ok(Value::boolean(false));
    }
    let all = each_key(rt, &other, |rt, value| contains(rt, &this, &value))?;
    Ok(Value::boolean(all))
}

fn is_disjoint_from(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let size = this_set(rt, &this, "isDisjointFrom")?;
    let other = other(rt, &arg(args, 0))?;
    let none = match size as f64 <= other.size {
        true => each_entry(rt, &this, |rt, value| Ok(!other.has(rt, &value)?))?,
        false => each_key(rt, &other, |rt, value| Ok(!contains(rt, &this, &value)?))?,
    };
    Ok(Value::boolean(none))
}
