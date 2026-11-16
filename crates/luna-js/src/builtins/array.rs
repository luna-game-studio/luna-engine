//! `Array` (ECMA-262 clause 23.1): the constructor and its statics, and every method of the
//! prototype. The methods are ECMA-262's generic algorithms over any object with a `length`;
//! a fast array answers their reads and writes from its elements, and anything observable on
//! the way (a getter, a proxy, an element of a prototype) is met where ECMA-262 meets it.
//! `sort` is official QuickJS's: its introspective quicksort with ties broken by position.

use super::{HIDDEN, arg, iterator};
use crate::atom::{Atom, Name};
use crate::heap::{Ref, Value};
use crate::limits::BYTES_PER_UNIT;
use crate::object::{Call, Completion, Descriptor, Flags, JsObject, Object, length_value};
use crate::realm::Intrinsic;
use crate::runtime::{Exception, Room, Runtime};
use crate::string::{JsString, StringBuilder};

/// The longest an array-like may be: 2^53 - 1.
const MAX_LENGTH: u64 = (1 << 53) - 1;

pub(super) fn install(rt: &mut Runtime) {
    let prototype = rt.intrinsic_object(Intrinsic::ArrayPrototype);
    let array = rt.native_constructor("Array", 1, construct, construct, Value::UNDEFINED);
    rt.set_intrinsic(Intrinsic::Array, array.clone().into());
    rt.methods(
        &array,
        &[("isArray", 1, is_array), ("from", 1, from), ("of", 0, of)],
    );
    let species = rt.native_function("get [Symbol.species]", 0, this_value, Value::UNDEFINED);
    let accessor = Descriptor::accessor(species.into(), Value::UNDEFINED, Flags::CONFIGURABLE);
    let defined = rt.define_own_property(&array, &Name::fixed(Atom::SYMBOL_SPECIES), &accessor);
    debug_assert!(matches!(defined, Ok(true)));
    rt.methods(
        &prototype,
        &[
            ("at", 1, at),
            ("with", 2, with),
            ("concat", 1, concat),
            ("every", 1, every),
            ("some", 1, some),
            ("forEach", 1, for_each),
            ("map", 1, map),
            ("filter", 1, filter),
            ("reduce", 1, reduce),
            ("reduceRight", 1, reduce_right),
            ("fill", 1, fill),
            ("find", 1, find),
            ("findIndex", 1, find_index),
            ("findLast", 1, find_last),
            ("findLastIndex", 1, find_last_index),
            ("indexOf", 1, index_of),
            ("lastIndexOf", 1, last_index_of),
            ("includes", 1, includes),
            ("join", 1, join),
            ("toString", 0, to_string),
            ("toLocaleString", 0, to_locale_string),
            ("pop", 0, pop),
            ("push", 1, push),
            ("shift", 0, shift),
            ("unshift", 1, unshift),
            ("reverse", 0, reverse),
            ("toReversed", 0, to_reversed),
            ("sort", 1, sort),
            ("toSorted", 1, to_sorted),
            ("slice", 2, slice),
            ("splice", 2, splice),
            ("toSpliced", 2, to_spliced),
            ("copyWithin", 2, copy_within),
            ("flatMap", 1, flat_map),
            ("flat", 0, flat),
        ],
    );
    let values = rt.method(&prototype, "values", 0, iterator::array_values);
    rt.set_intrinsic(Intrinsic::ArrayPrototypeValues, values.clone().into());
    rt.define(
        &prototype,
        &Name::fixed(Atom::SYMBOL_ITERATOR),
        values.into(),
        HIDDEN,
    );
    rt.methods(
        &prototype,
        &[
            ("keys", 0, iterator::array_keys),
            ("entries", 0, iterator::array_entries),
        ],
    );
    let unscopables = rt.object_with_proto(&Value::NULL);
    for name in [
        "at",
        "copyWithin",
        "entries",
        "fill",
        "find",
        "findIndex",
        "findLast",
        "findLastIndex",
        "flat",
        "flatMap",
        "includes",
        "keys",
        "toReversed",
        "toSorted",
        "toSpliced",
        "values",
    ] {
        let key = rt.name(name);
        rt.define(&unscopables, &key, Value::boolean(true), Flags::ALL);
    }
    let key = Name::fixed(Atom::SYMBOL_UNSCOPABLES);
    rt.define(&prototype, &key, unscopables.into(), Flags::CONFIGURABLE);
    rt.link(&array, &prototype);
}

/// `index` as a Number value.
fn index_value(index: u64) -> Value {
    match u32::try_from(index) {
        Ok(index) => length_value(index),
        Err(_) => Value::number(index as f64),
    }
}

/// ECMA-262's SameValueZero.
pub(crate) fn same_value_zero(rt: &mut Runtime, a: &Value, b: &Value) -> bool {
    let nan = |value: &Value| value.as_number().is_some_and(f64::is_nan);
    rt.strictly_equal(a, b) || (nan(a) && nan(b))
}

impl Runtime {
    /// Whether `object` has the property `index`: HasProperty.
    pub(crate) fn has_index(&mut self, object: &Object, index: u64) -> Result<bool, Exception> {
        let key = self.index_key(index);
        self.has_property(object, key.atom())
    }

    /// `object[index] = value`, throwing where the assignment is refused.
    pub(crate) fn set_index(
        &mut self,
        object: &Object,
        index: u64,
        value: Value,
    ) -> Result<(), Exception> {
        let key = self.index_key(index);
        self.set_v(&object.clone().into(), &key, value, true)
    }

    /// DeletePropertyOrThrow of the property `index`.
    pub(crate) fn delete_index(&mut self, object: &Object, index: u64) -> Result<(), Exception> {
        let key = self.index_key(index);
        if self.delete(object, key.atom())? {
            return Ok(());
        }
        let message = format!("cannot delete property '{}'", self.describe(key.atom()));
        Err(self.type_error(&message))
    }

