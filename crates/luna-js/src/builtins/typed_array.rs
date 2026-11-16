//! `%TypedArray%` and its twelve kinds, `Float16Array` among them: their constructors'
//! four forms, `from`, `of`, and every method of `%TypedArray.prototype%`.
//!
//! A method reads the view's length once, as ECMA-262 does, and then each element as the
//! buffer is at that moment: a callback that shrinks or detaches the buffer leaves the
//! elements past its end reading `undefined` and ignoring writes. Every element read,
//! written or compared is charged a unit; bytes copied a unit for each 64.

use super::array::same_value_zero;
use super::array_buffer::{Element, MAX_BYTE_LENGTH, View, relative};
use super::iterator::ListKind;
use super::{HIDDEN, arg, map::species, number};
use crate::atom::{Atom, Name};
use crate::heap::{Ref, Value};
use crate::object::{Call, Class, Completion, Flags, JsObject, NativeFn, Object};
use crate::realm::Intrinsic;
use crate::runtime::{Exception, Room, Runtime};

/// The constructor and the prototype of each element type's kind.
pub(crate) fn intrinsics(element: Element) -> (Intrinsic, Intrinsic) {
    match element {
        Element::Int8 => (Intrinsic::Int8Array, Intrinsic::Int8ArrayPrototype),
        Element::Uint8 => (Intrinsic::Uint8Array, Intrinsic::Uint8ArrayPrototype),
        Element::Uint8Clamped => (
            Intrinsic::Uint8ClampedArray,
            Intrinsic::Uint8ClampedArrayPrototype,
        ),
        Element::Int16 => (Intrinsic::Int16Array, Intrinsic::Int16ArrayPrototype),
        Element::Uint16 => (Intrinsic::Uint16Array, Intrinsic::Uint16ArrayPrototype),
        Element::Int32 => (Intrinsic::Int32Array, Intrinsic::Int32ArrayPrototype),
        Element::Uint32 => (Intrinsic::Uint32Array, Intrinsic::Uint32ArrayPrototype),
        Element::Float16 => (Intrinsic::Float16Array, Intrinsic::Float16ArrayPrototype),
        Element::Float32 => (Intrinsic::Float32Array, Intrinsic::Float32ArrayPrototype),
        Element::Float64 => (Intrinsic::Float64Array, Intrinsic::Float64ArrayPrototype),
        Element::BigInt64 => (Intrinsic::BigInt64Array, Intrinsic::BigInt64ArrayPrototype),
        Element::BigUint64 => (
            Intrinsic::BigUint64Array,
            Intrinsic::BigUint64ArrayPrototype,
        ),
    }
}

/// The kinds in official QuickJS's order, which its global object's keys follow.
pub(crate) const ORDER: [Element; 12] = [
    Element::Uint8Clamped,
    Element::Int8,
    Element::Uint8,
    Element::Int16,
    Element::Uint16,
    Element::Int32,
    Element::Uint32,
    Element::BigInt64,
    Element::BigUint64,
    Element::Float16,
    Element::Float32,
    Element::Float64,
];

pub(super) fn install(rt: &mut Runtime) {
    let object_prototype = rt.intrinsic(Intrinsic::ObjectPrototype);
    let prototype = rt.object_with_proto(&object_prototype);
    rt.set_intrinsic(Intrinsic::TypedArrayPrototype, prototype.clone().into());
    let base = rt.native_constructor("TypedArray", 0, abstract_, abstract_, Value::UNDEFINED);
    rt.set_intrinsic(Intrinsic::TypedArray, base.clone().into());
    rt.methods(&base, &[("from", 1, from), ("of", 0, of)]);
    species(rt, &base);
    rt.getter(&prototype, "length", length);
    let methods: [(&str, u32, NativeFn); 2] = [("at", 1, at), ("with", 2, with)];
    rt.methods(&prototype, &methods);
    rt.getter(&prototype, "buffer", buffer);
    rt.getter(&prototype, "byteLength", byte_length);
    rt.getter(&prototype, "byteOffset", byte_offset);
    rt.methods(&prototype, &[("set", 1, set)]);
    let values = rt.method(&prototype, "values", 0, values);
    let key = Name::fixed(Atom::SYMBOL_ITERATOR);
    rt.define(&prototype, &key, values.into(), HIDDEN);
    rt.methods(&prototype, &[("keys", 0, keys), ("entries", 0, entries)]);
    let tag = rt.native_function(
        "get [Symbol.toStringTag]",
        0,
        to_string_tag,
        Value::UNDEFINED,
    );
    let accessor =
        crate::object::Descriptor::accessor(tag.into(), Value::UNDEFINED, Flags::CONFIGURABLE);
    let key = Name::fixed(Atom::SYMBOL_TO_STRING_TAG);
    let defined = rt.define_own_property(&prototype, &key, &accessor);
    assert!(
        matches!(defined, Ok(true)),
        "a built-in object takes its properties"
    );
    let methods: [(&str, u32, NativeFn); 24] = [
        ("copyWithin", 2, copy_within),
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
        ("reverse", 0, reverse),
        ("toReversed", 0, to_reversed),
        ("slice", 2, slice),
        ("subarray", 2, subarray),
        ("sort", 1, sort),
        ("toSorted", 1, to_sorted),
        ("join", 1, join),
        ("toLocaleString", 0, to_locale_string),
        ("indexOf", 1, index_of),
        ("lastIndexOf", 1, last_index_of),
        ("includes", 1, includes),
    ];
    rt.methods(&prototype, &methods);
    rt.link(&base, &prototype);
    // `toString` is `Array.prototype.toString` itself, after `constructor` as in official
    // QuickJS.
    let array_prototype = rt.intrinsic_object(Intrinsic::ArrayPrototype);
    let to_string = rt.get(
        &array_prototype,
        Atom::TO_STRING,
        &array_prototype.clone().into(),
    );
    let to_string = to_string.expect("Array.prototype has its toString");
    rt.define(&prototype, &Name::fixed(Atom::TO_STRING), to_string, HIDDEN);

    for element in ORDER {
        let (which, which_prototype) = intrinsics(element);
        let kind_prototype = rt.object_with_proto(&prototype.clone().into());
        rt.set_intrinsic(which_prototype, kind_prototype.clone().into());
        let name = format!("{}Array", element.name());
        let data = Value::int32(element as i32);
        let constructor = rt.native_constructor(&name, 3, abstract_, construct, data);
        rt.set_intrinsic(which, constructor.clone().into());
        let set = rt.set_prototype_of(&constructor, &base.clone().into());
        assert!(
            matches!(set, Ok(true)),
            "a constructor inherits from %TypedArray%"
        );
        let size = Value::int32(element.size() as i32);
        let key = rt.name("BYTES_PER_ELEMENT");
        rt.define(&constructor, &key, size.clone(), Flags::NONE);
        rt.define(&kind_prototype, &key, size, Flags::NONE);
        rt.link(&constructor, &kind_prototype);
    }
}

