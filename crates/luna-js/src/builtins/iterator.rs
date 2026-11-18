//! `Iterator` (ECMA-262 27.1.3): the abstract constructor, `Iterator.from` with its wrapper,
//! the helpers of `Iterator.prototype` and `%IteratorHelperPrototype%`; and the array
//! iterators of `Array.prototype`'s `values`, `keys`, `entries` and `[Symbol.iterator]`, and
//! the string iterator of `String.prototype[Symbol.iterator]`.
//!
//! An iterator helper is ECMA-262's generator over an abstract closure; here it is a state
//! machine in the helper's object that does, at each `next`, what the closure does up to its
//! next `Yield`, and at `return` what it does when a `Yield` returns.

use super::HIDDEN;
use crate::atom::{Atom, Name};
use crate::heap::Tracer;
use crate::heap::Value;
use crate::object::{
    Call, Class, Completion, Descriptor, Flags, JsObject, NativeFn, Object, length_value,
};
use crate::realm::Intrinsic;
use crate::runtime::{Exception, Runtime};
use crate::string::JsString;

/// What an array iterator gives for each element.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ListKind {
    Keys,
    Values,
    Entries,
}

/// The state of an array iterator: what it iterates, `undefined` once it is done, and the
/// index of the next element.
pub struct ArrayIteration {
    pub(crate) target: Value,
    pub(crate) index: u64,
    pub(crate) kind: ListKind,
}

/// The state of a string iterator: the string, `undefined` once it is done, and where the
/// next code point starts.
pub struct StringIteration {
    pub(crate) string: Value,
    pub(crate) position: usize,
}

pub(super) fn install(rt: &mut Runtime) {
    let object_prototype = rt.intrinsic(Intrinsic::ObjectPrototype);
    let iterator_prototype = rt.object_with_proto(&object_prototype);
    rt.set_intrinsic(
        Intrinsic::IteratorPrototype,
        iterator_prototype.clone().into(),
    );
    install_iterator(rt, &iterator_prototype);

    let array_iterator = rt.object_with_proto(&iterator_prototype.clone().into());
    rt.set_intrinsic(
        Intrinsic::ArrayIteratorPrototype,
        array_iterator.clone().into(),
    );
    let next = rt.method(&array_iterator, "next", 0, array_iterator_next);
    rt.set_intrinsic(Intrinsic::ArrayIteratorNext, next.into());
    to_string_tag(rt, &array_iterator, "Array Iterator");

    let string_iterator = rt.object_with_proto(&iterator_prototype.into());
    rt.set_intrinsic(
        Intrinsic::StringIteratorPrototype,
        string_iterator.clone().into(),
    );
    rt.method(&string_iterator, "next", 0, string_iterator_next);
    to_string_tag(rt, &string_iterator, "String Iterator");
    let string_prototype = rt.intrinsic_object(Intrinsic::StringPrototype);
    symbol_function(
        rt,
        &string_prototype,
        Atom::SYMBOL_ITERATOR,
        "[Symbol.iterator]",
        0,
        string_iterator_of,
    );
}

/// Gives `object` a method under the well-known symbol `key`.
pub(crate) fn symbol_function(
    rt: &mut Runtime,
    object: &Object,
    key: Atom,
    name: &str,
    length: u32,
    call: NativeFn,
) -> Object {
    let function = rt.native_function(name, length, call, Value::UNDEFINED);
    rt.define(object, &Name::fixed(key), function.clone().into(), HIDDEN);
    function
}

/// Gives `object` its `Symbol.toStringTag`: read-only, hidden, configurable.
pub(crate) fn to_string_tag(rt: &mut Runtime, object: &Object, tag: &str) {
    let tag = rt.string(tag).into();
    let key = Name::fixed(Atom::SYMBOL_TO_STRING_TAG);
    rt.define(object, &key, tag, Flags::CONFIGURABLE);
}

/// `%IteratorPrototype%[Symbol.iterator]()`: the iterator itself.
fn return_this(_: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    Ok(this)
}