    /// CreateDataPropertyOrThrow of the property `index`.
    pub(crate) fn create_index(
        &mut self,
        object: &Object,
        index: u64,
        value: Value,
    ) -> Result<(), Exception> {
        let key = self.index_key(index);
        self.create_data_property(object, &key, value)
    }

    /// `object.length = length`, throwing where the assignment is refused.
    pub(crate) fn set_length(&mut self, object: &Object, length: u64) -> Result<(), Exception> {
        let key = Name::fixed(Atom::LENGTH);
        self.set_v(&object.clone().into(), &key, index_value(length), true)
    }

    /// ECMA-262's ArrayCreate: an array of `length` holes, a `RangeError` past 2^32 - 1.
    pub(crate) fn array_create(&mut self, length: u64) -> Result<Object, Exception> {
        if length > u64::from(u32::MAX) {
            return Err(self.range_error("Invalid array length"));
        }
        let array = self.new_array(Vec::new());
        if length > 0 {
            self.set_length(&array, length)?;
        }
        Ok(array)
    }

    /// ECMA-262's ArraySpeciesCreate: an array, or what the `constructor` of `original`
    /// names as its species makes, for `length` elements.
    pub(crate) fn array_species_create(
        &mut self,
        original: &Object,
        length: u64,
    ) -> Result<Object, Exception> {
        if !self.is_array(&original.clone().into())? {
            return self.array_create(length);
        }
        let mut constructor = self.get(original, Atom::CONSTRUCTOR, &original.clone().into())?;
        if self.is_constructor(&constructor)
            && let Some(realm) = self.function_realm(&constructor)?
            && !Ref::ptr_eq(&realm, &self.realm())
            && self.heap.get(&realm).intrinsic(Intrinsic::Array).bits() == constructor.bits()
        {
            // Another realm's `Array` makes an array of this one.
            constructor = Value::UNDEFINED;
        }
        if constructor.is::<JsObject>() {
            constructor = self.get_v(&constructor, Atom::SYMBOL_SPECIES)?;
            if constructor.is_null() {
                constructor = Value::UNDEFINED;
            }
        }
        if constructor.is_undefined() {
            return self.array_create(length);
        }
        if !self.is_constructor(&constructor) {
            return Err(self.type_error("the array's species is not a constructor"));
        }
        let made = self.construct(&constructor, &[index_value(length)], &constructor)?;
        made.to_ref::<JsObject>()
            .ok_or_else(|| self.type_error("the array's species made no object"))
    }

    /// The function `value` is, or a `TypeError` naming the method that needs one.
    fn callback(&mut self, value: &Value, method: &str) -> Result<(), Exception> {
        match self.is_callable(value) {
            true => Ok(()),
            false => {
                let message = format!("Array.prototype.{method} needs a function");
                Err(self.type_error(&message))
            }
        }
    }

    /// ToIntegerOrInfinity of `value` as a position in a list of `length`: from its end when
    /// negative, clamped to `0..=length`.
    fn relative(&mut self, value: &Value, length: u64) -> Result<u64, Exception> {
        let relative = self.to_integer_or_infinity(value)?;
        Ok(match relative < 0.0 {
            true => (length as f64 + relative).max(0.0) as u64,
            false => relative.min(length as f64) as u64,
        })
    }

    /// Room under the cap for `count` values of a list that grows, taken in steps of 4,096.
    pub(crate) fn room_for(
        &mut self,
        room: &mut Option<Ref<Room>>,
        count: u64,
    ) -> Result<(), Exception> {
        let need = count.saturating_mul(Room::VALUE);
        if room.as_ref().is_none_or(|room| room.bytes() < need) {
            drop(room.take());
            *room = Some(self.room(need + 4096 * Room::VALUE)?);
        }
        Ok(())
    }
}

/// The object and the length of `this`: ToObject, then LengthOfArrayLike.
fn receiver(rt: &mut Runtime, this: &Value) -> Result<(Object, u64), Exception> {
    let object = rt.to_object(this)?;
    let length = rt.length_of(&object)?;
    Ok((object, length))
}

/// `Array(...)` and `new Array(...)`: an array of the length a single number gives, or of
/// the arguments.
fn construct(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let new_target = match call.new_target.is_undefined() {
        true => rt.heap.get(&call.realm).intrinsic(Intrinsic::Array),
        false => call.new_target.clone(),
    };
    let proto = rt.prototype_from_constructor(&new_target, Intrinsic::ArrayPrototype)?;
    let (elements, length) = match args {
        [length] if length.as_number().is_some() => (Vec::new(), length.clone()),
        _ => (args.to_vec(), Value::UNDEFINED),
    };
    let array = rt.array_with_proto(&proto, elements);
    if let Some(number) = length.as_number() {
        if f64::from(luna_js_num::to_uint32(number)) != number {
            return Err(rt.range_error("Invalid array length"));
        }
        rt.set_v(
            &array.clone().into(),
            &Name::fixed(Atom::LENGTH),
            length,
            true,
        )?;
    }
    Ok(array.into())
}

fn this_value(_: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    Ok(this)
}

fn is_array(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    Ok(Value::boolean(call.rt.is_array(&arg(args, 0))?))
}

/// What `Array.from` and `Array.of` make: `new C(...length)` when `this` is a constructor,
/// else an array.
fn made_by(rt: &mut Runtime, this: &Value, length: Option<u64>) -> Result<Object, Exception> {
    if !rt.is_constructor(this) {
        return rt.array_create(length.unwrap_or(0));
    }
    let args: Vec<Value> = length.map(index_value).into_iter().collect();
    let made = rt.construct(this, &args, this)?;
    made.to_ref::<JsObject>()
        .ok_or_else(|| rt.type_error("the constructor made no object"))
}