/// What `%TypedArray%` does called or constructed, and a kind's constructor called: throws
/// a `TypeError`.
fn abstract_(call: &mut Call<'_>, _: Value, _: &[Value]) -> Completion {
    let message = match call.new_target.is_undefined() {
        true => "a typed array's constructor must be called with new",
        false => "TypedArray is abstract: construct one of its kinds",
    };
    Err(call.rt.type_error(message))
}

/// The element type of a kind's constructor.
fn element_of(call: &Call<'_>) -> Element {
    let index = call.data.as_int32().expect("a typed array's element type");
    Element::ALL
        .into_iter()
        .find(|element| *element as i32 == index)
        .expect("an element type")
}

impl Runtime {
    /// ECMA-262's AllocateTypedArray with a length: a typed array of `length` zero
    /// elements over a new `ArrayBuffer`, whose prototype is `proto`.
    pub(crate) fn allocate_typed(
        &mut self,
        proto: &Value,
        element: Element,
        length: u64,
    ) -> Result<(Object, View), Exception> {
        let bytes = length.saturating_mul(element.size() as u64);
        if bytes > MAX_BYTE_LENGTH {
            return Err(self.range_error("invalid typed array length"));
        }
        let constructor = self.intrinsic(Intrinsic::ArrayBuffer);
        let default = Intrinsic::ArrayBufferPrototype;
        let buffer = self.allocate_buffer(&constructor, default, bytes, None, false)?;
        let view = View {
            buffer,
            offset: 0,
            length: Some(length as usize),
            element,
        };
        Ok((self.typed_object(proto, view.clone()), view))
    }

    /// A typed array of `view` whose prototype is `proto`.
    fn typed_object(&mut self, proto: &Value, view: View) -> Object {
        let class = Class::TypedArray(Box::new(view));
        self.alloc_object(proto, Vec::new(), Vec::new(), class)
    }
}

/// ECMA-262's ValidateTypedArray: the typed array `this` is, its view, and its length; a
/// `TypeError` when it is none, or out of bounds.
fn validate(
    rt: &mut Runtime,
    this: &Value,
    method: &str,
) -> Result<(Object, View, usize), Exception> {
    let object = this.to_ref::<JsObject>();
    let view = object.as_ref().and_then(|object| rt.typed_view(object));
    let (Some(object), Some(view)) = (object, view) else {
        return Err(rt.type_error(&format!("{method} needs a typed array as its this")));
    };
    match rt.typed_length(&view) {
        Some(length) => Ok((object, view, length)),
        None => Err(rt.type_error("the typed array's buffer is detached or too short")),
    }
}

/// The view `this` holds, when it is a typed array, in or out of bounds.
fn this_view(rt: &mut Runtime, this: &Value, method: &str) -> Result<View, Exception> {
    let view = this
        .to_ref::<JsObject>()
        .and_then(|object| rt.typed_view(&object));
    match view {
        Some(view) => Ok(view),
        None => Err(rt.type_error(&format!("{method} needs a typed array as its this"))),
    }
}

/// ECMA-262's TypedArrayCreateFromConstructor: constructs `constructor` with `args`, and
/// checks that it made a typed array in bounds with as many elements as asked for.
fn create_from(
    rt: &mut Runtime,
    constructor: &Value,
    args: &[Value],
) -> Result<(Object, View, usize), Exception> {
    let made = rt.construct(constructor, args, constructor)?;
    let (object, view, length) = validate(rt, &made, "a typed array's constructor")?;
    if let [asked] = args
        && let Some(asked) = asked.as_number()
        && (length as f64) < asked
    {
        return Err(rt.type_error("the constructor made a typed array that is too short"));
    }
    Ok((object, view, length))
}

/// ECMA-262's TypedArraySpeciesCreate: a typed array the species of `exemplar` makes, of
/// the same content type.
fn species_create(
    rt: &mut Runtime,
    exemplar: &Object,
    view: &View,
    args: &[Value],
) -> Result<(Object, View, usize), Exception> {
    let default = intrinsics(view.element).0;
    let constructor = rt.species_constructor(exemplar, default)?;
    let made = create_from(rt, &constructor, args)?;
    if made.1.element.is_bigint() != view.element.is_bigint() {
        return Err(rt.type_error("the species made a typed array of the other content type"));
    }
    Ok(made)
}