impl Runtime {
    /// ECMA-262's CreateArrayIterator.
    pub(crate) fn array_iterator(&mut self, target: Value, kind: ListKind) -> Value {
        let proto = self.intrinsic(Intrinsic::ArrayIteratorPrototype);
        let iteration = ArrayIteration {
            target,
            index: 0,
            kind,
        };
        let class = Class::ArrayIterator(Box::new(iteration));
        self.alloc_object(&proto, Vec::new(), Vec::new(), class)
            .into()
    }
}

fn array_iterator_of(call: &mut Call<'_>, this: Value, kind: ListKind) -> Completion {
    let object = call.rt.to_object(&this)?;
    Ok(call.rt.array_iterator(object.into(), kind))
}

pub(crate) fn array_values(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    array_iterator_of(call, this, ListKind::Values)
}

pub(crate) fn array_keys(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    array_iterator_of(call, this, ListKind::Keys)
}

pub(crate) fn array_entries(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    array_iterator_of(call, this, ListKind::Entries)
}

/// The state of the iterator `this` is, through `read`; a `TypeError` naming `what` when
/// `this` is not one.
fn iteration<T>(
    rt: &mut Runtime,
    this: &Value,
    what: &str,
    read: impl FnOnce(&Class) -> Option<T>,
) -> Result<T, Exception> {
    let state = rt.heap.payload::<JsObject>(this).map(JsObject::class);
    match state.and_then(read) {
        Some(state) => Ok(state),
        None => Err(rt.type_error(&format!("{what}.next needs an {what} as its this"))),
    }
}

/// `%ArrayIteratorPrototype%.next()`.
fn array_iterator_next(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    Ok(match array_iteration_step(rt, &this)? {
        Some(value) => rt.iterator_result(value, false),
        None => rt.iterator_result(Value::UNDEFINED, true),
    })
}

/// What `%ArrayIteratorPrototype%.next()` gives for the iterator `this`: the next value, or
/// `None` once it is done, without the result object.
pub(crate) fn array_iteration_step(
    rt: &mut Runtime,
    this: &Value,
) -> Result<Option<Value>, Exception> {
    let (target, index, kind) = iteration(rt, this, "Array Iterator", |class| match class {
        Class::ArrayIterator(state) => Some((state.target.clone(), state.index, state.kind)),
        _ => None,
    })?;
    let Some(object) = target.to_ref::<JsObject>() else {
        return Ok(None);
    };
    // A typed array's length is read from its view, out of bounds a `TypeError`.
    let length = match rt.typed_view(&object) {
        Some(view) => match rt.typed_length(&view) {
            Some(length) => length as u64,
            None => {
                return Err(rt.type_error("the typed array's buffer is detached or too short"));
            }
        },
        None => rt.length_of(&object)?,
    };
    if index >= length {
        if let Some(state) = array_state(rt, this) {
            state.target = Value::UNDEFINED;
        }
        return Ok(None);
    }
    if let Some(state) = array_state(rt, this) {
        state.index = index + 1;
    }
    let key = match u32::try_from(index) {
        Ok(index) => length_value(index),
        Err(_) => Value::number(index as f64),
    };
    let value = match kind {
        ListKind::Keys => key,
        ListKind::Values => rt.element(&object, index)?,
        ListKind::Entries => {
            let element = rt.element(&object, index)?;
            rt.new_array(vec![key, element]).into()
        }
    };
    Ok(Some(value))
}

fn array_state<'a>(rt: &'a mut Runtime, this: &'a Value) -> Option<&'a mut ArrayIteration> {
    match rt.heap.payload_mut::<JsObject>(this)?.class_mut() {
        Class::ArrayIterator(state) => Some(state),
        _ => None,
    }
}