/// `Array.from(items, mapfn, thisArg)`.
fn from(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let (items, map, this_arg) = (arg(args, 0), arg(args, 1), arg(args, 2));
    let mapping = !map.is_undefined();
    if mapping && !rt.is_callable(&map) {
        return Err(rt.type_error("Array.from needs a function to map with"));
    }
    if let Some(method) = rt.get_method(&items, Atom::SYMBOL_ITERATOR)? {
        let array = made_by(rt, &this, None)?;
        let (iterator, next) = rt.iterator_from_method(&items, &method)?;
        let mut index = 0;
        loop {
            if index >= MAX_LENGTH {
                let error = rt.type_error("the array would be longer than 2^53 - 1");
                rt.iterator_close_quietly(&iterator)?;
                return Err(error);
            }
            let Some(value) = rt.iterator_step(&iterator, &next)? else {
                rt.set_length(&array, index)?;
                return Ok(array.into());
            };
            let stored = match mapping {
                true => rt.call(&map, &this_arg, &[value, index_value(index)]),
                false => Ok(value),
            }
            .and_then(|value| rt.create_index(&array, index, value));
            if let Err(error) = stored {
                if error.terminated.is_none() {
                    rt.iterator_close_quietly(&iterator)?;
                }
                return Err(error);
            }
            index += 1;
        }
    }
    let (like, length) = receiver(rt, &items)?;
    let array = made_by(rt, &this, Some(length))?;
    for index in 0..length {
        rt.charge(1)?;
        let mut value = rt.element(&like, index)?;
        if mapping {
            value = rt.call(&map, &this_arg, &[value, index_value(index)])?;
        }
        rt.create_index(&array, index, value)?;
    }
    rt.set_length(&array, length)?;
    Ok(array.into())
}

/// `Array.of(...items)`.
fn of(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let array = made_by(rt, &this, Some(args.len() as u64))?;
    for (index, value) in (0..).zip(args) {
        rt.charge(1)?;
        rt.create_index(&array, index, value.clone())?;
    }
    rt.set_length(&array, args.len() as u64)?;
    Ok(array.into())
}

fn at(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let (object, length) = receiver(rt, &this)?;
    let relative = rt.to_integer_or_infinity(&arg(args, 0))?;
    let index = match relative < 0.0 {
        true => length as f64 + relative,
        false => relative,
    };
    if index < 0.0 || index >= length as f64 {
        return Ok(Value::UNDEFINED);
    }
    rt.element(&object, index as u64)
}

fn with(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let (object, length) = receiver(rt, &this)?;
    let relative = rt.to_integer_or_infinity(&arg(args, 0))?;
    let index = match relative < 0.0 {
        true => length as f64 + relative,
        false => relative,
    };
    if index < 0.0 || index >= length as f64 {
        return Err(rt.range_error("Array.prototype.with's index is out of range"));
    }
    let array = rt.array_create(length)?;
    for at in 0..length {
        rt.charge(1)?;
        let value = match at == index as u64 {
            true => arg(args, 1),
            false => rt.element(&object, at)?,
        };
        rt.create_index(&array, at, value)?;
    }
    Ok(array.into())
}

/// ECMA-262's IsConcatSpreadable.
fn spreadable(rt: &mut Runtime, value: &Value) -> Result<bool, Exception> {
    if !value.is::<JsObject>() {
        return Ok(false);
    }
    let spread = rt.get_v(value, Atom::SYMBOL_IS_CONCAT_SPREADABLE)?;
    match spread.is_undefined() {
        true => rt.is_array(value),
        false => Ok(rt.to_boolean(&spread)),
    }
}

fn concat(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let object = rt.to_object(&this)?;
    let array = rt.array_species_create(&object, 0)?;
    let mut count: u64 = 0;
    let too_long = |rt: &mut Runtime| rt.type_error("the array would be longer than 2^53 - 1");
    for item in std::iter::once(Value::from(object)).chain(args.iter().cloned()) {
        if !spreadable(rt, &item)? {
            if count >= MAX_LENGTH {
                return Err(too_long(rt));
            }
            rt.create_index(&array, count, item)?;
            count += 1;
            continue;
        }
        let source = item
            .to_ref::<JsObject>()
            .expect("a spreadable value is an object");
        let length = rt.length_of(&source)?;
        if count + length > MAX_LENGTH {
            return Err(too_long(rt));
        }
        for index in 0..length {
            rt.charge(1)?;
            if rt.has_index(&source, index)? {
                let value = rt.element(&source, index)?;
                rt.create_index(&array, count, value)?;
            }
            count += 1;
        }
    }
    rt.set_length(&array, count)?;
    Ok(array.into())
}

/// What `every`, `some`, `forEach`, `map` and `filter` do with what the callback gives.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Walk {
    Every,
    Some,
    ForEach,
    Map,
    Filter,
}

