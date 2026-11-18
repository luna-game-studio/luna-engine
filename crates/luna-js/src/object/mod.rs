//! Objects: a shape, a slot for each of the shape's properties, and what the object's class
//! adds. The ordinary internal methods of ECMA-262 are methods of [`Runtime`], since a getter
//! or a setter runs code; a class that behaves otherwise (an array, so far) answers where
//! each method looks at the class first.

#![forbid(unsafe_code)]

mod array;
mod function;
mod private;
mod proxy;
mod typed_array;

use crate::atom::{Atom, Key, Name, array_index};
use crate::bigint::BigInt;
use crate::heap::{Accounted, Copier, Kind, Ref, References, Trace, Tracer, Value};
use crate::interp::VarRef;
use crate::runtime::{Exception, Room, Runtime};
use crate::shape::{Prop, Shape, Shapes};
use crate::string::{JsString, comparison_units};

pub use crate::shape::Flags;
pub use function::{Bound, Call, Completion, Function, NativeFn};
pub(crate) use function::{Callee, FunctionKind, function_to_string, throw_type_error};
pub(crate) use private::PrivateKind;
pub use proxy::Proxy;

/// A reference to an object.
pub type Object = Ref<JsObject>;

/// After this many deletions and changes of attributes an object gets a shape of its own.
const OWN_SHAPE_RESHAPES: u8 = 8;
/// With this many properties an object gets a shape of its own: looking for a shared shape
/// with one more key compares them all.
const OWN_SHAPE_PROPS: usize = 128;

/// What kind of object this is, with the data the kind adds to an ordinary object.
pub enum Class {
    Ordinary,
    /// The elements, while the array is fast: no hole, and every element a writable,
    /// enumerable, configurable data property. They are then not in the shape, and the
    /// array is extensible with a writable `length` equal to their count.
    Array(Option<Vec<Value>>),
    Function(Box<Function>),
    BoundFunction(Box<Bound>),
    Arguments,
    /// The variables a sloppy direct eval declares in a function, which only names reach.
    VarScope,
    Error,
    /// A wrapper of the boolean it holds; so the next four of their primitives.
    Boolean(Value),
    Number(Value),
    String(Value),
    Symbol(Value),
    BigInt(Value),
    /// A `Date`: its time value.
    Date(f64),
    /// A `RegExp` object: its compiled pattern.
    RegExp(Ref<crate::builtins::regexp::Pattern>),
    /// A RegExp String Iterator, as `matchAll` makes one.
    RegExpStringIterator(Box<crate::builtins::regexp::RegExpIteration>),
    Map(Box<crate::builtins::map::Table>),
    Set(Box<crate::builtins::map::Table>),
    /// A `Map` or `Set` iterator.
    MapIterator(Box<crate::builtins::map::Iteration>),
    WeakMap(Box<crate::builtins::weak::WeakTable>),
    WeakSet(Box<crate::builtins::weak::WeakTable>),
    /// A `WeakRef`: its target, until it dies.
    WeakRef(Box<Option<crate::heap::Weak>>),
    FinalizationRegistry(Box<crate::builtins::finalization_registry::Registry>),
    /// An `ArrayBuffer` or a `SharedArrayBuffer`: its bytes.
    ArrayBuffer(Box<crate::builtins::array_buffer::Buffer>),
    /// A typed array: its buffer, where it looks in it and its element type.
    TypedArray(Box<crate::builtins::array_buffer::View>),
    /// A `DataView`: its buffer and where it looks in it.
    DataView(Box<crate::builtins::array_buffer::View>),
    Promise(Box<crate::builtins::promise::PromiseData>),
    Proxy(Box<Proxy>),
    Generator(Box<crate::interp::generator::GeneratorData>),
    AsyncGenerator,
    IteratorHelper(Box<crate::builtins::iterator::Helper>),
    /// What `Iterator.from` wraps: an iterator and its `next`.
    WrappedIterator(Box<[Value; 2]>),
    /// A module namespace object: its module and the names it exports, sorted.
    ModuleNamespace(Box<crate::module::Namespace>),
    /// An object of an Intl constructor, with its internal slots.
    #[cfg(feature = "intl")]
    Intl(Box<crate::intl::Slots>),
    ArrayIterator(Box<crate::builtins::iterator::ArrayIteration>),
    StringIterator(Box<crate::builtins::iterator::StringIteration>),
    /// What only the engine reads: what a native function keeps for one promise or call.
    Record(Box<Vec<Value>>),
}

/// An object.
pub struct JsObject {
    shape: Ref<Shape>,
    /// The value of each data property of the shape, and the [`Accessor`] of each accessor.
    slots: Vec<Value>,
    class: Class,
    extensible: bool,
    /// How often a property was deleted or its attributes changed, while the shape is shared.
    reshapes: u8,
    /// Whether the prototype can never change: `%Object.prototype%`'s.
    fixed_proto: bool,
    /// Whether an inline cache reads through the object as a prototype: a change of its
    /// shape starts a new prototype epoch.
    pub(crate) watched: bool,
}

impl JsObject {
    /// The object's shape.
    pub fn shape(&self) -> &Ref<Shape> {
        &self.shape
    }

    /// The object's class.
    pub fn class(&self) -> &Class {
        &self.class
    }

    pub(crate) fn class_mut(&mut self) -> &mut Class {
        &mut self.class
    }

    pub(crate) fn set_extensible(&mut self, extensible: bool) {
        self.extensible = extensible;
    }

    /// The value of each data property and the accessor of each accessor, by slot.
    pub(crate) fn slots(&self) -> &[Value] {
        &self.slots
    }

    pub(crate) fn slots_mut(&mut self) -> &mut [Value] {
        &mut self.slots
    }

    /// Whether properties can be added.
    pub(crate) fn extensible(&self) -> bool {
        self.extensible
    }

    /// The elements, when the object is an array that keeps them out of its shape.
    pub fn fast_elements(&self) -> Option<&[Value]> {
        match &self.class {
            Class::Array(Some(elements)) => Some(elements),
            _ => None,
        }
    }
}

impl Accounted for JsObject {
    const SIZE: u64 = 96;