/// ECMA-262's TypedArrayCreateSameType: a new typed array of `length` of `view`'s kind.
fn create_same_type(
    rt: &mut Runtime,
    view: &View,
    length: usize,
) -> Result<(Object, View), Exception> {
    let proto = rt.intrinsic(intrinsics(view.element).1);
    rt.allocate_typed(&proto, view.element, length as u64)
}

/// A kind's constructor in its four forms: a length, a typed array, a buffer with an
/// offset and a length, or an iterable or array-like object.
fn construct(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let element = element_of(call);
    let rt = &mut *call.rt;
    let new_target = call.new_target.clone();
    let default = intrinsics(element).1;
    let first = arg(args, 0);
    let Some(source) = first.to_ref::<JsObject>() else {
        let length = match args.is_empty() {
            true => 0,
            false => rt.to_index(&first)?,
        };
        let proto = rt.prototype_from_constructor(&new_target, default)?;
        return Ok(rt.allocate_typed(&proto, element, length)?.0.into());
    };
    let proto = rt.prototype_from_constructor(&new_target, default)?;
    if let Some(from) = rt.typed_view(&source) {
        return from_typed_array(rt, &proto, element, &from);
    }
    if rt.buffer_of(&first).is_some() {
        return from_buffer(rt, &proto, element, source, &arg(args, 1), &arg(args, 2));
    }
    let (object, _) = match rt.get_method(&first, Atom::SYMBOL_ITERATOR)? {
        Some(method) => {
            let (iterator, next) = rt.iterator_from_method(&first, &method)?;
            let values = rt.iterator_to_list(&iterator, &next)?;
            let _room = rt.room(values.len() as u64 * Room::VALUE)?;
            let (object, view) = rt.allocate_typed(&proto, element, values.len() as u64)?;
            for (index, value) in values.iter().enumerate() {
                rt.charge(1)?;
                rt.typed_set(&view, index as f64, value)?;
            }
            (object, view)
        }
        None => {
            let length = rt.length_of(&source)?;
            let (object, view) = rt.allocate_typed(&proto, element, length)?;
            for index in 0..length {
                rt.charge(1)?;
                let value = rt.element(&source, index)?;
                rt.typed_set(&view, index as f64, &value)?;
            }
            (object, view)
        }
    };
    Ok(object.into())
}

/// InitializeTypedArrayFromTypedArray: a copy of `from`'s elements in a new buffer, the
/// bytes copied as they are when the types are one.
fn from_typed_array(rt: &mut Runtime, proto: &Value, element: Element, from: &View) -> Completion {
    let Some(length) = rt.typed_length(from) else {
        return Err(rt.type_error("the source typed array's buffer is detached or too short"));
    };
    let (object, view) = rt.allocate_typed(proto, element, length as u64)?;
    if from.element.is_bigint() != element.is_bigint() {
        return Err(rt.type_error("cannot mix BigInt and other typed arrays"));
    }
    copy_elements(rt, from, 0, &view, 0, length)?;
    Ok(object.into())
}

/// Copies `count` elements of `from` from `from_at` to `to` from `to_at`, converting each
/// when the types differ: both of one content type, both having the elements.
fn copy_elements(
    rt: &mut Runtime,
    from: &View,
    from_at: usize,
    to: &View,
    to_at: usize,
    count: usize,
) -> Result<(), Exception> {
    if from.element == to.element {
        let size = from.element.size();
        let (from_byte, to_byte) = (from.offset + from_at * size, to.offset + to_at * size);
        return rt.copy_bytes(&from.buffer, from_byte, &to.buffer, to_byte, count * size);
    }
    // Overlapping views of one buffer: the source's elements are read first.
    let mut values = Vec::new();
    let _room = rt.room(count as u64 * Room::VALUE)?;
    for index in 0..count {
        rt.charge(1)?;
        values.push(rt.typed_read(from, from_at + index));
    }
    for (index, value) in values.iter().enumerate() {
        let raw = rt.element_bytes(to.element, value)?;
        rt.typed_write(to, to_at + index, raw);
    }
    Ok(())
}

/// InitializeTypedArrayFromArrayBuffer: a view of `buffer` from `offset`, of `length`
/// elements or of what the buffer has, tracking a resizable buffer's length.
fn from_buffer(
    rt: &mut Runtime,
    proto: &Value,
    element: Element,
    buffer: Object,
    offset: &Value,
    length: &Value,
) -> Completion {
    let size = element.size() as u64;
    let offset = rt.to_index(offset)?;
    if !offset.is_multiple_of(size) {
        return Err(rt.range_error("the offset is not a multiple of the element size"));
    }
    let fixed = rt.buffer(&buffer).max.is_none();
    let length = match length.is_undefined() {
        true => None,
        false => Some(rt.to_index(length)?),
    };
    if rt.buffer(&buffer).is_detached() {
        return Err(rt.type_error("the buffer is detached"));
    }
    let buffer_length = rt.buffer(&buffer).len() as u64;
    let length = match length {
        None if !fixed => {
            if offset > buffer_length {
                return Err(rt.range_error("the offset is past the buffer's end"));
            }
            None
        }
        None => {
            if !buffer_length.is_multiple_of(size) {
                return Err(
                    rt.range_error("the buffer's length is not a multiple of the element size")
                );
            }
            match buffer_length.checked_sub(offset) {
                Some(bytes) => Some(bytes / size),
                None => return Err(rt.range_error("the offset is past the buffer's end")),
            }
        }
        Some(length) => {
            if offset + length * size > buffer_length {
                return Err(rt.range_error("the typed array does not fit in its buffer"));
            }
            Some(length)
        }
    };
    let view = View {
        buffer,
        offset: offset as usize,
        length: length.map(|length| length as usize),
        element,
    };
    Ok(rt.typed_object(proto, view).into())
}