fn walk(call: &mut Call<'_>, this: Value, args: &[Value], how: Walk) -> Completion {
    let rt = &mut *call.rt;
    let (object, length) = receiver(rt, &this)?;
    let (callback, this_arg) = (arg(args, 0), arg(args, 1));
    let name = match how {
        Walk::Every => "every",
        Walk::Some => "some",
        Walk::ForEach => "forEach",
        Walk::Map => "map",
        Walk::Filter => "filter",
    };
    rt.callback(&callback, name)?;
    let made = match how {
        Walk::Map => Some(rt.array_species_create(&object, length)?),
        Walk::Filter => Some(rt.array_species_create(&object, 0)?),
        _ => None,
    };
    let mut kept = 0;
    let receiver: Value = object.clone().into();
    for index in 0..length {
        rt.charge(1)?;
        if !rt.has_index(&object, index)? {
            continue;
        }
        let value = rt.element(&object, index)?;
        let args = [value.clone(), index_value(index), receiver.clone()];
        let result = rt.call(&callback, &this_arg, &args)?;
        match how {
            Walk::Every if !rt.to_boolean(&result) => return Ok(Value::boolean(false)),
            Walk::Some if rt.to_boolean(&result) => return Ok(Value::boolean(true)),
            Walk::Map => rt.create_index(made.as_ref().expect("map's array"), index, result)?,
            Walk::Filter if rt.to_boolean(&result) => {
                rt.create_index(made.as_ref().expect("filter's array"), kept, value)?;
                kept += 1;
            }
            _ => {}
        }
    }
    Ok(match how {
        Walk::Every => Value::boolean(true),
        Walk::Some => Value::boolean(false),
        Walk::ForEach => Value::UNDEFINED,
        Walk::Map | Walk::Filter => made.expect("an array was made").into(),
    })
}

fn every(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    walk(call, this, args, Walk::Every)
}

fn some(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    walk(call, this, args, Walk::Some)
}

fn for_each(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    walk(call, this, args, Walk::ForEach)
}

fn map(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    walk(call, this, args, Walk::Map)
}

fn filter(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    walk(call, this, args, Walk::Filter)
}

fn reduce_either(call: &mut Call<'_>, this: Value, args: &[Value], right: bool) -> Completion {
    let rt = &mut *call.rt;
    let (object, length) = receiver(rt, &this)?;
    let callback = arg(args, 0);
    rt.callback(&callback, if right { "reduceRight" } else { "reduce" })?;
    let at = |step: u64| if right { length - 1 - step } else { step };
    let mut step = 0;
    let mut accumulator = match args.get(1) {
        Some(initial) => initial.clone(),
        None => loop {
            if step == length {
                return Err(rt.type_error("reduce of an empty array with no initial value"));
            }
            rt.charge(1)?;
            let index = at(step);
            step += 1;
            if rt.has_index(&object, index)? {
                break rt.element(&object, index)?;
            }
        },
    };
    let receiver: Value = object.clone().into();
    while step < length {
        rt.charge(1)?;
        let index = at(step);
        step += 1;
        if rt.has_index(&object, index)? {
            let value = rt.element(&object, index)?;
            let args = [accumulator, value, index_value(index), receiver.clone()];
            accumulator = rt.call(&callback, &Value::UNDEFINED, &args)?;
        }
    }
    Ok(accumulator)
}

fn reduce(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    reduce_either(call, this, args, false)
}

fn reduce_right(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    reduce_either(call, this, args, true)
}

fn fill(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let (object, length) = receiver(rt, &this)?;
    let start = rt.relative(&arg(args, 1), length)?;
    let end = match arg(args, 2) {
        end if end.is_undefined() => length,
        end => rt.relative(&end, length)?,
    };
    for index in start..end {
        rt.charge(1)?;
        rt.set_index(&object, index, arg(args, 0))?;
    }
    Ok(object.into())
}

/// What `find` and its kin give: the value or its index, from the start or from the end.
fn find_either(
    call: &mut Call<'_>,
    this: Value,
    args: &[Value],
    last: bool,
    index: bool,
) -> Completion {
    let rt = &mut *call.rt;
    let (object, length) = receiver(rt, &this)?;
    let (predicate, this_arg) = (arg(args, 0), arg(args, 1));
    rt.callback(&predicate, "find")?;
    let receiver: Value = object.clone().into();
    for step in 0..length {
        rt.charge(1)?;
        let at = if last { length - 1 - step } else { step };
        let value = rt.element(&object, at)?;
        let args = [value.clone(), index_value(at), receiver.clone()];
        let found = rt.call(&predicate, &this_arg, &args)?;
        if rt.to_boolean(&found) {
            return Ok(if index { index_value(at) } else { value });
        }
    }
    Ok(if index {
        Value::int32(-1)
    } else {
        Value::UNDEFINED
    })
}

fn find(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    find_either(call, this, args, false, false)
}

fn find_index(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    find_either(call, this, args, false, true)
}

fn find_last(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    find_either(call, this, args, true, false)
}

fn find_last_index(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    find_either(call, this, args, true, true)
}

fn index_of(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let (object, length) = receiver(rt, &this)?;
    if length == 0 {
        return Ok(Value::int32(-1));
    }
    let start = rt.relative(&arg(args, 1), length)?;
    let wanted = arg(args, 0);
    for index in start..length {
        rt.charge(1)?;
        if rt.has_index(&object, index)? {
            let value = rt.element(&object, index)?;
            if rt.strictly_equal(&value, &wanted) {
                return Ok(index_value(index));
            }
        }
    }
    Ok(Value::int32(-1))
}

fn last_index_of(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let (object, length) = receiver(rt, &this)?;
    if length == 0 {
        return Ok(Value::int32(-1));
    }
    let from = match args.get(1) {
        Some(from) => rt.to_integer_or_infinity(from)?,
        None => length as f64 - 1.0,
    };
    let start = match from < 0.0 {
        true => length as f64 + from,
        false => from.min(length as f64 - 1.0),
    };
    if start < 0.0 {
        return Ok(Value::int32(-1));
    }
    let wanted = arg(args, 0);
    for index in (0..=start as u64).rev() {
        rt.charge(1)?;
        if rt.has_index(&object, index)? {
            let value = rt.element(&object, index)?;
            if rt.strictly_equal(&value, &wanted) {
                return Ok(index_value(index));
            }
        }
    }
    Ok(Value::int32(-1))
}