    fn extra(&self) -> u64 {
        let class = match &self.class {
            // What the vector holds, which a pop or a lower length keeps until it shrinks.
            Class::Array(Some(elements)) => 8 * elements.capacity() as u64,
            Class::Function(function) => function.accounted(),
            Class::BoundFunction(bound) => 56 + 8 * bound.args.len() as u64,
            Class::ArrayIterator(_) | Class::StringIterator(_) => 24,
            Class::Generator(generator) => generator.accounted(),
            Class::Promise(promise) => promise.accounted(),
            Class::Record(values) => 8 * values.len() as u64,
            Class::RegExpStringIterator(_) => 40,
            Class::Proxy(_) => 24,
            Class::IteratorHelper(_) => 96,
            Class::WrappedIterator(_) => 16,
            Class::Map(table) | Class::Set(table) => table.accounted(),
            Class::MapIterator(_) => 40,
            Class::WeakMap(table) | Class::WeakSet(table) => table.accounted(),
            Class::WeakRef(_) => 16,
            Class::ArrayBuffer(buffer) => 40 + buffer.accounted(),
            Class::TypedArray(_) | Class::DataView(_) => 40,
            Class::FinalizationRegistry(registry) => registry.accounted(),
            Class::ModuleNamespace(namespace) => namespace.size(),
            #[cfg(feature = "intl")]
            Class::Intl(slots) => slots.accounted(),
            _ => 0,
        };
        8 * self.slots.len() as u64 + class
    }
}

impl Trace for JsObject {
    type Holds = References;
    const KIND: Kind = Kind::Object;

    fn trace(&self, tracer: &mut Tracer<'_>) {
        tracer.cell(&self.shape);
        self.slots.iter().for_each(|slot| tracer.value(slot));
        match &self.class {
            Class::Array(Some(elements)) => elements.iter().for_each(|value| tracer.value(value)),
            Class::Function(function) => function.trace(tracer),
            Class::BoundFunction(bound) => {
                tracer.value(&bound.target);
                tracer.value(&bound.end);
                tracer.value(&bound.this);
                bound.args.iter().for_each(|value| tracer.value(value));
            }
            Class::Boolean(value)
            | Class::Number(value)
            | Class::String(value)
            | Class::Symbol(value)
            | Class::BigInt(value) => tracer.value(value),
            Class::ArrayIterator(state) => tracer.value(&state.target),
            Class::StringIterator(state) => tracer.value(&state.string),
            Class::Generator(generator) => generator.trace(tracer),
            Class::Promise(promise) => promise.trace(tracer),
            Class::Record(values) => values.iter().for_each(|value| tracer.value(value)),
            Class::RegExp(pattern) => tracer.cell(pattern),
            Class::RegExpStringIterator(iteration) => iteration.trace(tracer),
            Class::Proxy(proxy) => proxy.trace(tracer),
            Class::IteratorHelper(helper) => helper.trace(tracer),
            Class::WrappedIterator(record) => record.iter().for_each(|value| tracer.value(value)),
            Class::Map(table) | Class::Set(table) => table.trace(tracer),
            Class::MapIterator(state) => tracer.value(&state.target),
            Class::WeakMap(table) | Class::WeakSet(table) => table.trace(tracer),
            Class::FinalizationRegistry(registry) => registry.trace(tracer),
            Class::TypedArray(view) | Class::DataView(view) => tracer.cell(&view.buffer),
            Class::ModuleNamespace(namespace) => namespace.trace(tracer),
            #[cfg(feature = "intl")]
            Class::Intl(slots) => slots.trace(tracer),
            _ => {}
        }
    }

    const COPIES: bool = true;

    fn copy(&self, copier: &mut Copier<'_>) -> JsObject {
        JsObject {
            shape: copier.cell(&self.shape),
            slots: self.slots.iter().map(|slot| copier.value(slot)).collect(),
            class: self.class.copy(copier),
            extensible: self.extensible,
            reshapes: self.reshapes,
            fixed_proto: self.fixed_proto,
            watched: false,
        }
    }
}

impl Class {
    /// What a copy of an object of this class into another heap cannot keep, when it
    /// cannot: what the host lends or shares, what refers to its holders weakly, and what
    /// is in the middle of running.
    pub fn refusal(&self) -> Option<&'static str> {
        use crate::builtins::array_buffer::Data;
        match self {
            Class::ArrayBuffer(buffer) => match buffer.data {
                Data::External(_) => Some("an external buffer"),
                Data::Shared(_) => Some("a SharedArrayBuffer"),
                Data::Owned(_) | Data::Detached => None,
            },
            Class::Promise(promise) if promise.has_reactions() => {
                Some("a pending promise with reactions")
            }
            Class::Generator(_) | Class::AsyncGenerator => Some("a generator"),
            Class::RegExpStringIterator(_)
            | Class::MapIterator(_)
            | Class::IteratorHelper(_)
            | Class::ArrayIterator(_)
            | Class::StringIterator(_) => Some("an iterator"),
            Class::WeakMap(table) | Class::WeakSet(table) if !table.is_empty() => {
                Some("a WeakMap or a WeakSet with entries")
            }
            Class::WeakRef(_) => Some("a WeakRef"),
            Class::FinalizationRegistry(_) => Some("a FinalizationRegistry"),
            #[cfg(feature = "intl")]
            Class::Intl(_) => Some("an object of Intl"),
            _ => None,
        }
    }

    /// The class's copy for the heap `copier` copies into; never one [`Class::refusal`]
    /// refuses.
    fn copy(&self, copier: &mut Copier<'_>) -> Class {
        let refused = || unreachable!("an object a template cannot hold was copied");
        match self {
            Class::Ordinary => Class::Ordinary,
            Class::Array(elements) => Class::Array(
                (elements.as_ref()).map(|all| all.iter().map(|v| copier.value(v)).collect()),
            ),
            Class::Function(function) => Class::Function(Box::new(function.copy(copier))),
            Class::BoundFunction(bound) => Class::BoundFunction(Box::new(bound.copy(copier))),
            Class::Arguments => Class::Arguments,
            Class::VarScope => Class::VarScope,
            Class::Error => Class::Error,
            Class::Boolean(value) => Class::Boolean(copier.value(value)),
            Class::Number(value) => Class::Number(copier.value(value)),
            Class::String(value) => Class::String(copier.value(value)),
            Class::Symbol(value) => Class::Symbol(copier.value(value)),
            Class::BigInt(value) => Class::BigInt(copier.value(value)),
            Class::Date(time) => Class::Date(*time),
            Class::RegExp(pattern) => Class::RegExp(copier.cell(pattern)),
            Class::Map(table) => Class::Map(Box::new(table.copy(copier))),
            Class::Set(table) => Class::Set(Box::new(table.copy(copier))),
            Class::ArrayBuffer(buffer) => Class::ArrayBuffer(Box::new(buffer.copy())),
            Class::TypedArray(view) => Class::TypedArray(Box::new(view.copy(copier))),
            Class::DataView(view) => Class::DataView(Box::new(view.copy(copier))),
            Class::Promise(promise) => Class::Promise(Box::new(promise.copy(copier))),
            Class::Proxy(proxy) => Class::Proxy(Box::new(proxy.copy(copier))),
            Class::WrappedIterator(record) => {
                Class::WrappedIterator(Box::new(record.each_ref().map(|v| copier.value(v))))
            }
            Class::ModuleNamespace(namespace) => {
                Class::ModuleNamespace(Box::new(namespace.copy(copier)))
            }
            Class::Record(values) => {
                Class::Record(Box::new(values.iter().map(|v| copier.value(v)).collect()))
            }
            Class::WeakMap(table) => Class::WeakMap(Box::new(table.copy_empty())),
            Class::WeakSet(table) => Class::WeakSet(Box::new(table.copy_empty())),
            Class::RegExpStringIterator(_)
            | Class::MapIterator(_)
            | Class::WeakRef(_)
            | Class::FinalizationRegistry(_)
            | Class::Generator(_)
            | Class::AsyncGenerator
            | Class::IteratorHelper(_)
            | Class::ArrayIterator(_)
            | Class::StringIterator(_) => refused(),
            #[cfg(feature = "intl")]
            Class::Intl(_) => refused(),
        }
    }
}