/// `%TypedArray%.from(source, mapfn, thisArg)`.
fn from(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let (source, map, this_arg) = (arg(args, 0), arg(args, 1), arg(args, 2));
    if !rt.is_constructor(&this) {
        return Err(rt.type_error("TypedArray.from needs a constructor as its this"));
    }
    let mapping = !map.is_undefined();
    if mapping && !rt.is_callable(&map) {
        return Err(rt.type_error("TypedArray.from needs a function to map with"));
    }
    let put = |rt: &mut Runtime, target: &Object, index: u64, value: Value| {
        rt.charge(1)?;
        let value = match mapping {
            true => rt.call(&map, &this_arg, &[value, number(index as f64)])?,
            false => value,
        };
        let key = rt.index_key(index);
        if !rt.set(target, &key, value, &target.clone().into())? {
            return Err(rt.type_error("cannot set an element of the typed array"));
        }
        Ok(())
    };
    if let Some(method) = rt.get_method(&source, Atom::SYMBOL_ITERATOR)? {
        let (iterator, next) = rt.iterator_from_method(&source, &method)?;
        let values = rt.iterator_to_list(&iterator, &next)?;
        let _room = rt.room(values.len() as u64 * Room::VALUE)?;
        let length = number(values.len() as f64);
        let (target, _, _) = create_from(rt, &this, &[length])?;
        for (index, value) in values.into_iter().enumerate() {
            put(rt, &target, index as u64, value)?;
        }
        return Ok(target.into());
    }
    let like = rt.to_object(&source)?;
    let length = rt.length_of(&like)?;
    let (target, _, _) = create_from(rt, &this, &[number(length as f64)])?;
    for index in 0..length {
        let value = rt.element(&like, index)?;
        put(rt, &target, index, value)?;
    }
    Ok(target.into())
}

/// `%TypedArray%.of(...items)`.
fn of(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    if !rt.is_constructor(&this) {
        return Err(rt.type_error("TypedArray.of needs a constructor as its this"));
    }
    let (target, _, _) = create_from(rt, &this, &[number(args.len() as f64)])?;
    for (index, value) in args.iter().enumerate() {
        rt.charge(1)?;
        let key = rt.index_key(index as u64);
        if !rt.set(&target, &key, value.clone(), &target.clone().into())? {
            return Err(rt.type_error("cannot set an element of the typed array"));
        }
    }
    Ok(target.into())
}

fn length(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    let view = this_view(call.rt, &this, "TypedArray.prototype.length")?;
    Ok(number(call.rt.typed_length(&view).unwrap_or(0) as f64))
}

fn buffer(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    let view = this_view(call.rt, &this, "TypedArray.prototype.buffer")?;
    Ok(view.buffer.into())
}

fn byte_length(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    let view = this_view(call.rt, &this, "TypedArray.prototype.byteLength")?;
    Ok(number(call.rt.view_bytes(&view).unwrap_or(0) as f64))
}

fn byte_offset(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    let view = this_view(call.rt, &this, "TypedArray.prototype.byteOffset")?;
    let offset = call.rt.view_bytes(&view).map_or(0, |_| view.offset);
    Ok(number(offset as f64))
}

/// `get %TypedArray%.prototype[Symbol.toStringTag]`: the kind's name, or `undefined` for
/// anything but a typed array.
fn to_string_tag(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    let view = this
        .to_ref::<JsObject>()
        .and_then(|object| call.rt.typed_view(&object));
    match view {
        Some(view) => Ok(call
            .rt
            .string(&format!("{}Array", view.element.name()))
            .into()),
        None => Ok(Value::UNDEFINED),
    }
}

/// A relative index of `at` and `with`: from the end when negative.
fn relative_index(rt: &mut Runtime, value: &Value, length: usize) -> Result<f64, Exception> {
    let relative = rt.to_integer_or_infinity(value)?;
    Ok(match relative >= 0.0 {
        true => relative,
        false => length as f64 + relative,
    })
}

fn at(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let (_, view, length) = validate(rt, &this, "TypedArray.prototype.at")?;
    let index = relative_index(rt, &arg(args, 0), length)?;
    if index < 0.0 || index >= length as f64 {
        return Ok(Value::UNDEFINED);
    }
    Ok(rt.typed_get(&view, index))
}

/// `with(index, value)`: a copy with one element replaced.
fn with(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let (_, view, length) = validate(rt, &this, "TypedArray.prototype.with")?;
    let index = relative_index(rt, &arg(args, 0), length)?;
    let value = arg(args, 1);
    let value = match view.element.is_bigint() {
        true => rt.to_bigint(&value)?.into(),
        false => number(rt.to_number(&value)?),
    };
    if rt.valid_index(&view, index).is_none() {
        return Err(rt.range_error("the index is outside the typed array"));
    }
    let (made, made_view) = create_same_type(rt, &view, length)?;
    for at in 0..length {
        rt.charge(1)?;
        let element = match at as f64 == index {
            true => value.clone(),
            false => rt.typed_get(&view, at as f64),
        };
        rt.typed_set(&made_view, at as f64, &element)?;
    }
    Ok(made.into())
}