fn includes(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let (object, length) = receiver(rt, &this)?;
    if length == 0 {
        return Ok(Value::boolean(false));
    }
    let start = rt.relative(&arg(args, 1), length)?;
    let wanted = arg(args, 0);
    for index in start..length {
        rt.charge(1)?;
        let value = rt.element(&object, index)?;
        if same_value_zero(rt, &value, &wanted) {
            return Ok(Value::boolean(true));
        }
    }
    Ok(Value::boolean(false))
}

fn join(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let object = rt.to_object(&this)?;
    let length = rt.length_of(&object)?;
    let separator = match arg(args, 0) {
        separator if separator.is_undefined() => rt.string(","),
        separator => rt.to_string(&separator)?,
    };
    joined(rt, &object, length, &separator, None)
}

/// `Array.prototype.toLocaleString(locales, options)`: each element's `toLocaleString`,
/// given the locales and the options with the feature `intl` (ECMA-402) and nothing without
/// it (ECMA-262), joined by commas.
fn to_locale_string(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let object = rt.to_object(&this)?;
    let length = rt.length_of(&object)?;
    let separator = rt.string(",");
    let given: &[Value] = match cfg!(feature = "intl") {
        true => &[arg(args, 0), arg(args, 1)],
        false => &[],
    };
    joined(rt, &object, length, &separator, Some(given))
}

/// The elements of `object` as strings joined by `separator`, an element that is
/// `undefined` or `null` as the empty string; each converted by its `toLocaleString` called
/// with `locale_args` when they are given.
pub(super) fn joined(
    rt: &mut Runtime,
    object: &Object,
    length: u64,
    separator: &JsString,
    locale_args: Option<&[Value]>,
) -> Completion {
    let mut joined = StringBuilder::new();
    // The string being made stays counted against the cap while elements' `toString` run,
    // in steps of 64 KiB.
    let mut room: Option<Ref<Room>> = None;
    let mut append = |rt: &mut Runtime, piece: &JsString| {
        let latin1 = joined.is_latin1() && piece.is_latin1();
        let bytes = rt.string_room(joined.len() + piece.len(), latin1)?;
        rt.charge(bytes.saturating_sub(joined.len() as u64) / BYTES_PER_UNIT)?;
        if room.as_ref().is_none_or(|room| room.bytes() < bytes) {
            drop(room.take());
            room = Some(rt.room(bytes + (64 << 10))?);
        }
        joined.push_string(piece);
        Ok::<_, Exception>(())
    };
    for index in 0..length {
        rt.charge(1)?;
        if index > 0 {
            append(rt, separator)?;
        }
        let element = rt.element(object, index)?;
        if !element.is_undefined() && !element.is_null() {
            let element = match locale_args {
                Some(args) => {
                    let key = rt.name("toLocaleString");
                    let method = rt.get_v(&element, key.atom())?;
                    rt.call(&method, &element, args)?
                }
                None => element,
            };
            let piece = rt.to_string(&element)?;
            append(rt, &piece)?;
        }
    }
    drop(room);
    Ok(joined.finish(&mut rt.heap).into())
}

/// `Array.prototype.toString()`: what the array's `join` gives, or what an object without
/// one reads as.
fn to_string(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    let object = call.rt.to_object(&this)?;
    let receiver: Value = object.clone().into();
    let key = call.rt.name("join");
    let join = call.rt.get(&object, key.atom(), &receiver)?;
    match call.rt.is_callable(&join) {
        true => call.rt.call(&join, &receiver, &[]),
        false => super::object::to_string(call, receiver, &[]),
    }
}

fn pop(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let (object, length) = receiver(rt, &this)?;
    if length == 0 {
        rt.set_length(&object, 0)?;
        return Ok(Value::UNDEFINED);
    }
    let value = rt.element(&object, length - 1)?;
    rt.delete_index(&object, length - 1)?;
    rt.set_length(&object, length - 1)?;
    Ok(value)
}

fn push(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let (object, mut length) = receiver(rt, &this)?;
    if length + args.len() as u64 > MAX_LENGTH {
        return Err(rt.type_error("the array would be longer than 2^53 - 1"));
    }
    for value in args {
        rt.charge(1)?;
        rt.set_index(&object, length, value.clone())?;
        length += 1;
    }
    rt.set_length(&object, length)?;
    Ok(index_value(length))
}

/// Moves the element `from` to `to`, or deletes `to` when `from` is a hole.
fn move_element(rt: &mut Runtime, object: &Object, from: u64, to: u64) -> Result<(), Exception> {
    rt.charge(1)?;
    match rt.has_index(object, from)? {
        true => {
            let value = rt.element(object, from)?;
            rt.set_index(object, to, value)
        }
        false => rt.delete_index(object, to),
    }
}

fn shift(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let (object, length) = receiver(rt, &this)?;
    if length == 0 {
        rt.set_length(&object, 0)?;
        return Ok(Value::UNDEFINED);
    }
    let first = rt.element(&object, 0)?;
    for index in 1..length {
        move_element(rt, &object, index, index - 1)?;
    }
    rt.delete_index(&object, length - 1)?;
    rt.set_length(&object, length - 1)?;
    Ok(first)
}

fn unshift(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let (object, length) = receiver(rt, &this)?;
    let count = args.len() as u64;
    if count > 0 {
        if length + count > MAX_LENGTH {
            return Err(rt.type_error("the array would be longer than 2^53 - 1"));
        }
        for index in (0..length).rev() {
            move_element(rt, &object, index, index + count)?;
        }
        for (index, value) in (0..).zip(args) {
            rt.charge(1)?;
            rt.set_index(&object, index, value.clone())?;
        }
    }
    rt.set_length(&object, length + count)?;
    Ok(index_value(length + count))
}

