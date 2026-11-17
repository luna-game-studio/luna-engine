//! Typed arrays' internal methods (ECMA-262's integer-indexed exotic objects): a key that is
//! a canonical numeric string reads and writes an element of the buffer as it is now, and
//! never reaches the prototype; any other key is an ordinary property.

#![forbid(unsafe_code)]

use super::{Class, Descriptor, Flags, JsObject, Object};
use crate::atom::{Atom, Key};
use crate::builtins::array_buffer::{Data, Element, View};
use crate::heap::Value;
use crate::runtime::{Exception, Runtime};
use crate::string::JsString;

impl Runtime {
    /// The view of `object`, when it is a typed array.
    pub(crate) fn typed_view(&self, object: &Object) -> Option<View> {
        match self.heap.get(object).class() {
            Class::TypedArray(view) => Some(View::clone(view)),
            _ => None,
        }
    }

    /// ECMA-262's TypedArrayLength of a view not out of bounds; `None` when it is.
    pub(crate) fn typed_length(&self, view: &View) -> Option<usize> {
        self.view_bytes(view)
            .map(|bytes| bytes / view.element.size())
    }

    /// ECMA-262's CanonicalNumericIndexString of the key `atom`: the Number whose text it
    /// is, `-0` for `"-0"`, or `None` for a key that is no such text or a symbol.
    pub(crate) fn numeric_index(&self, atom: Atom) -> Option<f64> {
        let string = match self.atoms.key(atom) {
            Key::Index(index) => return Some(f64::from(index)),
            Key::String(string) => string.clone(),
            Key::Symbol(_) => return None,
        };
        canonical_numeric(&string)
    }

    /// ECMA-262's IsValidIntegerIndex: the element `index` names, if the view has it now.
    pub(crate) fn valid_index(&self, view: &View, index: f64) -> Option<usize> {
        if index.fract() != 0.0 || (index == 0.0 && index.is_sign_negative()) || index < 0.0 {
            return None;
        }
        let length = self.typed_length(view)?;
        (index < length as f64).then_some(index as usize)
    }

    /// The element `index` of `object` when it is a typed array of Numbers over a buffer of
    /// its own or the host's that has the element: what `[[Get]]` gives, without a key.
    #[inline]
    pub(crate) fn typed_element(&self, object: &Value, index: i32) -> Option<Value> {
        let Class::TypedArray(view) = self.heap.payload::<JsObject>(object)?.class() else {
            return None;
        };
        let bytes = match &self.buffer(&view.buffer).data {
            Data::Owned(bytes) => &bytes[..],
            Data::External(external) => external.bytes(),
            _ => return None,
        };
        let at = element_at(view, bytes.len(), index)?;
        let read = |n: usize| &bytes[at..at + n];
        let int = |int: i32| Some(Value::int32(int));
        match view.element {
            Element::Float32 => {
                let x = f32::from_le_bytes(read(4).try_into().ok()?);
                Some(crate::builtins::number(f64::from(x)))
            }
            Element::Float64 => {
                let x = f64::from_le_bytes(read(8).try_into().ok()?);
                Some(crate::builtins::number(x))
            }
            Element::Int32 => int(i32::from_le_bytes(read(4).try_into().ok()?)),
            Element::Uint8 | Element::Uint8Clamped => int(i32::from(bytes[at])),
            Element::Int8 => int(i32::from(bytes[at].cast_signed())),
            Element::Int16 => int(i32::from(i16::from_le_bytes(read(2).try_into().ok()?))),
            Element::Uint16 => int(i32::from(u16::from_le_bytes(read(2).try_into().ok()?))),
            element => {
                let mut raw = [0; 8];
                raw[..element.size()].copy_from_slice(read(element.size()));
                Some(crate::builtins::number(element.decode(raw)))
            }
        }
    }

    /// Writes the Number `value` to the element `index` of `object`, when it is a typed
    /// array of Numbers over a writable buffer of its own or the host's that has the element:
    /// what `[[Set]]` does, without a key. Whether it did.
    pub(crate) fn set_typed_element(&mut self, object: &Value, index: i32, value: &Value) -> bool {
        let Some(x) = value.as_number() else {
            return false;
        };
        let Some(Class::TypedArray(view)) =
            self.heap.payload::<JsObject>(object).map(JsObject::class)
        else {
            return false;
        };
        let Some((at, size)) = self.element_place(view, index) else {
            return false;
        };
        let (buffer, element) = (view.buffer.clone(), view.element);
        let raw = element.encode(x);
        match &mut self.buffer_mut(&buffer).data {
            Data::Owned(bytes) => bytes[at..at + size].copy_from_slice(&raw[..size]),
            Data::External(external) => match external.bytes_mut() {
                Some(bytes) => bytes[at..at + size].copy_from_slice(&raw[..size]),
                None => return false,
            },
            _ => return false,
        }
        true
    }

    /// Where the element `index` of `view` starts in its buffer and its size, when the view
    /// has the element and its elements are Numbers.
    fn element_place(&self, view: &View, index: i32) -> Option<(usize, usize)> {
        let len = self.buffer(&view.buffer).len();
        Some((element_at(view, len, index)?, view.element.size()))
    }

