//! Arrays: their `length`, and the elements of a fast array.
//!
//! An array's `length` is its first property. A fast array keeps its elements in a vector
//! beside its slots, and its `length` may be past the last of them: the indices between are
//! holes, as an array made with a length or one whose last element was deleted has. It
//! becomes an ordinary array, whose elements are properties like any other, as soon as it
//! would have a hole before its last element, an accessor, an element with other
//! attributes than an assignment gives, a read-only `length`, or stops being extensible.

use super::{Class, Descriptor, Flags, JsObject, Object, length_value};
use crate::atom::{Atom, Name};
use crate::heap::Value;
use crate::limits::Terminated;
use crate::realm::Intrinsic;
use crate::runtime::{Exception, Runtime};
use crate::shape::Prop;

/// The slot of an array's `length`.
const LENGTH: u32 = 0;

impl Runtime {
    /// A new array of `elements`, whose prototype is the current realm's `%Array.prototype%`.
    pub fn new_array(&mut self, elements: Vec<Value>) -> Object {
        let proto = self.intrinsic(Intrinsic::ArrayPrototype);
        self.array_with_proto(&proto, elements)
    }

    pub(crate) fn array_with_proto(&mut self, proto: &Value, elements: Vec<Value>) -> Object {
        let length = Prop {
            key: Name::fixed(Atom::LENGTH),
            flags: Flags::WRITABLE,
        };
        let count = u32::try_from(elements.len()).expect("an array's length is below 2^32");
        let slots = vec![length_value(count)];
        self.alloc_object(proto, vec![length], slots, Class::Array(Some(elements)))
    }

    /// ECMA-262's IsArray: whether `value` is an array.
    pub fn is_array(&mut self, value: &Value) -> Result<bool, Exception> {
        let mut value = value.clone();
        // Through a chain of proxies, a step at a time.
        while self.proxy(&value).is_some() {
            self.charge(1)?;
            value = self.proxy_parts(&value)?.0.into();
        }
        let object = self.heap.payload::<JsObject>(&value);
        Ok(object.is_some_and(|object| matches!(object.class, Class::Array(_))))
    }

    /// The `length` of an array.
    pub fn array_length(&self, array: &Object) -> u32 {
        let length = self.heap.get(array).slots[LENGTH as usize].as_number();
        length.expect("an array's length is a number") as u32
    }

    fn set_array_length(&mut self, array: &Object, length: u32) {
        self.set_slot(array, LENGTH, length_value(length));
    }

    fn fast_elements_mut<'a>(&'a mut self, array: &'a Object) -> Option<&'a mut Vec<Value>> {
        match &mut self.heap.get_mut(array).class {
            Class::Array(elements) => elements.as_mut(),
            _ => None,
        }
    }

    /// Makes the elements of a fast array ordinary properties. Any other object stays as
    /// it is. The properties are counted against the memory cap before they are made: 40
    /// bytes of shape and 8 of slot each.
    pub(crate) fn array_to_ordinary_properties(
        &mut self,
        object: &Object,
    ) -> Result<(), Exception> {
        let Some(count) = self.heap.get(object).fast_elements().map(<[Value]>::len) else {
            return Ok(());
        };
        if !self.fits(48 * count as u64) {
            return Err(Exception::terminated(Terminated::Memory));
        }
        let payload: &mut JsObject = self.heap.get_mut(object);
        let Class::Array(elements) = &mut payload.class else {
            return Ok(());
        };
        let Some(elements) = elements.take() else {
            return Ok(());
        };
        // One shape of its own, not a shared one for each element.
        self.own_shape(object);
        for (index, value) in (0..).zip(elements) {
            let key = Name::index(index).expect("a fast array has fewer than 2^31 elements");
            self.add_property(object, &key, Flags::ALL, value);
        }
        Ok(())
    }