fn reverse(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let (object, length) = receiver(rt, &this)?;
    for lower in 0..length / 2 {
        rt.charge(1)?;
        let upper = length - 1 - lower;
        let lower_exists = rt.has_index(&object, lower)?;
        let lower_value = match lower_exists {
            true => rt.element(&object, lower)?,
            false => Value::UNDEFINED,
        };
        let upper_exists = rt.has_index(&object, upper)?;
        let upper_value = match upper_exists {
            true => rt.element(&object, upper)?,
            false => Value::UNDEFINED,
        };
        match (lower_exists, upper_exists) {
            (true, true) => {
                rt.set_index(&object, lower, upper_value)?;
                rt.set_index(&object, upper, lower_value)?;
            }
            (false, true) => {
                rt.set_index(&object, lower, upper_value)?;
                rt.delete_index(&object, upper)?;
            }
            (true, false) => {
                rt.delete_index(&object, lower)?;
                rt.set_index(&object, upper, lower_value)?;
            }
            (false, false) => {}
        }
    }
    Ok(object.into())
}

fn to_reversed(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let (object, length) = receiver(rt, &this)?;
    let array = rt.array_create(length)?;
    for index in 0..length {
        rt.charge(1)?;
        let value = rt.element(&object, length - 1 - index)?;
        rt.create_index(&array, index, value)?;
    }
    Ok(array.into())
}

/// A value being sorted: the value, its string once the default comparison has made it, and
/// its index, which breaks ties.
struct Slot {
    value: Value,
    text: Option<JsString>,
    position: u64,
}

/// The comparison of a sort: the comparator, if one was given, and the first exception it
/// or a conversion threw, after which every comparison is equal.
struct Comparison {
    comparator: Option<Value>,
    thrown: Option<Exception>,
}

impl Comparison {
    /// Official QuickJS's: the sign of what the comparator gives, or the order of the two
    /// values' strings, and then of their positions.
    fn compare(&mut self, rt: &mut Runtime, slots: &mut [Slot], a: usize, b: usize) -> i32 {
        if self.thrown.is_some() {
            return 0;
        }
        match self.order(rt, slots, a, b) {
            Ok(0) => {
                (slots[a].position > slots[b].position) as i32
                    - (slots[a].position < slots[b].position) as i32
            }
            Ok(order) => order,
            Err(exception) => {
                self.thrown = Some(exception);
                0
            }
        }
    }

    fn order(
        &mut self,
        rt: &mut Runtime,
        slots: &mut [Slot],
        a: usize,
        b: usize,
    ) -> Result<i32, Exception> {
        rt.charge(1)?;
        if let Some(comparator) = &self.comparator {
            let args = [slots[a].value.clone(), slots[b].value.clone()];
            let result = rt.call(comparator, &Value::UNDEFINED, &args)?;
            let number = match result.as_int32() {
                Some(int) => f64::from(int),
                None => rt.to_number(&result)?,
            };
            return Ok((number > 0.0) as i32 - (number < 0.0) as i32);
        }
        for index in [a, b] {
            if slots[index].text.is_none() {
                let text = rt.to_string(&slots[index].value)?;
                slots[index].text = Some(text);
            }
        }
        let (x, y) = (&slots[a].text, &slots[b].text);
        let (x, y) = (x.as_ref().expect("a text"), y.as_ref().expect("a text"));
        rt.owed += x.comparison_units(y, true);
        Ok(match x.cmp(y) {
            std::cmp::Ordering::Less => -1,
            std::cmp::Ordering::Equal => 0,
            std::cmp::Ordering::Greater => 1,
        })
    }
}

/// Official QuickJS's `rqsort` (cutils.c), over indices: a quicksort that takes the median
/// of the elements at a quarter, a half and three quarters as its pivot, partitions in three
/// ways, sorts parts of six or fewer by insertion, and turns to heapsort past depth 50.
pub(super) fn rqsort<T>(slots: &mut [T], cmp: &mut dyn FnMut(&mut [T], usize, usize) -> i32) {
    let count = slots.len();
    if count < 2 {
        return;
    }
    let mut stack = vec![(0usize, count, 0u32)];
    while let Some((mut base, mut count, mut depth)) = stack.pop() {
        while count > 6 {
            depth += 1;
            if depth > 50 {
                heapsort(slots, base, count, cmp);
                count = 0;
                break;
            }
            let quarter = count >> 2;
            let (a, b, c) = (base + quarter, base + 2 * quarter, base + 3 * quarter);
            let median = match cmp(slots, a, b) < 0 {
                true if cmp(slots, b, c) < 0 => b,
                true if cmp(slots, a, c) < 0 => c,
                true => a,
                false if cmp(slots, b, c) > 0 => b,
                false if cmp(slots, a, c) < 0 => a,
                false => c,
            };
            slots.swap(base, median);
            let (mut i, mut lt) = (1, 1);
            let (mut pi, mut plt) = (base + 1, base + 1);
            let mut gt = count;
            let top = base + count;
            let (mut pj, mut pgt) = (top, top);
            loop {
                while pi < pj {
                    let c = cmp(slots, base, pi);
                    if c < 0 {
                        break;
                    }
                    if c == 0 {
                        slots.swap(plt, pi);
                        lt += 1;
                        plt += 1;
                    }
                    i += 1;
                    pi += 1;
                }
                loop {
                    pj -= 1;
                    if pi >= pj {
                        break;
                    }
                    let c = cmp(slots, base, pj);
                    if c > 0 {
                        break;
                    }
                    if c == 0 {
                        gt -= 1;
                        pgt -= 1;
                        slots.swap(pgt, pj);
                    }
                }
                if pi >= pj {
                    break;
                }
                slots.swap(pi, pj);
                i += 1;
                pi += 1;
            }
            // The elements equal to the pivot move from both ends to the middle.
            let span = (plt - base).min(pi - plt);
            lt = i - lt;
            for k in 0..span {
                slots.swap(base + k, pi - span + k);
            }
            let span2 = pgt - pi;
            let span = (top - pgt).min(span2);
            pgt = top - span2;
            gt = count - (gt - i);
            for k in 0..span {
                slots.swap(pi + k, top - span + k);
            }
            // The larger part waits on the stack.
            if lt > count - gt {
                stack.push((base, lt, depth));
                base = pgt;
                count -= gt;
            } else {
                stack.push((pgt, count - gt, depth));
                count = lt;
            }
        }
        for pi in base + 1..base + count {
            let mut pj = pi;
            while pj > base && cmp(slots, pj - 1, pj) > 0 {
                slots.swap(pj, pj - 1);
                pj -= 1;
            }
        }
    }
}