/// `String.prototype[Symbol.iterator]()`.
fn string_iterator_of(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    if this.is_undefined() || this.is_null() {
        return Err(rt.type_error("String.prototype[Symbol.iterator] needs a this"));
    }
    let string = rt.to_string(&this)?;
    let proto = rt.intrinsic(Intrinsic::StringIteratorPrototype);
    let iteration = StringIteration {
        string: string.into(),
        position: 0,
    };
    let class = Class::StringIterator(Box::new(iteration));
    Ok(rt
        .alloc_object(&proto, Vec::new(), Vec::new(), class)
        .into())
}

/// `%StringIteratorPrototype%.next()`: the next code point, a surrogate pair as one.
fn string_iterator_next(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let (string, position) = iteration(rt, &this, "String Iterator", |class| match class {
        Class::StringIterator(state) => Some((state.string.clone(), state.position)),
        _ => None,
    })?;
    let Some(string) = JsString::from_value(&string) else {
        return Ok(rt.iterator_result(Value::UNDEFINED, true));
    };
    let Some(first) = string.unit(position) else {
        if let Some(Class::StringIterator(state)) = rt
            .heap
            .payload_mut::<JsObject>(&this)
            .map(JsObject::class_mut)
        {
            state.string = Value::UNDEFINED;
        }
        return Ok(rt.iterator_result(Value::UNDEFINED, true));
    };
    let second = string.unit(position + 1);
    let pair = (0xD800..0xDC00).contains(&first)
        && second.is_some_and(|second| (0xDC00..0xE000).contains(&second));
    let units = match (pair, second) {
        (true, Some(second)) => vec![first, second],
        _ => vec![first],
    };
    let point = JsString::from_utf16(&mut rt.heap, &units);
    if let Some(Class::StringIterator(state)) = rt
        .heap
        .payload_mut::<JsObject>(&this)
        .map(JsObject::class_mut)
    {
        state.position = position + units.len();
    }
    Ok(rt.iterator_result(point.into(), false))
}

/// What an iterator helper does with the values it pulls.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum HelperKind {
    Map,
    Filter,
    Take,
    Drop,
    FlatMap,
}

/// Where an iterator helper is, as ECMA-262's generator state says.
#[derive(Clone, Copy, PartialEq, Eq)]
enum HelperState {
    /// Not started: no `next` yet.
    Start,
    /// At a `Yield`.
    Yielded,
    /// In a `next` or a `return`: a call of either now throws.
    Running,
    Done,
}

/// An iterator helper: the underlying iterator and its `next`, the function it was given,
/// how many values `take` or `drop` still takes or drops, the counter, `flatMap`'s inner
/// iterator, and its state.
pub struct Helper {
    kind: HelperKind,
    iterator: Value,
    next: Value,
    function: Value,
    remaining: f64,
    counter: u64,
    inner: Option<(Value, Value)>,
    state: HelperState,
}

impl Helper {
    pub(crate) fn trace(&self, tracer: &mut Tracer<'_>) {
        tracer.value(&self.iterator);
        tracer.value(&self.next);
        tracer.value(&self.function);
        if let Some((iterator, next)) = &self.inner {
            tracer.value(iterator);
            tracer.value(next);
        }
    }
}