/// What the slot of an accessor property holds.
pub struct Accessor {
    /// The getter, or `undefined`.
    pub get: Value,
    /// The setter, or `undefined`.
    pub set: Value,
}

impl Accounted for Accessor {
    const SIZE: u64 = 48;
}

impl Trace for Accessor {
    type Holds = References;
    const KIND: Kind = Kind::Internal;

    fn trace(&self, tracer: &mut Tracer<'_>) {
        tracer.value(&self.get);
        tracer.value(&self.set);
    }

    const COPIES: bool = true;

    fn copy(&self, copier: &mut Copier<'_>) -> Accessor {
        Accessor {
            get: copier.value(&self.get),
            set: copier.value(&self.set),
        }
    }
}

/// A property descriptor: each field is present or absent, as in ECMA-262.
#[derive(Clone, Default, Debug)]
pub struct Descriptor {
    pub value: Option<Value>,
    pub get: Option<Value>,
    pub set: Option<Value>,
    pub writable: Option<bool>,
    pub enumerable: Option<bool>,
    pub configurable: Option<bool>,
}

impl Descriptor {
    /// A data descriptor with every field: `value` and each attribute of `flags` or its
    /// absence.
    pub fn data(value: Value, flags: Flags) -> Descriptor {
        Descriptor {
            value: Some(value),
            writable: Some(flags.has(Flags::WRITABLE)),
            enumerable: Some(flags.has(Flags::ENUMERABLE)),
            configurable: Some(flags.has(Flags::CONFIGURABLE)),
            ..Descriptor::default()
        }
    }

    /// An accessor descriptor with every field.
    pub fn accessor(get: Value, set: Value, flags: Flags) -> Descriptor {
        Descriptor {
            get: Some(get),
            set: Some(set),
            enumerable: Some(flags.has(Flags::ENUMERABLE)),
            configurable: Some(flags.has(Flags::CONFIGURABLE)),
            ..Descriptor::default()
        }
    }

    /// Whether the descriptor has a getter or a setter field.
    pub fn is_accessor(&self) -> bool {
        self.get.is_some() || self.set.is_some()
    }

    /// Whether the descriptor has a value or a writable field.
    pub fn is_data(&self) -> bool {
        self.value.is_some() || self.writable.is_some()
    }

    /// Whether the descriptor would leave a writable, enumerable, configurable data property
    /// as it is but for its value.
    fn keeps_plain(&self) -> bool {
        let off = Some(false);
        !self.is_accessor()
            && self.writable != off
            && self.enumerable != off
            && self.configurable != off
    }

    /// The attributes a new property gets from this descriptor.
    fn new_flags(&self) -> Flags {
        Flags::NONE
            .set(Flags::WRITABLE, self.writable == Some(true))
            .set(Flags::ENUMERABLE, self.enumerable == Some(true))
            .set(Flags::CONFIGURABLE, self.configurable == Some(true))
            .set(Flags::ACCESSOR, self.is_accessor())
    }
}

/// ECMA-262's SameValue: like `===`, but NaN is itself and 0 is not -0.
pub fn same_value(a: &Value, b: &Value) -> bool {
    if let (Some(x), Some(y)) = (a.as_number(), b.as_number()) {
        return x.to_bits() == y.to_bits() || (x.is_nan() && y.is_nan());
    }
    match (JsString::from_value(a), JsString::from_value(b)) {
        (Some(x), Some(y)) => x == y,
        _ => match (BigInt::from_value(a), BigInt::from_value(b)) {
            (Some(x), Some(y)) => x.limbs() == y.limbs(),
            _ => a.bits() == b.bits(),
        },
    }
}

/// Where an object keeps an own property.
#[derive(Clone, Copy)]
enum Own {
    /// In the slot of this number, with these attributes.
    Slot(u32, Flags),
    /// Among a fast array's elements.
    Element(u32),
    /// A String object's code unit: read-only, enumerable and not configurable.
    Char(u32),
}

/// The unsigned integer `number` as a value: an int32 when it is one.
pub fn length_value(number: u32) -> Value {
    i32::try_from(number).map_or_else(|_| Value::number(f64::from(number)), Value::int32)
}

/// The keys `[[OwnPropertyKeys]]` lists, counted against the memory cap for as long as
/// they are held, iterated or not.
pub struct Keys {
    list: Vec<Name>,
    _room: Ref<Room>,
}