/// `set(source, offset)`: copies a typed array's elements or an array-like's into this one.
fn set(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let target = this_view(rt, &this, "TypedArray.prototype.set")?;
    let offset = rt.to_integer_or_infinity(&arg(args, 1))?;
    if offset < 0.0 {
        return Err(rt.range_error("the offset is negative"));
    }
    let source = arg(args, 0);
    let Some(target_length) = rt.typed_length(&target) else {
        return Err(rt.type_error("the typed array's buffer is detached or too short"));
    };
    rt.writable_view(&target)?;
    let from = source
        .to_ref::<JsObject>()
        .and_then(|object| rt.typed_view(&object));
    if let Some(from) = from {
        let Some(count) = rt.typed_length(&from) else {
            return Err(rt.type_error("the source's buffer is detached or too short"));
        };
        if offset == f64::INFINITY || count as f64 + offset > target_length as f64 {
            return Err(rt.range_error("the source does not fit at the offset"));
        }
        if from.element.is_bigint() != target.element.is_bigint() {
            return Err(rt.type_error("cannot mix BigInt and other typed arrays"));
        }
        copy_elements(rt, &from, 0, &target, offset as usize, count)?;
        return Ok(Value::UNDEFINED);
    }
    let like = rt.to_object(&source)?;
    let count = rt.length_of(&like)?;
    if offset == f64::INFINITY || count as f64 + offset > target_length as f64 {
        return Err(rt.range_error("the source does not fit at the offset"));
    }
    for index in 0..count {
        rt.charge(1)?;
        let value = rt.element(&like, index)?;
        rt.typed_set(&target, offset + index as f64, &value)?;
    }
    Ok(Value::UNDEFINED)
}

fn values(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    iterator(call, this, ListKind::Values)
}

fn keys(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    iterator(call, this, ListKind::Keys)
}

fn entries(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    iterator(call, this, ListKind::Entries)
}

fn iterator(call: &mut Call<'_>, this: Value, kind: ListKind) -> Completion {
    let rt = &mut *call.rt;
    validate(rt, &this, "a typed array's iterator")?;
    Ok(rt.array_iterator(this, kind))
}

/// `copyWithin(target, start, end)`: a move of bytes within the buffer, cut at the end of
/// what the view has after the arguments' conversions.
fn copy_within(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let (object, view, length) = validate(rt, &this, "TypedArray.prototype.copyWithin")?;
    rt.writable_view(&view)?;
    let len = length as u64;
    let to = relative(rt, &arg(args, 0), len, 0)?;
    let from = relative(rt, &arg(args, 1), len, 0)?;
    let end = relative(rt, &arg(args, 2), len, len)?;
    let count = end.saturating_sub(from).min(len - to);
    if count > 0 {
        let Some(length) = rt.typed_length(&view) else {
            return Err(rt.type_error("the typed array's buffer is detached or too short"));
        };
        let size = view.element.size() as u64;
        let limit = length as u64 * size + view.offset as u64;
        let (to, from) = (
            to * size + view.offset as u64,
            from * size + view.offset as u64,
        );
        let bytes = (count * size).min(limit.saturating_sub(to.max(from)));
        let buffer = view.buffer.clone();
        rt.copy_bytes(&buffer, from as usize, &buffer, to as usize, bytes as usize)?;
    }
    Ok(object.into())
}

/// What a callback of `every` and its kin is given: the element, its index, the array.
fn callback(rt: &mut Runtime, args: &[Value], method: &str) -> Result<(Value, Value), Exception> {
    let function = arg(args, 0);
    if !rt.is_callable(&function) {
        return Err(rt.type_error(&format!("{method} needs a function")));
    }
    Ok((function, arg(args, 1)))
}

/// Calls the callback for each element in order: `stop` decides from what it returned
/// whether to stop, and gives the index it stopped at.
fn walk(
    call: &mut Call<'_>,
    this: Value,
    args: &[Value],
    method: &str,
    backwards: bool,
    mut stop: impl FnMut(&mut Runtime, &Value, &Value) -> bool,
) -> Result<Option<(usize, Value)>, Exception> {
    let rt = &mut *call.rt;
    let (object, view, length) = validate(rt, &this, method)?;
    let (function, this_arg) = callback(rt, args, method)?;
    for step in 0..length {
        rt.charge(1)?;
        let index = match backwards {
            true => length - 1 - step,
            false => step,
        };
        let value = rt.typed_get(&view, index as f64);
        let args = [value.clone(), number(index as f64), object.clone().into()];
        let result = rt.call(&function, &this_arg, &args)?;
        if stop(rt, &result, &value) {
            return Ok(Some((index, value)));
        }
    }
    Ok(None)
}

fn every(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let failed = walk(
        call,
        this,
        args,
        "TypedArray.prototype.every",
        false,
        |rt, result, _| !rt.to_boolean(result),
    )?;
    Ok(Value::boolean(failed.is_none()))
}

fn some(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let found = walk(
        call,
        this,
        args,
        "TypedArray.prototype.some",
        false,
        |rt, result, _| rt.to_boolean(result),
    )?;
    Ok(Value::boolean(found.is_some()))
}

fn for_each(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    walk(
        call,
        this,
        args,
        "TypedArray.prototype.forEach",
        false,
        |_, _, _| false,
    )?;
    Ok(Value::UNDEFINED)
}

fn find(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let found = walk(
        call,
        this,
        args,
        "TypedArray.prototype.find",
        false,
        |rt, result, _| rt.to_boolean(result),
    )?;
    Ok(found.map_or(Value::UNDEFINED, |(_, value)| value))
}

fn find_index(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let method = "TypedArray.prototype.findIndex";
    let found = walk(call, this, args, method, false, |rt, result, _| {
        rt.to_boolean(result)
    })?;
    Ok(found.map_or(Value::int32(-1), |(index, _)| number(index as f64)))
}

