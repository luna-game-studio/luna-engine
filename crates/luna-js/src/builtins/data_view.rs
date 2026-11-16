//! `DataView`: a window on a buffer's bytes, fixed or tracking a resizable buffer's length,
//! read and written as any element type in either byte order.

use super::array_buffer::{Element, View, bigint_bits};
use super::{HIDDEN, arg};
use crate::bigint::BigInt;
use crate::heap::Value;
use crate::object::{Call, Class, Completion, JsObject, Object};
use crate::realm::Intrinsic;
use crate::runtime::{Exception, Runtime};

pub(super) fn install(rt: &mut Runtime) {
    let object_prototype = rt.intrinsic(Intrinsic::ObjectPrototype);
    let prototype = rt.object_with_proto(&object_prototype);
    rt.set_intrinsic(Intrinsic::DataViewPrototype, prototype.clone().into());
    let constructor = rt.native_constructor("DataView", 1, call, construct, Value::UNDEFINED);
    rt.set_intrinsic(Intrinsic::DataView, constructor.clone().into());
    rt.getter(&prototype, "buffer", buffer);
    rt.getter(&prototype, "byteLength", byte_length);
    rt.getter(&prototype, "byteOffset", byte_offset);
    // In official QuickJS's order: the getters of every type, then the setters.
    for (prefix, length, run) in [("get", 1, get as super::NativeFn), ("set", 2, set)] {
        for element in ORDER {
            let name = format!("{prefix}{}", element.name());
            let data = Value::int32(element as i32);
            let function = rt.native_function(&name, length, run, data);
            let key = rt.name(&name);
            rt.define(&prototype, &key, function.into(), HIDDEN);
        }
    }
    super::iterator::to_string_tag(rt, &prototype, "DataView");
    rt.link(&constructor, &prototype);
}