    /// ECMA-262's TypedArrayGetElement: `undefined` for an index the view does not have.
    pub(crate) fn typed_get(&mut self, view: &View, index: f64) -> Value {
        match self.valid_index(view, index) {
            Some(index) => self.typed_read(view, index),
            None => Value::UNDEFINED,
        }
    }

    /// The element `index` of a view that has it.
    pub(crate) fn typed_read(&mut self, view: &View, index: usize) -> Value {
        let size = view.element.size();
        let mut raw = [0; 8];
        let at = view.offset + index * size;
        self.buffer(&view.buffer).read(at, &mut raw[..size]);
        self.element_value(view.element, raw)
    }

    /// Writes the little-endian bytes `raw` to the element `index` of a view that has it.
    pub(crate) fn typed_write(&mut self, view: &View, index: usize, raw: [u8; 8]) {
        let size = view.element.size();
        let at = view.offset + index * size;
        self.buffer_mut(&view.buffer).write(at, &raw[..size]);
    }

    /// Throws the `TypeError` of a store into a buffer the host lent read-only.
    pub(crate) fn writable_view(&mut self, view: &View) -> Result<(), Exception> {
        match self.buffer(&view.buffer).is_read_only() {
            true => Err(self.type_error("the typed array's buffer is read-only")),
            false => Ok(()),
        }
    }

    /// ECMA-262's TypedArraySetElement: converts `value`, which may run code, and stores it
    /// when the view then has the element. A read-only buffer throws before anything else.
    pub(crate) fn typed_set(
        &mut self,
        view: &View,
        index: f64,
        value: &Value,
    ) -> Result<(), Exception> {
        self.writable_view(view)?;
        let raw = self.element_bytes(view.element, value)?;
        if let Some(index) = self.valid_index(view, index) {
            self.typed_write(view, index, raw);
        }
        Ok(())
    }

    /// The numeric index of `atom` when `object` is a typed array, with its view.
    pub(crate) fn typed_key(&self, object: &Object, atom: Atom) -> Option<(View, f64)> {
        let view = self.typed_view(object)?;
        Some((view, self.numeric_index(atom)?))
    }

    /// `[[GetOwnProperty]]` of a numeric key.
    pub(crate) fn typed_own_property(&mut self, view: &View, index: f64) -> Option<Descriptor> {
        let index = self.valid_index(view, index)?;
        let value = self.typed_read(view, index);
        Some(Descriptor::data(value, Flags::ALL))
    }

    /// `[[DefineOwnProperty]]` of a numeric key.
    pub(crate) fn typed_define(
        &mut self,
        view: &View,
        index: f64,
        descriptor: &Descriptor,
    ) -> Result<bool, Exception> {
        if self.valid_index(view, index).is_none() {
            return Ok(false);
        }
        let refused = Some(false);
        if descriptor.configurable == refused
            || descriptor.enumerable == refused
            || descriptor.is_accessor()
            || descriptor.writable == refused
        {
            return Ok(false);
        }
        if let Some(value) = &descriptor.value {
            self.typed_set(view, index, value)?;
        }
        Ok(true)
    }

    /// The keys of a typed array that are its elements: each index it has now.
    pub(crate) fn typed_element_count(&self, object: &JsObject) -> usize {
        match object.class() {
            Class::TypedArray(view) => self.typed_length(view).unwrap_or(0),
            _ => 0,
        }
    }

    /// ECMA-262's IsTypedArrayFixedLength: neither tracking its buffer's length nor over a
    /// resizable `ArrayBuffer`.
    pub(crate) fn typed_fixed_length(&self, view: &View) -> bool {
        let buffer = self.buffer(&view.buffer);
        view.length.is_some() && (buffer.max.is_none() || buffer.is_shared())
    }
}

/// CanonicalNumericIndexString: the Number `string` is the text of, by ToString, or -0 for
/// `"-0"`.
fn canonical_numeric(string: &JsString) -> Option<f64> {
    let first = string.unit(0)?;
    // Only a digit, a sign, `I`nfinity or `N`aN can start such a text.
    if !matches!(first, 0x30..=0x39 | 0x2D | 0x49 | 0x4E) {
        return None;
    }
    if string.len() == 2 && string.unit(1) == Some(0x30) && first == 0x2D {
        return Some(-0.0);
    }
    let number = crate::interp::string_to_number(string);
    let text = luna_js_num::number_to_string(number);
    let same = text.len() == string.len()
        && text
            .bytes()
            .enumerate()
            .all(|(at, byte)| string.unit(at) == Some(u16::from(byte)));
    same.then_some(number)
}

/// Where the element `index` of `view` starts in a buffer of `len` bytes, when the view has
/// it and its elements are Numbers: ECMA-262's IsValidIntegerIndex over the view's length.
#[inline]
fn element_at(view: &View, len: usize, index: i32) -> Option<usize> {
    let index = usize::try_from(index).ok()?;
    if view.element.is_bigint() || view.offset > len {
        return None;
    }
    let size = view.element.size();
    let count = match view.length {
        None => (len - view.offset) / size,
        Some(length) if view.offset + length * size <= len => length,
        Some(_) => return None,
    };
    (index < count).then_some(view.offset + index * size)
}