fn install_iterator(rt: &mut Runtime, prototype: &Object) {
    let iterator = rt.native_constructor(
        "Iterator",
        0,
        iterator_call,
        iterator_construct,
        Value::UNDEFINED,
    );
    rt.set_intrinsic(Intrinsic::Iterator, iterator.clone().into());
    rt.method(&iterator, "from", 1, from);
    rt.methods(
        prototype,
        &[
            ("drop", 1, drop_values),
            ("filter", 1, filter),
            ("flatMap", 1, flat_map),
            ("map", 1, map),
            ("take", 1, take),
            ("every", 1, every),
            ("find", 1, find),
            ("forEach", 1, for_each),
            ("some", 1, some),
            ("reduce", 1, reduce),
            ("toArray", 0, to_array),
        ],
    );
    symbol_function(
        rt,
        prototype,
        Atom::SYMBOL_ITERATOR,
        "[Symbol.iterator]",
        0,
        return_this,
    );
    let accessor = |rt: &mut Runtime, name: &str, get: NativeFn, set: NativeFn| {
        let get = rt.native_function(&format!("get {name}"), 0, get, Value::UNDEFINED);
        let set = rt.native_function(&format!("set {name}"), 1, set, Value::UNDEFINED);
        Descriptor::accessor(get.into(), set.into(), Flags::CONFIGURABLE)
    };
    let tag = accessor(rt, "[Symbol.toStringTag]", get_tag, set_tag);
    let key = Name::fixed(Atom::SYMBOL_TO_STRING_TAG);
    let defined = rt.define_own_property(prototype, &key, &tag);
    debug_assert!(matches!(defined, Ok(true)));
    let constructor = accessor(rt, "constructor", get_constructor, set_constructor);
    let defined = rt.define_own_property(prototype, &Name::fixed(Atom::CONSTRUCTOR), &constructor);
    debug_assert!(matches!(defined, Ok(true)));
    rt.define(
        &iterator,
        &Name::fixed(Atom::PROTOTYPE),
        prototype.clone().into(),
        Flags::NONE,
    );

    let helper = rt.object_with_proto(&prototype.clone().into());
    rt.set_intrinsic(Intrinsic::IteratorHelperPrototype, helper.clone().into());
    rt.methods(
        &helper,
        &[("next", 0, helper_next), ("return", 0, helper_return)],
    );
    to_string_tag(rt, &helper, "Iterator Helper");

    let wrapper = rt.object_with_proto(&prototype.clone().into());
    rt.set_intrinsic(
        Intrinsic::WrapForValidIteratorPrototype,
        wrapper.clone().into(),
    );
    rt.methods(
        &wrapper,
        &[("next", 0, wrapper_next), ("return", 0, wrapper_return)],
    );
}

fn iterator_call(call: &mut Call<'_>, _: Value, _: &[Value]) -> Completion {
    Err(call.rt.type_error("Iterator must be called with new"))
}

/// `new Iterator()`: only through a subclass.
fn iterator_construct(call: &mut Call<'_>, _: Value, _: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let own = rt.heap.get(&call.realm).intrinsic(Intrinsic::Iterator);
    if call.new_target.bits() == own.bits() {
        return Err(rt.type_error("Iterator is abstract: construct a subclass"));
    }
    let object = rt.create_from_constructor(&call.new_target, Intrinsic::IteratorPrototype)?;
    Ok(object.into())
}

fn get_tag(call: &mut Call<'_>, _: Value, _: &[Value]) -> Completion {
    Ok(call.rt.string("Iterator").into())
}

fn get_constructor(call: &mut Call<'_>, _: Value, _: &[Value]) -> Completion {
    Ok(call.rt.heap.get(&call.realm).intrinsic(Intrinsic::Iterator))
}

/// ECMA-262's SetterThatIgnoresPrototypeProperties: `this[key] = value`, as an own property
/// of `this`, refused on `%Iterator.prototype%` itself.
fn ignoring_prototype(call: &mut Call<'_>, this: Value, key: &Name, value: Value) -> Completion {
    let rt = &mut *call.rt;
    let home = rt
        .heap
        .get(&call.realm)
        .intrinsic(Intrinsic::IteratorPrototype);
    let Some(object) = this.to_ref::<JsObject>() else {
        return Err(rt.type_error("the setter needs an object as its this"));
    };
    if this.bits() == home.bits() {
        let message = format!(
            "cannot assign {} of Iterator.prototype",
            rt.describe(key.atom())
        );
        return Err(rt.type_error(&message));
    }
    match rt.get_own_property(&object, key.atom())? {
        None => rt.create_data_property(&object, key, value)?,
        Some(_) => rt.set_v(&this, key, value, true)?,
    }
    Ok(Value::UNDEFINED)
}

fn set_tag(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let key = Name::fixed(Atom::SYMBOL_TO_STRING_TAG);
    ignoring_prototype(call, this, &key, super::arg(args, 0))
}