/// The types of the accessors, in official QuickJS's order.
const ORDER: [Element; 11] = [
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

fn call(call: &mut Call<'_>, _: Value, _: &[Value]) -> Completion {
    Err(call.rt.type_error("DataView must be called with new"))
}

/// `new DataView(buffer, byteOffset, byteLength)`.
fn construct(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let (buffer, offset, length) = (arg(args, 0), arg(args, 1), arg(args, 2));
    if rt.buffer_of(&buffer).is_none() {
        return Err(rt.type_error("a DataView needs an ArrayBuffer or a SharedArrayBuffer"));
    }
    let buffer: Object = buffer.to_ref().expect("a buffer is an object");
    let offset = rt.to_index(&offset)?;
    let fits = |rt: &mut Runtime, length: Option<u64>| {
        let held = rt.buffer(&buffer);
        if held.is_detached() {
            return Err(rt.type_error("the buffer is detached"));
        }
        let len = held.len() as u64;
        if offset > len || length.is_some_and(|length| offset + length > len) {
            return Err(rt.range_error("the DataView does not fit in its buffer"));
        }
        Ok(len)
    };
    let len = fits(rt, None)?;
    let length = match length.is_undefined() {
        true if rt.buffer(&buffer).max.is_none() => Some(len - offset),
        true => None,
        false => Some(rt.to_index(&length)?),
    };
    fits(rt, length)?;
    let proto = rt.prototype_from_constructor(&call.new_target, Intrinsic::DataViewPrototype)?;
    fits(rt, length)?;
    let view = View {
        buffer,
        offset: offset as usize,
        length: length.map(|length| length as usize),
        element: Element::Uint8,
    };
    let class = Class::DataView(Box::new(view));
    Ok(rt
        .alloc_object(&proto, Vec::new(), Vec::new(), class)
        .into())
}

/// The view `this` holds, when it is a `DataView`.
fn this_view(rt: &mut Runtime, this: &Value, method: &str) -> Result<View, Exception> {
    match rt.heap.payload::<JsObject>(this).map(JsObject::class) {
        Some(Class::DataView(view)) => Ok(View::clone(view)),
        _ => Err(rt.type_error(&format!("{method} needs a DataView as its this"))),
    }
}

fn buffer(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    let view = this_view(call.rt, &this, "DataView.prototype.buffer")?;
    Ok(view.buffer.clone().into())
}

/// The bytes the view sees, or a `TypeError` when it is out of bounds.
fn bytes_in_view(rt: &mut Runtime, this: &Value, method: &str) -> Result<(View, usize), Exception> {
    let view = this_view(rt, this, method)?;
    match rt.view_bytes(&view) {
        Some(bytes) => Ok((view, bytes)),
        None => Err(rt.type_error("the DataView's buffer is detached or too short")),
    }
}

/// `byteLength`: 0 once the view is out of bounds, as test262 and official QuickJS have it.
fn byte_length(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    let view = this_view(call.rt, &this, "DataView.prototype.byteLength")?;
    let bytes = call.rt.view_bytes(&view).unwrap_or(0);
    Ok(super::number(bytes as f64))
}

/// `byteOffset`: 0 once the view is out of bounds.
fn byte_offset(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    let view = this_view(call.rt, &this, "DataView.prototype.byteOffset")?;
    let offset = call.rt.view_bytes(&view).map_or(0, |_| view.offset);
    Ok(super::number(offset as f64))
}

/// The element type a getter or setter was made for.
fn element_of(call: &Call<'_>) -> Element {
    let index = call.data.as_int32().expect("an accessor's element type");
    Element::ALL
        .into_iter()
        .find(|element| *element as i32 == index)
        .expect("an element type")
}

/// ECMA-262's GetViewValue.
fn get(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let element = element_of(call);
    let rt = &mut *call.rt;
    this_view(rt, &this, "DataView.prototype.get")?;
    let index = rt.to_index(&arg(args, 0))?;
    let little = rt.to_boolean(&arg(args, 1));
    let (view, bytes) = bytes_in_view(rt, &this, "DataView.prototype.get")?;
    let size = element.size();
    if index + size as u64 > bytes as u64 {
        return Err(rt.range_error("the offset is outside the DataView"));
    }
    let mut raw = [0; 8];
    let at = view.offset + index as usize;
    rt.buffer(&view.buffer).read(at, &mut raw[..size]);
    if !little {
        raw[..size].reverse();
    }
    Ok(rt.element_value(element, raw))
}

/// ECMA-262's SetViewValue. A store into a read-only host buffer throws before anything is
/// converted.
fn set(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let element = element_of(call);
    let rt = &mut *call.rt;
    let view = this_view(rt, &this, "DataView.prototype.set")?;
    if rt.buffer(&view.buffer).is_read_only() {
        return Err(rt.type_error("the DataView's buffer is read-only"));
    }
    let index = rt.to_index(&arg(args, 0))?;
    let mut raw = rt.element_bytes(element, &arg(args, 1))?;
    let little = rt.to_boolean(&arg(args, 2));
    let (view, bytes) = bytes_in_view(rt, &this, "DataView.prototype.set")?;
    let size = element.size();
    if index + size as u64 > bytes as u64 {
        return Err(rt.range_error("the offset is outside the DataView"));
    }
    if !little {
        raw[..size].reverse();
    }
    let at = view.offset + index as usize;
    rt.buffer_mut(&view.buffer).write(at, &raw[..size]);
    Ok(Value::UNDEFINED)
}

impl Runtime {
    /// The value of an element of type `element` whose little-endian bytes are `raw`.
    pub(crate) fn element_value(&mut self, element: Element, raw: [u8; 8]) -> Value {
        match element {
            Element::BigInt64 => {
                let value = i64::from_le_bytes(raw);
                self.heap.alloc(BigInt::from_i64(value)).into()
            }
            Element::BigUint64 => {
                let bits = u64::from_le_bytes(raw);
                let big = match i64::try_from(bits) {
                    Ok(small) => BigInt::from_i64(small),
                    Err(_) => BigInt::from_limbs(vec![bits, 0]),
                };
                self.heap.alloc(big).into()
            }
            _ => super::number(element.decode(raw)),
        }
    }

    /// The little-endian bytes `value` is stored as in an element of type `element`:
    /// ToBigInt for a BigInt type, else ToNumber, either of which may run code.
    pub(crate) fn element_bytes(
        &mut self,
        element: Element,
        value: &Value,
    ) -> Result<[u8; 8], Exception> {
        match element.is_bigint() {
            true => {
                let big = self.to_bigint(value)?;
                Ok(bigint_bits(&big).to_le_bytes())
            }
            false => Ok(element.encode(self.to_number(value)?)),
        }
    }
}