impl Keys {
    /// The list, no longer counted.
    pub fn into_vec(self) -> Vec<Name> {
        self.list
    }
}

impl std::ops::Deref for Keys {
    type Target = Vec<Name>;

    fn deref(&self) -> &Vec<Name> {
        &self.list
    }
}

impl std::ops::DerefMut for Keys {
    fn deref_mut(&mut self) -> &mut Vec<Name> {
        &mut self.list
    }
}

impl IntoIterator for Keys {
    type Item = Name;
    type IntoIter = KeysIter;

    fn into_iter(self) -> KeysIter {
        KeysIter {
            keys: self.list.into_iter(),
            _room: self._room,
        }
    }
}

/// The keys of [`Keys`], counted against the memory cap until the last is taken.
pub struct KeysIter {
    keys: std::vec::IntoIter<Name>,
    _room: Ref<Room>,
}

impl Iterator for KeysIter {
    type Item = Name;

    fn next(&mut self) -> Option<Name> {
        self.keys.next()
    }
}

impl Runtime {
    // Creating objects.

    pub(crate) fn alloc_object(
        &mut self,
        proto: &Value,
        props: Vec<Prop>,
        slots: Vec<Value>,
        class: Class,
    ) -> Object {
        let shape = self.shapes.of(&mut self.heap, proto, props);
        self.heap.alloc(JsObject {
            shape,
            slots,
            class,
            extensible: true,
            reshapes: 0,
            fixed_proto: false,
            watched: false,
        })
    }

    /// A new ordinary object whose prototype is `proto`: an object or `null`.
    pub fn object_with_proto(&mut self, proto: &Value) -> Object {
        self.alloc_object(proto, Vec::new(), Vec::new(), Class::Ordinary)
    }

    /// A String object of `string` whose prototype is `proto`: its code units and its
    /// `length` are read-only properties.
    pub(crate) fn string_object(&mut self, proto: &Value, string: JsString) -> Object {
        let length = Prop {
            key: Name::fixed(Atom::LENGTH),
            flags: Flags::NONE,
        };
        let slots = vec![length_value(string.len() as u32)];
        self.alloc_object(proto, vec![length], slots, Class::String(string.into()))
    }

    /// A new ordinary object whose prototype is the current realm's `%Object.prototype%`.
    pub fn new_object(&mut self) -> Object {
        let proto = self.intrinsic(crate::realm::Intrinsic::ObjectPrototype);
        self.object_with_proto(&proto)
    }

    /// The object's shape.
    pub fn shape(&self, object: &Object) -> Ref<Shape> {
        self.heap.get(object).shape.clone()
    }

    /// What `atom` reads as in a message: the integer, the string's first 64 code units, or
    /// `Symbol(description)` cut as short.
    pub fn describe(&self, atom: Atom) -> String {
        let text = |string: &JsString| {
            let (text, cut) = crate::interp::shown(string);
            text + cut
        };
        match self.atoms.key(atom) {
            Key::Index(index) => index.to_string(),
            Key::String(string) => text(string),
            Key::Symbol(description) => {
                format!("Symbol({})", description.map(text).unwrap_or_default())
            }
        }
    }

    /// The array index `atom` is: an integer below 2^32 - 1.
    pub(crate) fn array_index(&self, atom: Atom) -> Option<u32> {
        match self.atoms.key(atom) {
            Key::Index(index) => Some(index),
            Key::String(string) => array_index(string).filter(|index| *index != u32::MAX),
            Key::Symbol(_) => None,
        }
    }

    // How an object stores its properties.

    fn own(&self, object: &Object, atom: Atom) -> Option<Own> {
        let payload = self.heap.get(object);
        if let (Some(elements), Some(index)) = (payload.fast_elements(), atom.index())
            && (index as usize) < elements.len()
        {
            return Some(Own::Element(index));
        }
        if let (Class::String(string), Some(index)) = (&payload.class, atom.index())
            && JsString::from_value(string).is_some_and(|string| (index as usize) < string.len())
        {
            return Some(Own::Char(index));
        }
        let (slot, flags) = self.heap.get(&payload.shape).find(atom)?;
        Some(Own::Slot(slot, flags))
    }

    fn slot(&self, object: &Object, slot: u32) -> Value {
        self.heap.get(object).slots[slot as usize].clone()
    }

    fn set_slot(&mut self, object: &Object, slot: u32, value: Value) {
        self.heap.get_mut(object).slots[slot as usize] = value;
    }

    /// The value of the data property in `slot`.
    fn data(&self, object: &Object, slot: u32, flags: Flags) -> Value {
        let held = self.slot(object, slot);
        match flags.has(Flags::VARREF) {
            true => {
                let cell = self.heap.payload::<VarRef>(&held);
                cell.expect("a variable reference").0.clone()
            }
            false => held,
        }
    }

    fn set_data(&mut self, object: &Object, slot: u32, flags: Flags, value: Value) {
        if !flags.has(Flags::VARREF) {
            return self.set_slot(object, slot, value);
        }
        let held = self.slot(object, slot);
        let cell = self.heap.payload_mut::<VarRef>(&held);
        cell.expect("a variable reference").0 = value;
    }

    fn accessor(&self, object: &Object, slot: u32) -> (Value, Value) {
        let cell = &self.heap.get(object).slots[slot as usize];
        let accessor = self.heap.payload::<Accessor>(cell);
        let accessor = accessor.expect("an accessor property's slot holds its functions");
        (accessor.get.clone(), accessor.set.clone())
    }

    /// The descriptor of what `own` found.
    fn describe_own(&mut self, object: &Object, own: Own) -> Descriptor {
        match own {
            Own::Char(index) => {
                let Class::String(string) = &self.heap.get(object).class else {
                    unreachable!("a code unit of a String object")
                };
                let string = JsString::from_value(string).expect("a String object's string");
                let unit = string
                    .unit(index as usize)
                    .expect("an index inside the string");
                let value = JsString::from_utf16(&mut self.heap, &[unit]).into();
                Descriptor::data(value, Flags::ENUMERABLE)
            }
            Own::Element(index) => {
                let elements = self.heap.get(object).fast_elements();
                let value = elements.expect("a fast array")[index as usize].clone();
                Descriptor::data(value, Flags::ALL)
            }
            Own::Slot(slot, flags) if flags.has(Flags::ACCESSOR) => {
                let (get, set) = self.accessor(object, slot);
                Descriptor::accessor(get, set, flags)
            }
            Own::Slot(slot, flags) => Descriptor::data(self.data(object, slot, flags), flags),
        }
    }