fn set_constructor(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let key = Name::fixed(Atom::CONSTRUCTOR);
    ignoring_prototype(call, this, &key, super::arg(args, 0))
}

impl Runtime {
    /// ECMA-262's GetIteratorDirect: `object` and its `next`.
    fn iterator_direct(&mut self, object: &Value) -> Result<(Value, Value), Exception> {
        let next = self.word("next");
        let next = self.get_v(object, next.atom())?;
        Ok((object.clone(), next))
    }

    /// ECMA-262's GetIteratorFlattenable: the iterator `value` gives, or `value` itself when
    /// it has no `Symbol.iterator`. A primitive is refused, a string too unless
    /// `strings`.
    pub(crate) fn iterator_flattenable(
        &mut self,
        value: &Value,
        strings: bool,
    ) -> Result<(Value, Value), Exception> {
        let is_string = crate::string::JsString::from_value(value).is_some();
        if !value.is::<JsObject>() && !(strings && is_string) {
            return Err(self.type_error("the value is not an iterator or an iterable object"));
        }
        let iterator = match self.get_method(value, Atom::SYMBOL_ITERATOR)? {
            None => value.clone(),
            Some(method) => self.call(&method, value, &[])?,
        };
        if !iterator.is::<JsObject>() {
            return Err(self.type_error("the iterator is not an object"));
        }
        self.iterator_direct(&iterator)
    }

    /// ECMA-262's IteratorStep without reading the value: whether there was one.
    fn iterator_advance(&mut self, iterator: &Value, next: &Value) -> Result<bool, Exception> {
        self.charge(1)?;
        let result = self.iterator_next(iterator, next, None)?;
        Ok(!self.iterator_complete(&result)?)
    }

    /// `error`, after closing `iterator` as ECMA-262's IteratorClose does after a throw;
    /// a limit that ends the call ends it without closing.
    fn closing(&mut self, iterator: &Value, error: Exception) -> Exception {
        if error.terminated.is_some() {
            return error;
        }
        match self.iterator_close_quietly(iterator) {
            Ok(()) => error,
            Err(limit) => limit,
        }
    }
}

/// `this` as the object a method of `Iterator.prototype` works on, or a `TypeError`.
fn this_object(rt: &mut Runtime, this: &Value, method: &str) -> Result<(), Exception> {
    match this.is::<JsObject>() {
        true => Ok(()),
        false => Err(rt.type_error(&format!(
            "Iterator.prototype.{method} needs an object as its this"
        ))),
    }
}

/// The function a method was given, or a `TypeError` once the iterator is closed.
fn function_or_close(
    rt: &mut Runtime,
    this: &Value,
    function: &Value,
    method: &str,
) -> Result<(), Exception> {
    if rt.is_callable(function) {
        return Ok(());
    }
    let error = rt.type_error(&format!("Iterator.prototype.{method} needs a function"));
    Err(rt.closing(this, error))
}

/// Makes a helper of `kind` over `this`.
fn helper(
    rt: &mut Runtime,
    this: &Value,
    kind: HelperKind,
    function: Value,
    remaining: f64,
) -> Completion {
    let (iterator, next) = rt.iterator_direct(this)?;
    let proto = rt.intrinsic(Intrinsic::IteratorHelperPrototype);
    let helper = Helper {
        kind,
        iterator,
        next,
        function,
        remaining,
        counter: 0,
        inner: None,
        state: HelperState::Start,
    };
    let class = Class::IteratorHelper(Box::new(helper));
    Ok(rt
        .alloc_object(&proto, Vec::new(), Vec::new(), class)
        .into())
}

fn with_function(
    call: &mut Call<'_>,
    this: Value,
    args: &[Value],
    kind: HelperKind,
    method: &str,
) -> Completion {
    let rt = &mut *call.rt;
    this_object(rt, &this, method)?;
    let function = super::arg(args, 0);
    function_or_close(rt, &this, &function, method)?;
    helper(rt, &this, kind, function, 0.0)
}