fn find_last(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let method = "TypedArray.prototype.findLast";
    let found = walk(call, this, args, method, true, |rt, result, _| {
        rt.to_boolean(result)
    })?;
    Ok(found.map_or(Value::UNDEFINED, |(_, value)| value))
}

fn find_last_index(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let method = "TypedArray.prototype.findLastIndex";
    let found = walk(call, this, args, method, true, |rt, result, _| {
        rt.to_boolean(result)
    })?;
    Ok(found.map_or(Value::int32(-1), |(index, _)| number(index as f64)))
}

/// `map(callback, thisArg)`: a typed array of the species of what the callback gives.
fn map(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let method = "TypedArray.prototype.map";
    let (object, view, length) = validate(rt, &this, method)?;
    let (function, this_arg) = callback(rt, args, method)?;
    let (made, _, _) = species_create(rt, &object, &view, &[number(length as f64)])?;
    for index in 0..length {
        rt.charge(1)?;
        let value = rt.typed_get(&view, index as f64);
        let args = [value, number(index as f64), object.clone().into()];
        let mapped = rt.call(&function, &this_arg, &args)?;
        let key = rt.index_key(index as u64);
        if !rt.set(&made, &key, mapped, &made.clone().into())? {
            return Err(rt.type_error("cannot set an element of the typed array"));
        }
    }
    Ok(made.into())
}

/// `filter(callback, thisArg)`: a typed array of the species of the elements kept.
fn filter(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let method = "TypedArray.prototype.filter";
    let (object, view, length) = validate(rt, &this, method)?;
    let (function, this_arg) = callback(rt, args, method)?;
    let mut kept = Vec::new();
    let mut room: Option<Ref<Room>> = None;
    for index in 0..length {
        rt.charge(1)?;
        let value = rt.typed_get(&view, index as f64);
        let args = [value.clone(), number(index as f64), object.clone().into()];
        let result = rt.call(&function, &this_arg, &args)?;
        if rt.to_boolean(&result) {
            let need = (kept.len() as u64 + 1) * Room::VALUE;
            if room.as_ref().is_none_or(|room| room.bytes() < need) {
                drop(room.take());
                room = Some(rt.room(need + 4096 * Room::VALUE)?);
            }
            kept.push(value);
        }
    }
    let (made, made_view, _) = species_create(rt, &object, &view, &[number(kept.len() as f64)])?;
    for (index, value) in kept.iter().enumerate() {
        rt.charge(1)?;
        rt.typed_set(&made_view, index as f64, value)?;
    }
    Ok(made.into())
}

fn reduce(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    reduced(call, this, args, false)
}

fn reduce_right(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    reduced(call, this, args, true)
}

fn reduced(call: &mut Call<'_>, this: Value, args: &[Value], backwards: bool) -> Completion {
    let rt = &mut *call.rt;
    let method = match backwards {
        true => "TypedArray.prototype.reduceRight",
        false => "TypedArray.prototype.reduce",
    };
    let (object, view, length) = validate(rt, &this, method)?;
    let function = arg(args, 0);
    if !rt.is_callable(&function) {
        return Err(rt.type_error(&format!("{method} needs a function")));
    }
    let order = |step: usize| match backwards {
        true => length - 1 - step,
        false => step,
    };
    let (mut accumulator, first) = match args.len() >= 2 {
        true => (args[1].clone(), 0),
        false if length == 0 => {
            return Err(rt.type_error("reduce of an empty typed array with no initial value"));
        }
        false => (rt.typed_get(&view, order(0) as f64), 1),
    };
    for step in first..length {
        rt.charge(1)?;
        let index = order(step);
        let value = rt.typed_get(&view, index as f64);
        let args = [
            accumulator,
            value,
            number(index as f64),
            object.clone().into(),
        ];
        accumulator = rt.call(&function, &Value::UNDEFINED, &args)?;
    }
    Ok(accumulator)
}

/// `fill(value, start, end)`: the value converted once, stored in each element of the range
/// the view still has.
fn fill(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let (object, view, length) = validate(rt, &this, "TypedArray.prototype.fill")?;
    rt.writable_view(&view)?;
    let raw = rt.element_bytes(view.element, &arg(args, 0))?;
    let len = length as u64;
    let start = relative(rt, &arg(args, 1), len, 0)?;
    let end = relative(rt, &arg(args, 2), len, len)?;
    let Some(length) = rt.typed_length(&view) else {
        return Err(rt.type_error("the typed array's buffer is detached or too short"));
    };
    let end = end.min(length as u64);
    let size = view.element.size();
    rt.charge_bytes(end.saturating_sub(start) * size as u64)?;
    for index in start..end {
        rt.typed_write(&view, index as usize, raw);
    }
    Ok(object.into())
}

fn reverse(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let (object, view, length) = validate(rt, &this, "TypedArray.prototype.reverse")?;
    rt.writable_view(&view)?;
    let size = view.element.size();
    rt.charge_bytes((length * size) as u64)?;
    let (mut lower, mut upper) = (0, length);
    let read = |rt: &Runtime, index: usize| {
        let mut raw = [0; 8];
        rt.buffer(&view.buffer)
            .read(view.offset + index * size, &mut raw[..size]);
        raw
    };
    while lower + 1 < upper {
        upper -= 1;
        let (a, b) = (read(rt, lower), read(rt, upper));
        rt.typed_write(&view, lower, b);
        rt.typed_write(&view, upper, a);
        lower += 1;
    }
    Ok(object.into())
}