    /// Gives `object` a shape of its own, a copy of the one it has, if it shares one.
    pub(crate) fn own_shape(&mut self, object: &Object) -> Ref<Shape> {
        let shape = self.shape(object);
        if !self.heap.get(&shape).is_shared() {
            return shape;
        }
        let own = Shapes::own(&mut self.heap, &shape);
        self.heap.get_mut(object).shape = own.clone();
        own
    }

    /// Before a deletion or a change of attributes: the object's own shape to change in
    /// place, or `None` while the object still shares its shape.
    fn shape_to_change(&mut self, object: &Object) -> Option<Ref<Shape>> {
        let shape = self.shape(object);
        if !self.heap.get(&shape).is_shared() {
            return Some(shape);
        }
        let payload = self.heap.get_mut(object);
        payload.reshapes += 1;
        (payload.reshapes > OWN_SHAPE_RESHAPES).then(|| self.own_shape(object))
    }

    /// Sets the shape of `object` to the shared one of `proto` and `props`.
    fn share_shape(&mut self, object: &Object, proto: &Value, props: Vec<Prop>) {
        let shape = self.shapes.of(&mut self.heap, proto, props);
        self.heap.get_mut(object).shape = shape;
    }

    /// Adds a property the object does not have, with what its slot holds.
    pub(crate) fn add_property(&mut self, object: &Object, key: &Name, flags: Flags, slot: Value) {
        self.reshaped(object);
        let shape = self.shape(object);
        let (shared, count) = {
            let shape = self.heap.get(&shape);
            (shape.is_shared(), shape.len())
        };
        if shared && count < OWN_SHAPE_PROPS {
            let next = self.shapes.add(&mut self.heap, &shape, key, flags);
            self.heap.get_mut(object).shape = next;
        } else {
            let own = self.own_shape(object);
            self.heap.get_mut(&own).push(key.clone(), flags);
            self.heap.reaccount(&own);
        }
        self.heap.get_mut(object).slots.push(slot);
        self.heap.reaccount(object);
    }

    /// Deletes the property in `slot`: the object gets a shape of its own, as in QuickJS.
    fn remove_property(&mut self, object: &Object, slot: u32) {
        self.reshaped(object);
        let own = self.own_shape(object);
        // The keys after it move down and the index is built again: a unit for each 4.
        self.owed += self.heap.get(&own).len() as u64 / 4;
        self.heap.get_mut(&own).remove(slot);
        self.heap.reaccount(&own);
        self.heap.get_mut(object).slots.remove(slot as usize);
        self.heap.reaccount(object);
    }

    /// Deletes the properties `keys` of `object`, in their order, up to the first that is
    /// not configurable, and returns how many went. The object's properties are moved
    /// once, however many go.
    pub(crate) fn delete_while_configurable(&mut self, object: &Object, keys: &[Name]) -> usize {
        let mut gone = vec![false; self.heap.get(object).slots.len()];
        let mut count = 0;
        for key in keys {
            match self.own(object, key.atom()) {
                Some(Own::Slot(slot, flags)) if flags.has(Flags::CONFIGURABLE) => {
                    gone[slot as usize] = true;
                }
                Some(_) => break,
                None => {}
            }
            count += 1;
        }
        if gone.contains(&true) {
            self.reshaped(object);
            let shape = self.own_shape(object);
            self.owed += self.heap.get(&shape).len() as u64 / 4;
            self.heap.get_mut(&shape).remove_all(&gone);
            self.heap.reaccount(&shape);
            let mut slots = gone.iter();
            let payload = self.heap.get_mut(object);
            payload
                .slots
                .retain(|_| !slots.next().expect("a mark for each slot"));
            self.heap.reaccount(object);
        }
        count
    }

    fn reflag_property(&mut self, object: &Object, slot: u32, flags: Flags) {
        self.reshaped(object);
        match self.shape_to_change(object) {
            Some(own) => self.heap.get_mut(&own).reflag(slot, flags),
            None => {
                let shape = self.shape(object);
                let shape = self.heap.get(&shape);
                let mut props = shape.props().to_vec();
                props[slot as usize].flags = flags;
                let proto = shape.proto().clone();
                self.share_shape(object, &proto, props);
            }
        }
    }

    // The internal methods.

    /// `[[GetPrototypeOf]]`: an object or `null`.
    pub fn get_prototype_of(&mut self, object: &Object) -> Result<Value, Exception> {
        if self.is_proxy(object) {
            return self.proxy_get_prototype_of(object);
        }
        Ok(self.proto(object))
    }

    pub(crate) fn proto(&self, object: &Object) -> Value {
        self.heap.get(&self.heap.get(object).shape).proto().clone()
    }

    /// `[[SetPrototypeOf]]`: whether `proto`, an object or `null`, is now the prototype.
    pub fn set_prototype_of(&mut self, object: &Object, proto: &Value) -> Result<bool, Exception> {
        if self.is_proxy(object) {
            return self.proxy_set_prototype_of(object, proto);
        }
        if self.proto(object).bits() == proto.bits() {
            return Ok(true);
        }
        let payload = self.heap.get(object);
        if !payload.extensible || payload.fixed_proto {
            return Ok(false);
        }
        let mut above = proto.to_ref::<JsObject>();
        while let Some(ancestor) = above {
            if Ref::ptr_eq(&ancestor, object) {
                return Ok(false);
            }
            // A proxy's prototype is its trap's to say: the walk stops there.
            if self.is_proxy(&ancestor) {
                break;
            }
            self.charge(1)?;
            above = self.proto(&ancestor).to_ref();
        }
        self.reshaped(object);
        match self.shape_to_change(object) {
            Some(own) => self.heap.get_mut(&own).set_proto(proto.clone()),
            None => {
                let shape = self.shape(object);
                let props = self.heap.get(&shape).props().to_vec();
                self.share_shape(object, proto, props);
            }
        }
        Ok(true)
    }