/// Official QuickJS's `heapsortx` of the `count` slots from `base`.
fn heapsort<T>(
    slots: &mut [T],
    base: usize,
    count: usize,
    cmp: &mut dyn FnMut(&mut [T], usize, usize) -> i32,
) {
    if count < 2 {
        return;
    }
    let sift = |slots: &mut [T],
                cmp: &mut dyn FnMut(&mut [T], usize, usize) -> i32,
                mut r: usize,
                end: usize| {
        loop {
            let mut c = r * 2 + 1;
            if c >= end {
                break;
            }
            if c < end - 1 && cmp(slots, base + c, base + c + 1) <= 0 {
                c += 1;
            }
            if cmp(slots, base + r, base + c) > 0 {
                break;
            }
            slots.swap(base + r, base + c);
            r = c;
        }
    };
    for i in (0..count / 2).rev() {
        sift(slots, cmp, i, count);
    }
    for i in (1..count).rev() {
        slots.swap(base, base + i);
        sift(slots, cmp, 0, i);
    }
}

/// The values of `object` below `length` sorted as `sort` sorts them, then as many
/// `undefined`s as it has; holes left out unless `holes_too`, which reads them as
/// `undefined`.
fn sorted(
    rt: &mut Runtime,
    object: &Object,
    length: u64,
    comparator: Option<Value>,
    holes_too: bool,
) -> Result<(Vec<Value>, u64), Exception> {
    let mut slots = Vec::new();
    let mut room = None;
    let mut undefined = 0;
    for position in 0..length {
        rt.charge(1)?;
        if !holes_too && !rt.has_index(object, position)? {
            continue;
        }
        let value = rt.element(object, position)?;
        if value.is_undefined() {
            undefined += 1;
            continue;
        }
        rt.room_for(&mut room, slots.len() as u64 + 1)?;
        slots.push(Slot {
            value,
            text: None,
            position,
        });
    }
    let mut comparison = Comparison {
        comparator,
        thrown: None,
    };
    rqsort(&mut slots, &mut |slots, a, b| {
        comparison.compare(rt, slots, a, b)
    });
    if let Some(thrown) = comparison.thrown {
        return Err(thrown);
    }
    Ok((
        slots.into_iter().map(|slot| slot.value).collect(),
        undefined,
    ))
}

/// The comparator of `sort` and `toSorted`: `undefined` or a function.
fn comparator(rt: &mut Runtime, value: Value) -> Result<Option<Value>, Exception> {
    match value.is_undefined() {
        true => Ok(None),
        false if rt.is_callable(&value) => Ok(Some(value)),
        false => Err(rt.type_error("the comparator is not a function")),
    }
}

fn sort(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let comparator = comparator(rt, arg(args, 0))?;
    let (object, length) = receiver(rt, &this)?;
    let (values, undefined) = sorted(rt, &object, length, comparator, false)?;
    let mut index = 0;
    for value in values {
        rt.charge(1)?;
        rt.set_index(&object, index, value)?;
        index += 1;
    }
    for _ in 0..undefined {
        rt.charge(1)?;
        rt.set_index(&object, index, Value::UNDEFINED)?;
        index += 1;
    }
    for hole in index..length {
        rt.charge(1)?;
        rt.delete_index(&object, hole)?;
    }
    Ok(object.into())
}

fn to_sorted(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let comparator = comparator(rt, arg(args, 0))?;
    let (object, length) = receiver(rt, &this)?;
    let array = rt.array_create(length)?;
    let (values, undefined) = sorted(rt, &object, length, comparator, true)?;
    let undefineds = (0..undefined).map(|_| Value::UNDEFINED);
    for (index, value) in (0..).zip(values.into_iter().chain(undefineds)) {
        rt.charge(1)?;
        rt.create_index(&array, index, value)?;
    }
    Ok(array.into())
}

fn slice(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let (object, length) = receiver(rt, &this)?;
    let start = rt.relative(&arg(args, 0), length)?;
    let end = match arg(args, 1) {
        end if end.is_undefined() => length,
        end => rt.relative(&end, length)?,
    };
    let count = end.saturating_sub(start);
    let array = rt.array_species_create(&object, count)?;
    let mut made = 0;
    for index in start..end {
        rt.charge(1)?;
        if rt.has_index(&object, index)? {
            let value = rt.element(&object, index)?;
            rt.create_index(&array, made, value)?;
        }
        made += 1;
    }
    rt.set_length(&array, made)?;
    Ok(array.into())
}

/// Where `splice` and `toSpliced` start and how many they take out: the first argument, and
/// the second, or the rest of the list without one, or none without either.
fn span(rt: &mut Runtime, args: &[Value], length: u64) -> Result<(u64, u64), Exception> {
    let start = rt.relative(&arg(args, 0), length)?;
    let count = match args.len() {
        0 => 0,
        1 => length - start,
        _ => {
            let count = rt.to_integer_or_infinity(&args[1])?;
            count.clamp(0.0, (length - start) as f64) as u64
        }
    };
    Ok((start, count))
}