fn to_reversed(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let (_, view, length) = validate(rt, &this, "TypedArray.prototype.toReversed")?;
    let (made, made_view) = create_same_type(rt, &view, length)?;
    for index in 0..length {
        rt.charge(1)?;
        let value = rt.typed_get(&view, (length - 1 - index) as f64);
        rt.typed_set(&made_view, index as f64, &value)?;
    }
    Ok(made.into())
}

/// `slice(start, end)`: a typed array of the species with the elements of the range, their
/// bytes copied when the types are one.
fn slice(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let (object, view, length) = validate(rt, &this, "TypedArray.prototype.slice")?;
    let len = length as u64;
    let start = relative(rt, &arg(args, 0), len, 0)?;
    let end = relative(rt, &arg(args, 1), len, len)?;
    let count = end.saturating_sub(start);
    let (made, made_view, _) = species_create(rt, &object, &view, &[number(count as f64)])?;
    if count > 0 {
        rt.writable_view(&made_view)?;
        let Some(length) = rt.typed_length(&view) else {
            return Err(rt.type_error("the typed array's buffer is detached or too short"));
        };
        let end = end.min(length as u64);
        let count = end.saturating_sub(start);
        match view.element == made_view.element {
            true => {
                let size = view.element.size();
                let from = view.offset + start as usize * size;
                let bytes = (count as usize * size).min(
                    rt.buffer(&made_view.buffer)
                        .len()
                        .saturating_sub(made_view.offset),
                );
                let to = made_view.offset;
                match rt.same_bytes(&view.buffer, &made_view.buffer)
                    && from < to
                    && to < from + bytes
                {
                    // ECMA-262 copies a byte at a time from the first: what an earlier byte
                    // wrote is read again further on.
                    true => {
                        rt.charge_bytes(bytes as u64)?;
                        let mut byte = [0];
                        for at in 0..bytes {
                            rt.buffer(&view.buffer).read(from + at, &mut byte);
                            rt.buffer_mut(&view.buffer).write(to + at, &byte);
                        }
                    }
                    false => rt.copy_bytes(&view.buffer, from, &made_view.buffer, to, bytes)?,
                }
            }
            false => {
                for (to, index) in (start..end).enumerate() {
                    rt.charge(1)?;
                    let value = rt.typed_get(&view, index as f64);
                    let key = rt.index_key(to as u64);
                    rt.set(&made, &key, value, &made.clone().into())?;
                }
            }
        }
    }
    Ok(made.into())
}

/// `subarray(start, end)`: a typed array of the species over the same buffer, tracking its
/// length when this one does and no end is given.
fn subarray(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let view = this_view(rt, &this, "TypedArray.prototype.subarray")?;
    let object: Object = this.to_ref().expect("a typed array is an object");
    let length = rt.typed_length(&view).unwrap_or(0) as u64;
    let (start_arg, end_arg) = (arg(args, 0), arg(args, 1));
    let start = relative(rt, &start_arg, length, 0)?;
    let end = relative(rt, &end_arg, length, length)?;
    let size = view.element.size() as u64;
    let begin = number((view.offset as u64 + start * size) as f64);
    let buffer: Value = view.buffer.clone().into();
    let args = match view.length.is_none() && end_arg.is_undefined() {
        true => vec![buffer, begin],
        false => vec![buffer, begin, number(end.saturating_sub(start) as f64)],
    };
    let default = intrinsics(view.element).0;
    let constructor = rt.species_constructor(&object, default)?;
    let made = rt.construct(&constructor, &args, &constructor)?;
    let (made, made_view, _) = validate(rt, &made, "TypedArray.prototype.subarray's species")?;
    if made_view.element.is_bigint() != view.element.is_bigint() {
        return Err(rt.type_error("the species made a typed array of the other content type"));
    }
    Ok(made.into())
}

/// The order of two elements without a comparator: numerically, -0 before +0, NaN last.
fn default_order(a: &Value, b: &Value) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    if let (Some(x), Some(y)) = (a.as_number(), b.as_number()) {
        return match (x.is_nan(), y.is_nan()) {
            (true, true) => Ordering::Equal,
            (true, false) => Ordering::Greater,
            (false, true) => Ordering::Less,
            _ if x == 0.0 && y == 0.0 => y.is_sign_negative().cmp(&x.is_sign_negative()),
            _ => x.partial_cmp(&y).expect("neither is NaN"),
        };
    }
    let (x, y) = (
        crate::bigint::BigInt::from_value(a),
        crate::bigint::BigInt::from_value(b),
    );
    let (x, y) = (x.expect("a BigInt element"), y.expect("a BigInt element"));
    crate::bigint::cmp(&x.limbs(), &y.limbs())
}