    /// Makes the prototype of `object` one that `[[SetPrototypeOf]]` never changes.
    pub(crate) fn fix_prototype(&mut self, object: &Object) {
        self.heap.get_mut(object).fixed_proto = true;
    }

    /// `[[IsExtensible]]`.
    pub fn is_extensible(&mut self, object: &Object) -> Result<bool, Exception> {
        if self.is_proxy(object) {
            return self.proxy_is_extensible(object);
        }
        Ok(self.heap.get(object).extensible)
    }

    /// `[[PreventExtensions]]`.
    pub fn prevent_extensions(&mut self, object: &Object) -> Result<bool, Exception> {
        if self.is_proxy(object) {
            return self.proxy_prevent_extensions(object);
        }
        // A typed array whose length can change keeps its extensibility.
        if let Some(view) = self.typed_view(object)
            && !self.typed_fixed_length(&view)
        {
            return Ok(false);
        }
        self.array_to_ordinary_properties(object)?;
        self.heap.get_mut(object).extensible = false;
        Ok(true)
    }

    /// `[[GetOwnProperty]]`: a descriptor with every field of its kind, or `None`.
    pub fn get_own_property(
        &mut self,
        object: &Object,
        atom: Atom,
    ) -> Result<Option<Descriptor>, Exception> {
        if self.is_proxy(object) {
            return self.proxy_get_own_property(object, atom);
        }
        if let Some((view, index)) = self.typed_key(object, atom) {
            return Ok(self.typed_own_property(&view, index));
        }
        if self.namespace_key(object, atom) {
            let value = self.namespace_value(object, atom)?;
            let flags = Flags::WRITABLE.with(Flags::ENUMERABLE);
            return Ok(value.map(|value| Descriptor::data(value, flags)));
        }
        let own = self.own(object, atom);
        Ok(own.map(|own| self.describe_own(object, own)))
    }

    /// `[[DefineOwnProperty]]`: whether the property is now as `descriptor` says.
    pub fn define_own_property(
        &mut self,
        object: &Object,
        key: &Name,
        descriptor: &Descriptor,
    ) -> Result<bool, Exception> {
        match self.heap.get(object).class {
            Class::Array(_) => self.array_define_own_property(object, key, descriptor),
            Class::Proxy(_) => self.proxy_define_own_property(object, key, descriptor),
            Class::ModuleNamespace(_) if self.namespace_key(object, key.atom()) => {
                self.namespace_define(object, key, descriptor)
            }
            Class::TypedArray(_) => match self.typed_key(object, key.atom()) {
                Some((view, index)) => self.typed_define(&view, index, descriptor),
                None => Ok(self.ordinary_define_own_property(object, key, descriptor)),
            },
            _ => Ok(self.ordinary_define_own_property(object, key, descriptor)),
        }
    }

    /// ECMA-262's ValidateAndApplyPropertyDescriptor on an ordinary object's property.
    pub(crate) fn ordinary_define_own_property(
        &mut self,
        object: &Object,
        key: &Name,
        descriptor: &Descriptor,
    ) -> bool {
        let undefined = || Value::UNDEFINED;
        let Some(own) = self.own(object, key.atom()) else {
            if !self.heap.get(object).extensible {
                return false;
            }
            let slot = if descriptor.is_accessor() {
                let get = descriptor.get.clone().unwrap_or_else(undefined);
                let set = descriptor.set.clone().unwrap_or_else(undefined);
                self.heap.alloc(Accessor { get, set }).into()
            } else {
                descriptor.value.clone().unwrap_or_else(undefined)
            };
            self.add_property(object, key, descriptor.new_flags(), slot);
            return true;
        };
        if let Own::Char(_) = own {
            // A code unit never changes: only a descriptor it already matches is accepted.
            let current = self.describe_own(object, own).value;
            let same = |value: &Value| current.as_ref().is_some_and(|unit| same_value(value, unit));
            return descriptor.configurable != Some(true)
                && descriptor.enumerable != Some(false)
                && descriptor.writable != Some(true)
                && !descriptor.is_accessor()
                && descriptor.value.as_ref().is_none_or(same);
        }
        let Own::Slot(slot, flags) = own else {
            // An element of a fast array: the array's own method changes it, or converts
            // the array first.
            unreachable!("a fast array defines its elements itself");
        };
        if flags.has(Flags::VARREF) {
            // An element of `arguments` that is a parameter: defined as the plain property
            // it reads as. A value it is given is the parameter's too; then it is the
            // parameter's again, unless it became an accessor or read-only.
            let (cell, value) = (self.slot(object, slot), self.data(object, slot, flags));
            self.set_slot(object, slot, value);
            self.reflag_property(object, slot, flags.without(Flags::VARREF));
            let defined = self.ordinary_define_own_property(object, key, descriptor);
            if let (true, false, Some(value)) =
                (defined, descriptor.is_accessor(), &descriptor.value)
            {
                let parameter = self.heap.payload_mut::<VarRef>(&cell);
                parameter.expect("a variable reference").0 = value.clone();
            }
            let parted =
                defined && (descriptor.is_accessor() || descriptor.writable == Some(false));
            if let (true, false, Some(value)) =
                (defined, descriptor.is_accessor(), &descriptor.value)
            {
                // The parameter gets the value, also when this ends the sharing.
                let parameter = self.heap.payload_mut::<VarRef>(&cell);
                parameter.expect("a variable reference").0 = value.clone();
            }
            if let (false, Some(Own::Slot(slot, flags))) = (parted, self.own(object, key.atom())) {
                self.set_slot(object, slot, cell);
                self.reflag_property(object, slot, flags.with(Flags::VARREF));
            }
            return defined;
        }
        let is_accessor = flags.has(Flags::ACCESSOR);
        let differs = |field: Option<bool>, flag| field.is_some_and(|on| on != flags.has(flag));
        if !flags.has(Flags::CONFIGURABLE) {
            if descriptor.configurable == Some(true)
                || differs(descriptor.enumerable, Flags::ENUMERABLE)
                || (descriptor.is_accessor() && !is_accessor)
                || (descriptor.is_data() && is_accessor)
            {
                return false;
            }
            if let Some(value) = &descriptor.value {
                // A long string compared with the value is owed as fuel.
                let current = self.slot(object, slot);
                self.owed += comparison_units(value, &current, false);
            }
            if is_accessor {
                let (get, set) = self.accessor(object, slot);
                let changes = |field: &Option<Value>, current| {
                    field.as_ref().is_some_and(|new| !same_value(new, current))
                };
                if changes(&descriptor.get, &get) || changes(&descriptor.set, &set) {
                    return false;
                }
            } else if !flags.has(Flags::WRITABLE) {
                let current = self.slot(object, slot);
                let changes = descriptor.value.as_ref();
                if descriptor.writable == Some(true)
                    || changes.is_some_and(|new| !same_value(new, &current))
                {
                    return false;
                }
            }
        }

        let mut new_flags = flags;
        if descriptor.is_accessor() {
            let (mut get, mut set) = match is_accessor {
                true => self.accessor(object, slot),
                false => (undefined(), undefined()),
            };
            get = descriptor.get.clone().unwrap_or(get);
            set = descriptor.set.clone().unwrap_or(set);
            let cell = self.heap.alloc(Accessor { get, set });
            self.set_slot(object, slot, cell.into());
            new_flags = flags.without(Flags::WRITABLE).with(Flags::ACCESSOR);
        } else if descriptor.is_data() && is_accessor {
            let value = descriptor.value.clone().unwrap_or_else(undefined);
            self.set_slot(object, slot, value);
            new_flags = flags.without(Flags::ACCESSOR);
        } else if let Some(value) = &descriptor.value {
            self.set_slot(object, slot, value.clone());
        }
        let fields = [
            (descriptor.writable, Flags::WRITABLE),
            (descriptor.enumerable, Flags::ENUMERABLE),
            (descriptor.configurable, Flags::CONFIGURABLE),
        ];
        for (field, flag) in fields {
            if let Some(on) = field {
                new_flags = new_flags.set(flag, on);
            }
        }
        if new_flags != flags {
            self.reflag_property(object, slot, new_flags);
        }
        true
    }