fn splice(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let (object, length) = receiver(rt, &this)?;
    let (start, deleted) = span(rt, args, length)?;
    let items = args.get(2..).unwrap_or_default();
    let added = items.len() as u64;
    if length + added - deleted > MAX_LENGTH {
        return Err(rt.type_error("the array would be longer than 2^53 - 1"));
    }
    let array = rt.array_species_create(&object, deleted)?;
    for index in 0..deleted {
        rt.charge(1)?;
        if rt.has_index(&object, start + index)? {
            let value = rt.element(&object, start + index)?;
            rt.create_index(&array, index, value)?;
        }
    }
    rt.set_length(&array, deleted)?;
    if added < deleted {
        for index in start..length - deleted {
            move_element(rt, &object, index + deleted, index + added)?;
        }
        for index in (length - deleted + added..length).rev() {
            rt.charge(1)?;
            rt.delete_index(&object, index)?;
        }
    } else if added > deleted {
        for index in (start..length - deleted).rev() {
            move_element(rt, &object, index + deleted, index + added)?;
        }
    }
    for (index, value) in (start..).zip(items) {
        rt.charge(1)?;
        rt.set_index(&object, index, value.clone())?;
    }
    rt.set_length(&object, length - deleted + added)?;
    Ok(array.into())
}

fn to_spliced(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let (object, length) = receiver(rt, &this)?;
    let (start, skipped) = span(rt, args, length)?;
    let items = args.get(2..).unwrap_or_default();
    let new_length = length + items.len() as u64 - skipped;
    if new_length > MAX_LENGTH {
        return Err(rt.type_error("the array would be longer than 2^53 - 1"));
    }
    let array = rt.array_create(new_length)?;
    let mut index = 0;
    while index < start {
        rt.charge(1)?;
        let value = rt.element(&object, index)?;
        rt.create_index(&array, index, value)?;
        index += 1;
    }
    for value in items {
        rt.charge(1)?;
        rt.create_index(&array, index, value.clone())?;
        index += 1;
    }
    let mut from = start + skipped;
    while index < new_length {
        rt.charge(1)?;
        let value = rt.element(&object, from)?;
        rt.create_index(&array, index, value)?;
        index += 1;
        from += 1;
    }
    Ok(array.into())
}

fn copy_within(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let (object, length) = receiver(rt, &this)?;
    let to = rt.relative(&arg(args, 0), length)?;
    let from = rt.relative(&arg(args, 1), length)?;
    let end = match arg(args, 2) {
        end if end.is_undefined() => length,
        end => rt.relative(&end, length)?,
    };
    let count = end.saturating_sub(from).min(length - to);
    if from < to && to < from + count {
        for step in (0..count).rev() {
            move_element(rt, &object, from + step, to + step)?;
        }
    } else {
        for step in 0..count {
            move_element(rt, &object, from + step, to + step)?;
        }
    }
    Ok(object.into())
}

/// An array being flattened: the array, its length, the next index, and the depth left.
struct Level {
    source: Object,
    length: u64,
    next: u64,
    depth: f64,
}

/// ECMA-262's FlattenIntoArray, with a stack of its own instead of recursion: the elements
/// of `source` appended to `target`, those that are arrays flattened `depth` levels deep,
/// each element of `source` itself mapped first when `mapper` is given.
fn flatten(
    rt: &mut Runtime,
    target: &Object,
    (source, length): (Object, u64),
    depth: f64,
    mapper: Option<(Value, Value)>,
) -> Result<(), Exception> {
    let mut levels = vec![Level {
        source,
        length,
        next: 0,
        depth,
    }];
    let mut room = None;
    let mut made = 0;
    while let Some(level) = levels.last_mut() {
        if level.next >= level.length {
            levels.pop();
            continue;
        }
        let (index, source, depth) = (level.next, level.source.clone(), level.depth);
        level.next += 1;
        rt.charge(1)?;
        if !rt.has_index(&source, index)? {
            continue;
        }
        let mut element = rt.element(&source, index)?;
        if let (Some((mapper, this_arg)), 1) = (&mapper, levels.len()) {
            let args = [element, index_value(index), source.into()];
            element = rt.call(mapper, this_arg, &args)?;
        }
        if depth > 0.0 && rt.is_array(&element)? {
            let inner = element.to_ref::<JsObject>().expect("an array is an object");
            let length = rt.length_of(&inner)?;
            rt.room_for(&mut room, 4 * levels.len() as u64 + 4)?;
            levels.push(Level {
                source: inner,
                length,
                next: 0,
                depth: depth - 1.0,
            });
            continue;
        }
        if made >= MAX_LENGTH {
            return Err(rt.type_error("the array would be longer than 2^53 - 1"));
        }
        rt.create_index(target, made, element)?;
        made += 1;
    }
    Ok(())
}

fn flat(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let (object, length) = receiver(rt, &this)?;
    let depth = match arg(args, 0) {
        depth if depth.is_undefined() => 1.0,
        depth => rt.to_integer_or_infinity(&depth)?.max(0.0),
    };
    let array = rt.array_species_create(&object, 0)?;
    flatten(rt, &array, (object, length), depth, None)?;
    Ok(array.into())
}

fn flat_map(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let (object, length) = receiver(rt, &this)?;
    let mapper = arg(args, 0);
    rt.callback(&mapper, "flatMap")?;
    let array = rt.array_species_create(&object, 0)?;
    flatten(
        rt,
        &array,
        (object, length),
        1.0,
        Some((mapper, arg(args, 1))),
    )?;
    Ok(array.into())
}