/// The elements of the view sorted: by `comparator` with official QuickJS's quicksort over
/// their positions, ties kept in order, or numerically without one. An exception the
/// comparator throws ends the sort.
fn sorted(
    rt: &mut Runtime,
    view: &View,
    length: usize,
    comparator: &Value,
) -> Result<Vec<Value>, Exception> {
    let _room = rt.room(2 * length as u64 * Room::VALUE)?;
    let mut values = Vec::with_capacity(length);
    for index in 0..length {
        values.push(rt.typed_get(view, index as f64));
    }
    if comparator.is_undefined() {
        // A unit for each comparison a sort of this length makes at most.
        let comparisons = length as u64 * (u64::BITS - (length as u64).leading_zeros()) as u64;
        rt.charge(comparisons)?;
        values.sort_by(default_order);
        return Ok(values);
    }
    let mut positions: Vec<usize> = (0..length).collect();
    let mut thrown = None;
    let mut compare = |positions: &mut [usize], a: usize, b: usize| -> i32 {
        if thrown.is_some() {
            return 0;
        }
        let (a, b) = (positions[a], positions[b]);
        let order = rt.charge(1).and_then(|()| {
            let args = [values[a].clone(), values[b].clone()];
            let result = rt.call(comparator, &Value::UNDEFINED, &args)?;
            match result.as_int32() {
                Some(int) => Ok(f64::from(int)),
                None => rt.to_number(&result),
            }
        });
        match order {
            Ok(number) if number > 0.0 => 1,
            Ok(number) if number < 0.0 => -1,
            Ok(_) => (a > b) as i32 - (a < b) as i32,
            Err(exception) => {
                thrown = Some(exception);
                0
            }
        }
    };
    super::array::rqsort(&mut positions, &mut compare);
    if let Some(exception) = thrown {
        return Err(exception);
    }
    Ok(positions.into_iter().map(|at| values[at].clone()).collect())
}

/// The comparator of `sort` and `toSorted`: `undefined` or a function.
fn comparator(rt: &mut Runtime, args: &[Value]) -> Result<Value, Exception> {
    let comparator = arg(args, 0);
    if !comparator.is_undefined() && !rt.is_callable(&comparator) {
        return Err(rt.type_error("the comparator is not a function"));
    }
    Ok(comparator)
}

/// `sort(comparefn)`: the elements read first, sorted, and written back to those the view
/// still has.
fn sort(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let comparator = comparator(rt, args)?;
    let (object, view, length) = validate(rt, &this, "TypedArray.prototype.sort")?;
    rt.writable_view(&view)?;
    let values = sorted(rt, &view, length, &comparator)?;
    for (index, value) in values.iter().enumerate() {
        rt.charge(1)?;
        rt.typed_set(&view, index as f64, value)?;
    }
    Ok(object.into())
}

fn to_sorted(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let comparator = comparator(rt, args)?;
    let (_, view, length) = validate(rt, &this, "TypedArray.prototype.toSorted")?;
    let (made, made_view) = create_same_type(rt, &view, length)?;
    let values = sorted(rt, &view, length, &comparator)?;
    for (index, value) in values.iter().enumerate() {
        rt.charge(1)?;
        rt.typed_set(&made_view, index as f64, value)?;
    }
    Ok(made.into())
}

fn join(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let (object, _, length) = validate(rt, &this, "TypedArray.prototype.join")?;
    let separator = match arg(args, 0) {
        separator if separator.is_undefined() => rt.string(","),
        separator => rt.to_string(&separator)?,
    };
    super::array::joined(rt, &object, length as u64, &separator, None)
}

/// `toLocaleString()`: each element's `toLocaleString`, joined by commas.
fn to_locale_string(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let (object, _, length) = validate(rt, &this, "TypedArray.prototype.toLocaleString")?;
    let separator = rt.string(",");
    let given: &[Value] = match cfg!(feature = "intl") {
        true => &[arg(args, 0), arg(args, 1)],
        false => &[],
    };
    super::array::joined(rt, &object, length as u64, &separator, Some(given))
}

/// Where `indexOf`, `lastIndexOf` and `includes` start, or `None` when they find nothing.
fn search_start(
    rt: &mut Runtime,
    args: &[Value],
    length: usize,
    backwards: bool,
) -> Result<Option<usize>, Exception> {
    let len = length as f64;
    if length == 0 {
        return Ok(None);
    }
    let from = match (args.get(1), backwards) {
        (None, false) => 0.0,
        (None, true) => len - 1.0,
        (Some(from), _) => rt.to_integer_or_infinity(from)?,
    };
    Ok(match backwards {
        false if from >= len => None,
        false if from >= 0.0 => Some(from as usize),
        false => Some((len + from).max(0.0) as usize),
        true if from == f64::NEG_INFINITY => None,
        true if from >= 0.0 => Some(from.min(len - 1.0) as usize),
        true => match len + from {
            start if start < 0.0 => None,
            start => Some(start as usize),
        },
    })
}

fn index_of(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let (_, view, length) = validate(rt, &this, "TypedArray.prototype.indexOf")?;
    let target = arg(args, 0);
    if let Some(start) = search_start(rt, args, length, false)? {
        for index in start..length {
            rt.charge(1)?;
            if rt.valid_index(&view, index as f64).is_none() {
                continue;
            }
            let value = rt.typed_get(&view, index as f64);
            if rt.strictly_equal(&value, &target) {
                return Ok(number(index as f64));
            }
        }
    }
    Ok(Value::int32(-1))
}

fn last_index_of(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let (_, view, length) = validate(rt, &this, "TypedArray.prototype.lastIndexOf")?;
    let target = arg(args, 0);
    if let Some(start) = search_start(rt, args, length, true)? {
        for index in (0..=start).rev() {
            rt.charge(1)?;
            if rt.valid_index(&view, index as f64).is_none() {
                continue;
            }
            let value = rt.typed_get(&view, index as f64);
            if rt.strictly_equal(&value, &target) {
                return Ok(number(index as f64));
            }
        }
    }
    Ok(Value::int32(-1))
}

fn includes(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let (_, view, length) = validate(rt, &this, "TypedArray.prototype.includes")?;
    let target = arg(args, 0);
    if let Some(start) = search_start(rt, args, length, false)? {
        for index in start..length {
            rt.charge(1)?;
            let value = rt.typed_get(&view, index as f64);
            if same_value_zero(rt, &value, &target) {
                return Ok(Value::boolean(true));
            }
        }
    }
    Ok(Value::boolean(false))
}