    /// `[[HasProperty]]`.
    pub fn has_property(&mut self, object: &Object, atom: Atom) -> Result<bool, Exception> {
        let mut current = object.clone();
        loop {
            if self.is_proxy(&current) {
                return self.proxy_has_property(&current, atom);
            }
            if let Some((view, index)) = self.typed_key(&current, atom) {
                return Ok(self.valid_index(&view, index).is_some());
            }
            if self.namespace_key(&current, atom) {
                return Ok(self.namespace_has(&current, atom));
            }
            if self.own(&current, atom).is_some() {
                return Ok(true);
            }
            let Some(proto) = self.proto(&current).to_ref() else {
                return Ok(false);
            };
            self.charge(1)?;
            current = proto;
        }
    }

    /// `[[Get]]`: the value of the property `atom` of `object` or of the first object of its
    /// prototype chain that has one, a getter being called with `receiver` as `this`.
    pub fn get(&mut self, object: &Object, atom: Atom, receiver: &Value) -> Completion {
        let mut current = object.clone();
        loop {
            if self.is_proxy(&current) {
                return self.proxy_get(&current, atom, receiver);
            }
            if let Some((view, index)) = self.typed_key(&current, atom) {
                return Ok(self.typed_get(&view, index));
            }
            if self.namespace_key(&current, atom) {
                return Ok(self
                    .namespace_value(&current, atom)?
                    .unwrap_or(Value::UNDEFINED));
            }
            match self.own(&current, atom) {
                Some(Own::Slot(slot, flags)) if flags.has(Flags::ACCESSOR) => {
                    let (get, _) = self.accessor(&current, slot);
                    return match get.is_undefined() {
                        true => Ok(get),
                        false => self.call(&get, receiver, &[]),
                    };
                }
                Some(Own::Slot(slot, flags)) => return Ok(self.data(&current, slot, flags)),
                Some(own @ (Own::Element(_) | Own::Char(_))) => {
                    let found = self.describe_own(&current, own);
                    return Ok(found.value.expect("an element is a data property"));
                }
                None => {}
            }
            let Some(proto) = self.proto(&current).to_ref() else {
                return Ok(Value::UNDEFINED);
            };
            self.charge(1)?;
            current = proto;
        }
    }

    /// `[[Set]]`: whether the property `key` was set to `value`, on `receiver` unless a
    /// setter of the prototype chain took it.
    pub fn set(
        &mut self,
        object: &Object,
        key: &Name,
        value: Value,
        receiver: &Value,
    ) -> Result<bool, Exception> {
        let mut current = object.clone();
        loop {
            if self.is_proxy(&current) {
                return self.proxy_set(&current, key, value, receiver);
            }
            if matches!(self.heap.get(&current).class, Class::ModuleNamespace(_)) {
                return Ok(false);
            }
            if let Some((view, index)) = self.typed_key(&current, key.atom()) {
                if current.is(receiver) {
                    self.typed_set(&view, index, &value)?;
                    return Ok(true);
                }
                if self.valid_index(&view, index).is_none() {
                    return Ok(true);
                }
                // The element is a writable data property: the receiver gets the value.
                break;
            }
            match self.own(&current, key.atom()) {
                Some(Own::Slot(slot, flags)) if flags.has(Flags::ACCESSOR) => {
                    let (_, set) = self.accessor(&current, slot);
                    if set.is_undefined() {
                        return Ok(false);
                    }
                    self.call(&set, receiver, &[value])?;
                    return Ok(true);
                }
                Some(Own::Slot(slot, flags)) => {
                    if !flags.has(Flags::WRITABLE) {
                        return Ok(false);
                    }
                    // The receiver's own writable data property: its value is all that
                    // changes, but for an array's length, which takes elements with it.
                    let is_length = || matches!(self.heap.get(&current).class, Class::Array(_));
                    if current.is(receiver) && !(key.atom() == Atom::LENGTH && is_length()) {
                        self.set_data(&current, slot, flags, value);
                        return Ok(true);
                    }
                    break;
                }
                Some(Own::Element(index)) if current.is(receiver) => {
                    let payload = self.heap.get_mut(&current);
                    if let Class::Array(Some(elements)) = &mut payload.class {
                        elements[index as usize] = value;
                    }
                    return Ok(true);
                }
                Some(Own::Element(_)) => break,
                Some(Own::Char(_)) => return Ok(false),
                None => {}
            }
            let Some(proto) = self.proto(&current).to_ref() else {
                break;
            };
            self.charge(1)?;
            current = proto;
        }
        // A writable data property was found, or none: the receiver gets the value.
        let Some(receiver) = receiver.to_ref::<JsObject>() else {
            return Ok(false);
        };
        let descriptor = match self.get_own_property(&receiver, key.atom())? {
            Some(existing) if existing.is_accessor() || existing.writable != Some(true) => {
                return Ok(false);
            }
            Some(_) => Descriptor {
                value: Some(value),
                ..Descriptor::default()
            },
            None => Descriptor::data(value, Flags::ALL),
        };
        self.define_own_property(&receiver, key, &descriptor)
    }