fn map(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    with_function(call, this, args, HelperKind::Map, "map")
}

fn filter(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    with_function(call, this, args, HelperKind::Filter, "filter")
}

fn flat_map(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    with_function(call, this, args, HelperKind::FlatMap, "flatMap")
}

/// `take` and `drop`: the limit, a number neither NaN nor negative, or a `RangeError` once
/// the iterator is closed.
fn with_limit(
    call: &mut Call<'_>,
    this: Value,
    args: &[Value],
    kind: HelperKind,
    method: &str,
) -> Completion {
    let rt = &mut *call.rt;
    this_object(rt, &this, method)?;
    let limit = match rt.to_number(&super::arg(args, 0)) {
        Ok(limit) => limit,
        Err(error) => return Err(rt.closing(&this, error)),
    };
    let beyond = limit.is_finite() && limit > 9_007_199_254_740_991.0;
    if limit.is_nan() || beyond || limit.trunc() < 0.0 {
        let error = rt.range_error(&format!(
            "Iterator.prototype.{method} needs a limit of 0 or more"
        ));
        return Err(rt.closing(&this, error));
    }
    helper(rt, &this, kind, Value::UNDEFINED, limit.trunc())
}

fn take(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    with_limit(call, this, args, HelperKind::Take, "take")
}

fn drop_values(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    with_limit(call, this, args, HelperKind::Drop, "drop")
}

fn helper_state<'a>(rt: &'a mut Runtime, this: &'a Value) -> Option<&'a mut Helper> {
    match rt.heap.payload_mut::<JsObject>(this)?.class_mut() {
        Class::IteratorHelper(helper) => Some(helper),
        _ => None,
    }
}

/// The helper `this` is, with what its `next` or `return` reads, set running; a
/// `TypeError` when it is no helper or is running.
fn start(rt: &mut Runtime, this: &Value, method: &str) -> Result<HelperState, Exception> {
    let Some(helper) = helper_state(rt, this) else {
        let message =
            format!("%IteratorHelperPrototype%.{method} needs an Iterator Helper as its this");
        return Err(rt.type_error(&message));
    };
    let state = helper.state;
    if state == HelperState::Running {
        return Err(rt.type_error("the iterator helper is running"));
    }
    if state != HelperState::Done {
        helper.state = HelperState::Running;
    }
    Ok(state)
}

fn set_state(rt: &mut Runtime, this: &Value, state: HelperState) {
    if let Some(helper) = helper_state(rt, this) {
        helper.state = state;
    }
}