    /// The array's `[[DefineOwnProperty]]`: `length` follows the indices, and takes the
    /// elements above it away when it is set lower.
    pub(super) fn array_define_own_property(
        &mut self,
        array: &Object,
        key: &Name,
        descriptor: &Descriptor,
    ) -> Result<bool, Exception> {
        if key.atom() == Atom::LENGTH {
            return self.array_define_length(array, key, descriptor);
        }
        let Some(index) = self.array_index(key.atom()) else {
            return Ok(self.ordinary_define_own_property(array, key, descriptor));
        };
        if let Some(elements) = self.fast_elements_mut(array) {
            let count = elements.len() as u32;
            let appends = Descriptor::data(Value::UNDEFINED, Flags::ALL);
            let same_attributes = |other: &Descriptor| {
                (
                    descriptor.writable,
                    descriptor.enumerable,
                    descriptor.configurable,
                ) == (other.writable, other.enumerable, other.configurable)
            };
            if index < count && descriptor.keeps_plain() {
                if let Some(value) = &descriptor.value {
                    elements[index as usize] = value.clone();
                }
                return Ok(true);
            }
            let fits = Atom::from_index(index + 1).is_some();
            if index == count && fits && !descriptor.is_accessor() && same_attributes(&appends) {
                elements.push(descriptor.value.clone().unwrap_or(Value::UNDEFINED));
                let length = self.array_length(array).max(count + 1);
                self.set_array_length(array, length);
                self.heap.reaccount(array);
                return Ok(true);
            }
            self.array_to_ordinary_properties(array)?;
        }
        let length = self.array_length(array);
        if index >= length && !self.length_is_writable(array) {
            return Ok(false);
        }
        if !self.ordinary_define_own_property(array, key, descriptor) {
            return Ok(false);
        }
        if index >= length {
            self.set_array_length(array, index + 1);
        }
        Ok(true)
    }

    fn length_is_writable(&self, array: &Object) -> bool {
        let shape = self.heap.get(&self.heap.get(array).shape);
        shape.props()[LENGTH as usize].flags.has(Flags::WRITABLE)
    }

    /// ECMA-262's ArraySetLength.
    fn array_define_length(
        &mut self,
        array: &Object,
        key: &Name,
        descriptor: &Descriptor,
    ) -> Result<bool, Exception> {
        if descriptor.writable == Some(false) {
            self.array_to_ordinary_properties(array)?;
        }
        let Some(value) = &descriptor.value else {
            return Ok(self.ordinary_define_own_property(array, key, descriptor));
        };
        let number = self.to_length_number(value)?;
        let new_length = luna_js_num::to_uint32(number);
        if f64::from(new_length) != number {
            return Err(self.range_error("Invalid array length"));
        }
        let old_length = self.array_length(array);
        let with_length = |length| Descriptor {
            value: Some(length_value(length)),
            ..descriptor.clone()
        };
        if new_length >= old_length {
            // A fast array keeps the holes up to the new length past its elements.
            return Ok(self.ordinary_define_own_property(array, key, &with_length(new_length)));
        }
        if !self.length_is_writable(array) {
            return Ok(false);
        }
        // Read-only only once the elements are gone: deleting them needs it writable.
        let keeps_writable = Descriptor {
            writable: None,
            ..with_length(new_length)
        };
        if !self.ordinary_define_own_property(array, key, &keeps_writable) {
            return Ok(false);
        }
        let mut reached = new_length;
        if let Some(elements) = self.fast_elements_mut(array) {
            elements.truncate(new_length as usize);
            fit(elements);
            self.heap.reaccount(array);
        } else {
            // From the last element down, stopping at the first that cannot be deleted.
            let mut above: Vec<(u32, Name)> = Vec::new();
            for key in self.own_property_keys(array)? {
                match self.array_index(key.atom()) {
                    Some(index) if index >= new_length => above.push((index, key)),
                    _ => {}
                }
            }
            above.reverse();
            let keys: Vec<Name> = above.iter().map(|(_, key)| key.clone()).collect();
            let deleted = self.delete_while_configurable(array, &keys);
            if let Some((index, _)) = above.get(deleted) {
                reached = index + 1;
            }
            self.set_array_length(array, reached);
        }
        if descriptor.writable == Some(false) {
            let read_only = Descriptor {
                writable: Some(false),
                ..Descriptor::default()
            };
            self.ordinary_define_own_property(array, key, &read_only);
        }
        Ok(reached == new_length)
    }

    /// The number a new `length` is given as.
    fn to_length_number(&mut self, value: &Value) -> Result<f64, Exception> {
        // ToUint32 and ToNumber of the same value: each runs the value's conversion.
        let first = self.to_number(value)?;
        let second = self.to_number(value)?;
        Ok(if luna_js_num::to_uint32(first) as f64 == second {
            second
        } else {
            f64::NAN
        })
    }
}

/// Gives back what a fast array's vector holds once it shrank below a quarter of it,
/// keeping room for twice what it has: the copy is paid for by the elements taken out.
pub(crate) fn fit(elements: &mut Vec<Value>) {
    if elements.capacity() > 64 && elements.len() < elements.capacity() / 4 {
        elements.shrink_to(2 * elements.len());
    }
}