    /// `[[Delete]]`: whether the object has no property `atom` any more.
    pub fn delete(&mut self, object: &Object, atom: Atom) -> Result<bool, Exception> {
        if self.is_proxy(object) {
            return self.proxy_delete(object, atom);
        }
        if let Some((view, index)) = self.typed_key(object, atom) {
            return Ok(self.valid_index(&view, index).is_none());
        }
        if self.namespace_key(object, atom) {
            return Ok(!self.namespace_has(object, atom));
        }
        if let Some(Own::Element(index)) = self.own(object, atom) {
            if let Class::Array(Some(elements)) = &mut self.heap.get_mut(object).class
                && index as usize + 1 == elements.len()
            {
                // The last element: a hole past the others, which the array keeps fast.
                elements.pop();
                array::fit(elements);
                self.heap.reaccount(object);
                return Ok(true);
            }
            // A hole: the array keeps its other elements as ordinary properties.
            self.array_to_ordinary_properties(object)?;
        }
        match self.own(object, atom) {
            Some(Own::Slot(_, flags)) if !flags.has(Flags::CONFIGURABLE) => Ok(false),
            Some(Own::Char(_)) => Ok(false),
            Some(Own::Slot(slot, _)) => {
                self.remove_property(object, slot);
                Ok(true)
            }
            _ => Ok(true),
        }
    }

    /// `[[OwnPropertyKeys]]`: the array indices in ascending order, then the other strings
    /// and then the symbols, each in the order the properties were created.
    /// The list is counted against the memory cap while it is held.
    pub fn own_property_keys(&mut self, object: &Object) -> Result<Keys, Exception> {
        if self.is_proxy(object) {
            return self.proxy_own_property_keys(object);
        }
        let payload = self.heap.get(object);
        // A string object's indices are keys too.
        let elements = match &payload.class {
            Class::String(string) => JsString::from_value(string).map_or(0, |string| string.len()),
            Class::TypedArray(_) => self.typed_element_count(payload),
            _ => payload.fast_elements().map_or(0, <[Value]>::len),
        } as u32;
        let exports = match &payload.class {
            Class::ModuleNamespace(namespace) => namespace.names.len() as u64,
            _ => 0,
        };
        let count = elements as u64 + exports + self.heap.get(&payload.shape).props().len() as u64;
        self.charge(count)?;
        let room = self.room(count * Room::KEY)?;
        let payload = self.heap.get(object);
        let (mut indices, mut strings, mut symbols) = (Vec::new(), Vec::new(), Vec::new());
        for prop in self.heap.get(&payload.shape).props() {
            match self.atoms.key(prop.key.atom()) {
                // A class's private names are no keys of the object's.
                Key::Symbol(_) if prop.key.symbol().is_some_and(|symbol| symbol.is_private()) => {}
                Key::Symbol(_) => symbols.push(prop.key.clone()),
                _ => match self.array_index(prop.key.atom()) {
                    Some(index) => indices.push((index, prop.key.clone())),
                    None => strings.push(prop.key.clone()),
                },
            }
        }
        indices.sort_by_key(|(index, _)| *index);
        if let Class::ModuleNamespace(namespace) = &payload.class {
            // The exports, sorted, then the symbols.
            strings.clone_from(&namespace.names);
            indices.clear();
        }
        let mut keys: Vec<Name> = (0..elements).filter_map(Name::index).collect();
        keys.extend(indices.into_iter().map(|(_, key)| key));
        keys.extend(strings);
        keys.extend(symbols);
        Ok(Keys {
            list: keys,
            _room: room,
        })
    }

    // ECMA-262's SetIntegrityLevel and TestIntegrityLevel.

    fn set_integrity_level(&mut self, object: &Object, frozen: bool) -> Result<bool, Exception> {
        if !self.prevent_extensions(object)? {
            return Ok(false);
        }
        for key in self.own_property_keys(object)? {
            // Each key may change the object's layout: the charge sees the cap passed.
            self.charge(1)?;
            let Some(current) = self.get_own_property(object, key.atom())? else {
                continue;
            };
            let fixed = Descriptor {
                configurable: Some(false),
                writable: (frozen && !current.is_accessor()).then_some(false),
                ..Descriptor::default()
            };
            if !self.define_own_property(object, &key, &fixed)? {
                let key = self.describe(key.atom());
                return Err(self.type_error(&format!("cannot redefine property '{key}'")));
            }
        }
        Ok(true)
    }

    fn test_integrity_level(&mut self, object: &Object, frozen: bool) -> Result<bool, Exception> {
        if self.is_extensible(object)? {
            return Ok(false);
        }
        for key in self.own_property_keys(object)? {
            self.charge(1)?;
            if let Some(current) = self.get_own_property(object, key.atom())?
                && (current.configurable == Some(true)
                    || (frozen && current.writable == Some(true)))
            {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Makes the object not extensible and every property not configurable.
    pub fn seal(&mut self, object: &Object) -> Result<bool, Exception> {
        self.set_integrity_level(object, false)
    }

    /// Seals the object and makes every data property read-only.
    pub fn freeze(&mut self, object: &Object) -> Result<bool, Exception> {
        self.set_integrity_level(object, true)
    }

    /// Whether the object is not extensible and has no configurable property.
    pub fn is_sealed(&mut self, object: &Object) -> Result<bool, Exception> {
        self.test_integrity_level(object, false)
    }

    /// Whether the object is sealed and has no writable property.
    pub fn is_frozen(&mut self, object: &Object) -> Result<bool, Exception> {
        self.test_integrity_level(object, true)
    }
}