/// What a helper's closure does up to its next `Yield`: the value it yields, or `None`
/// once it completes.
fn advance(rt: &mut Runtime, this: &Value) -> Result<Option<Value>, Exception> {
    let helper = helper_state(rt, this).expect("an iterator helper");
    let (kind, iterator, next, function) = (
        helper.kind,
        helper.iterator.clone(),
        helper.next.clone(),
        helper.function.clone(),
    );
    let counted = |rt: &mut Runtime| {
        let helper = helper_state(rt, this).expect("an iterator helper");
        helper.counter += 1;
        super::number((helper.counter - 1) as f64)
    };
    match kind {
        HelperKind::Map => {
            let Some(value) = rt.iterator_step(&iterator, &next)? else {
                return Ok(None);
            };
            let counter = counted(rt);
            match rt.call(&function, &Value::UNDEFINED, &[value, counter]) {
                Ok(mapped) => Ok(Some(mapped)),
                Err(error) => Err(rt.closing(&iterator, error)),
            }
        }
        HelperKind::Filter => loop {
            let Some(value) = rt.iterator_step(&iterator, &next)? else {
                return Ok(None);
            };
            let counter = counted(rt);
            match rt.call(&function, &Value::UNDEFINED, &[value.clone(), counter]) {
                Ok(selected) if rt.to_boolean(&selected) => return Ok(Some(value)),
                Ok(_) => {}
                Err(error) => return Err(rt.closing(&iterator, error)),
            }
        },
        HelperKind::Take => {
            let helper = helper_state(rt, this).expect("an iterator helper");
            if helper.remaining == 0.0 {
                rt.iterator_close(&iterator)?;
                return Ok(None);
            }
            if helper.remaining != f64::INFINITY {
                helper.remaining -= 1.0;
            }
            rt.iterator_step(&iterator, &next)
        }
        HelperKind::Drop => {
            loop {
                let helper = helper_state(rt, this).expect("an iterator helper");
                if helper.remaining == 0.0 {
                    break;
                }
                if helper.remaining != f64::INFINITY {
                    helper.remaining -= 1.0;
                }
                if !rt.iterator_advance(&iterator, &next)? {
                    return Ok(None);
                }
            }
            rt.iterator_step(&iterator, &next)
        }
        HelperKind::FlatMap => loop {
            let inner = helper_state(rt, this)
                .expect("an iterator helper")
                .inner
                .clone();
            if let Some((inner, inner_next)) = inner {
                match rt.iterator_step(&inner, &inner_next) {
                    Ok(Some(value)) => return Ok(Some(value)),
                    Ok(None) => helper_state(rt, this).expect("an iterator helper").inner = None,
                    Err(error) => return Err(rt.closing(&iterator, error)),
                }
                continue;
            }
            let Some(value) = rt.iterator_step(&iterator, &next)? else {
                return Ok(None);
            };
            let counter = counted(rt);
            let inner = rt
                .call(&function, &Value::UNDEFINED, &[value, counter])
                .and_then(|mapped| rt.iterator_flattenable(&mapped, false));
            match inner {
                Ok(inner) => {
                    helper_state(rt, this).expect("an iterator helper").inner = Some(inner)
                }
                Err(error) => return Err(rt.closing(&iterator, error)),
            }
        },
    }
}

/// `%IteratorHelperPrototype%.next()`.
fn helper_next(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    if start(rt, &this, "next")? == HelperState::Done {
        return Ok(rt.iterator_result(Value::UNDEFINED, true));
    }
    match advance(rt, &this) {
        Ok(Some(value)) => {
            set_state(rt, &this, HelperState::Yielded);
            Ok(rt.iterator_result(value, false))
        }
        Ok(None) => {
            set_state(rt, &this, HelperState::Done);
            Ok(rt.iterator_result(Value::UNDEFINED, true))
        }
        Err(error) => {
            set_state(rt, &this, HelperState::Done);
            Err(error)
        }
    }
}

/// `%IteratorHelperPrototype%.return()`: closes what the helper iterates, once.
fn helper_return(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let state = start(rt, &this, "return")?;
    if state == HelperState::Done {
        return Ok(rt.iterator_result(Value::UNDEFINED, true));
    }
    let helper = helper_state(rt, &this).expect("an iterator helper");
    let (iterator, inner) = (helper.iterator.clone(), helper.inner.take());
    let closed = match inner {
        Some((inner, _)) => match rt.iterator_close(&inner) {
            Ok(()) => rt.iterator_close(&iterator),
            Err(error) => Err(rt.closing(&iterator, error)),
        },
        None => rt.iterator_close(&iterator),
    };
    set_state(rt, &this, HelperState::Done);
    closed?;
    Ok(rt.iterator_result(Value::UNDEFINED, true))
}

/// The record of the iterator `this` wraps, or a `TypeError`.
fn wrapped(rt: &mut Runtime, this: &Value) -> Result<(Value, Value), Exception> {
    match rt.heap.payload::<JsObject>(this).map(JsObject::class) {
        Some(Class::WrappedIterator(record)) => Ok((record[0].clone(), record[1].clone())),
        _ => Err(rt.type_error("the method needs an iterator Iterator.from wrapped as its this")),
    }
}

fn wrapper_next(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    let (iterator, next) = wrapped(call.rt, &this)?;
    call.rt.call(&next, &iterator, &[])
}

fn wrapper_return(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let (iterator, _) = wrapped(rt, &this)?;
    let name = rt.word("return");
    match rt.get_method(&iterator, name.atom())? {
        None => Ok(rt.iterator_result(Value::UNDEFINED, true)),
        Some(method) => rt.call(&method, &iterator, &[]),
    }
}

/// `Iterator.from(value)`: an iterator that inherits from `Iterator.prototype` as it is, any
/// other wrapped.
fn from(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let (iterator, next) = rt.iterator_flattenable(&super::arg(args, 0), true)?;
    let constructor = rt.heap.get(&call.realm).intrinsic(Intrinsic::Iterator);
    if rt.ordinary_has_instance(&constructor, &iterator)? {
        return Ok(iterator);
    }
    let proto = rt.intrinsic(Intrinsic::WrapForValidIteratorPrototype);
    let class = Class::WrappedIterator(Box::new([iterator, next]));
    Ok(rt
        .alloc_object(&proto, Vec::new(), Vec::new(), class)
        .into())
}

/// What `every`, `find`, `forEach` and `some` do with what the callback gives.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Consume {
    Every,
    Find,
    ForEach,
    Some,
}

fn consume(
    call: &mut Call<'_>,
    this: Value,
    args: &[Value],
    how: Consume,
    method: &str,
) -> Completion {
    let rt = &mut *call.rt;
    this_object(rt, &this, method)?;
    let function = super::arg(args, 0);
    function_or_close(rt, &this, &function, method)?;
    let (iterator, next) = rt.iterator_direct(&this)?;
    let mut counter: u64 = 0;
    while let Some(value) = rt.iterator_step(&iterator, &next)? {
        let args = [value.clone(), super::number(counter as f64)];
        let result = match rt.call(&function, &Value::UNDEFINED, &args) {
            Ok(result) => result,
            Err(error) => return Err(rt.closing(&iterator, error)),
        };
        let found = rt.to_boolean(&result);
        let early = match how {
            Consume::Every if !found => Some(Value::boolean(false)),
            Consume::Some if found => Some(Value::boolean(true)),
            Consume::Find if found => Some(value),
            _ => None,
        };
        if let Some(early) = early {
            rt.iterator_close(&iterator)?;
            return Ok(early);
        }
        counter += 1;
    }
    Ok(match how {
        Consume::Every => Value::boolean(true),
        Consume::Some => Value::boolean(false),
        Consume::Find | Consume::ForEach => Value::UNDEFINED,
    })
}

fn every(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    consume(call, this, args, Consume::Every, "every")
}

fn find(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    consume(call, this, args, Consume::Find, "find")
}

fn for_each(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    consume(call, this, args, Consume::ForEach, "forEach")
}

fn some(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    consume(call, this, args, Consume::Some, "some")
}

fn reduce(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    this_object(rt, &this, "reduce")?;
    let reducer = super::arg(args, 0);
    function_or_close(rt, &this, &reducer, "reduce")?;
    let (iterator, next) = rt.iterator_direct(&this)?;
    let (mut accumulator, mut counter) = match args.get(1) {
        Some(initial) => (initial.clone(), 0u64),
        None => match rt.iterator_step(&iterator, &next)? {
            Some(first) => (first, 1),
            None => return Err(rt.type_error("reduce of an empty iterator with no initial value")),
        },
    };
    while let Some(value) = rt.iterator_step(&iterator, &next)? {
        let args = [accumulator, value, super::number(counter as f64)];
        accumulator = match rt.call(&reducer, &Value::UNDEFINED, &args) {
            Ok(result) => result,
            Err(error) => return Err(rt.closing(&iterator, error)),
        };
        counter += 1;
    }
    Ok(accumulator)
}

fn to_array(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    this_object(rt, &this, "toArray")?;
    let (iterator, next) = rt.iterator_direct(&this)?;
    let values = rt.iterator_to_list(&iterator, &next)?;
    Ok(rt.new_array(values).into())
}
