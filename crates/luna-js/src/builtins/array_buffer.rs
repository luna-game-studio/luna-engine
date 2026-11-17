//! `ArrayBuffer` (fixed and resizable, `transfer`, detaching), the bytes every buffer holds,
//! and the element types views read them as.
//!
//! A buffer's bytes are its own vector, a block shared with runtimes on other threads, or
//! memory the host lends. Every length is checked against the memory cap before anything is
//! allocated, and every byte copied, filled or zeroed is charged a unit for each 64.

use std::sync::Arc;

use super::{arg, map::species};
use crate::bigint::BigInt;
use crate::heap::{Copier, External, SharedBlock, Value};
use crate::limits::{BYTES_PER_UNIT, Terminated};
use crate::object::{Call, Class, Completion, JsObject, Object};
use crate::realm::Intrinsic;
use crate::runtime::{Exception, Runtime};

/// The most bytes a buffer may have, or grow to: official QuickJS's bound, 2^31 - 1.
pub(crate) const MAX_BYTE_LENGTH: u64 = i32::MAX as u64;

/// How many bytes a copy between buffers moves at a time, through the native stack.
const CHUNK: usize = 4096;

/// What an `ArrayBuffer` or a `SharedArrayBuffer` object holds.
pub struct Buffer {
    pub(crate) data: Data,
    /// The most bytes a resizable or growable buffer may have; `None` for a fixed length.
    pub(crate) max: Option<usize>,
}

/// Where a buffer's bytes are.
pub(crate) enum Data {
    /// The buffer's own, counted at the vector's capacity.
    Owned(Vec<u8>),
    /// The host's, which no script can detach or transfer.
    External(External),
    /// A `SharedArrayBuffer`'s, shared with the runtimes on other threads that hold it.
    Shared(Arc<SharedBlock>),
    /// None: the buffer was detached.
    Detached,
}

impl Buffer {
    /// The buffer's copy for another heap: its own bytes copied; never a buffer the host
    /// lends or shares.
    pub(crate) fn copy(&self) -> Buffer {
        let data = match &self.data {
            Data::Owned(bytes) => Data::Owned(bytes.clone()),
            Data::Detached => Data::Detached,
            Data::External(_) | Data::Shared(_) => {
                unreachable!("a buffer a template cannot hold was copied")
            }
        };
        Buffer {
            data,
            max: self.max,
        }
    }
}

impl Buffer {
    /// The bytes it has now: 0 once detached.
    pub(crate) fn len(&self) -> usize {
        match &self.data {
            Data::Owned(bytes) => bytes.len(),
            Data::External(external) => external.bytes().len(),
            Data::Shared(block) => block.len(),
            Data::Detached => 0,
        }
    }

    pub(crate) fn is_detached(&self) -> bool {
        matches!(self.data, Data::Detached)
    }

    pub(crate) fn is_shared(&self) -> bool {
        matches!(self.data, Data::Shared(_))
    }

    /// Whether a store through any view throws: the host lent the bytes read-only.
    pub(crate) fn is_read_only(&self) -> bool {
        matches!(&self.data, Data::External(external) if external.is_read_only())
    }

    /// The bytes counted against the memory cap: the vector's capacity, or a shared block's
    /// whole allocation; a host's memory is not counted.
    pub(crate) fn accounted(&self) -> u64 {
        match &self.data {
            Data::Owned(bytes) => bytes.capacity() as u64,
            Data::Shared(block) => block.capacity() as u64,
            Data::External(_) | Data::Detached => 0,
        }
    }

    /// Copies the bytes from `at` into `out`, which the buffer has.
    pub(crate) fn read(&self, at: usize, out: &mut [u8]) {
        let end = at + out.len();
        match &self.data {
            Data::Owned(bytes) => out.copy_from_slice(&bytes[at..end]),
            Data::External(external) => out.copy_from_slice(&external.bytes()[at..end]),
            Data::Shared(block) => block.read(at, out),
            Data::Detached => assert!(out.is_empty(), "a detached buffer has no bytes"),
        }
    }

    /// Copies `data` to the bytes from `at`, which the buffer has and may write.
    pub(crate) fn write(&mut self, at: usize, data: &[u8]) {
        let end = at + data.len();
        match &mut self.data {
            Data::Owned(bytes) => bytes[at..end].copy_from_slice(data),
            Data::External(external) => {
                let bytes = external.bytes_mut().expect("a writable buffer");
                bytes[at..end].copy_from_slice(data);
            }
            Data::Shared(block) => block.write(at, data),
            Data::Detached => assert!(data.is_empty(), "a detached buffer has no bytes"),
        }
    }
}

/// What a view reads a buffer's bytes as: a typed array's elements, a `DataView`'s accessors.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Element {
    Int8,
    Uint8,
    Uint8Clamped,
    Int16,
    Uint16,
    Int32,
    Uint32,
    Float16,
    Float32,
    Float64,
    BigInt64,
    BigUint64,
}

impl Element {
    /// Every type, in the order of ECMA-262's table of them.
    pub(crate) const ALL: [Element; 12] = [
        Element::Int8,
        Element::Uint8,
        Element::Uint8Clamped,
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

    /// The bytes an element takes.
    pub(crate) fn size(self) -> usize {
        match self {
            Element::Int8 | Element::Uint8 | Element::Uint8Clamped => 1,
            Element::Int16 | Element::Uint16 | Element::Float16 => 2,
            Element::Int32 | Element::Uint32 | Element::Float32 => 4,
            Element::Float64 | Element::BigInt64 | Element::BigUint64 => 8,
        }
    }

    /// Whether its values are BigInts.
    pub(crate) fn is_bigint(self) -> bool {
        matches!(self, Element::BigInt64 | Element::BigUint64)
    }

    /// The name of its type, as a `DataView` accessor and a typed array's constructor
    /// spell it: `Int8` of `getInt8` and `Int8Array`.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Element::Int8 => "Int8",
            Element::Uint8 => "Uint8",
            Element::Uint8Clamped => "Uint8Clamped",
            Element::Int16 => "Int16",
            Element::Uint16 => "Uint16",
            Element::Int32 => "Int32",
            Element::Uint32 => "Uint32",
            Element::Float16 => "Float16",
            Element::Float32 => "Float32",
            Element::Float64 => "Float64",
            Element::BigInt64 => "BigInt64",
            Element::BigUint64 => "BigUint64",
        }
    }

    /// The little-endian bytes the Number `x` is stored as, the first `size` of the eight.
    pub(crate) fn encode(self, x: f64) -> [u8; 8] {
        let mut bytes = [0; 8];
        let mut put = |data: &[u8]| bytes[..data.len()].copy_from_slice(data);
        match self {
            Element::Int8 => put(&luna_js_num::to_int8(x).to_le_bytes()),
            Element::Uint8 => put(&luna_js_num::to_uint8(x).to_le_bytes()),
            Element::Uint8Clamped => put(&[to_uint8_clamp(x)]),
            Element::Int16 => put(&luna_js_num::to_int16(x).to_le_bytes()),
            Element::Uint16 => put(&luna_js_num::to_uint16(x).to_le_bytes()),
            Element::Int32 => put(&luna_js_num::to_int32(x).to_le_bytes()),
            Element::Uint32 => put(&luna_js_num::to_uint32(x).to_le_bytes()),
            Element::Float16 => put(&luna_js_num::to_f16_bits(x).to_le_bytes()),
            Element::Float32 => put(&(x as f32).to_le_bytes()),
            Element::Float64 => put(&x.to_le_bytes()),
            Element::BigInt64 | Element::BigUint64 => unreachable!("a BigInt element"),
        }
        bytes
    }

    /// The Number the first `size` of `bytes` hold, little-endian.
    pub(crate) fn decode(self, bytes: [u8; 8]) -> f64 {
        let [a, b, c, d, ..] = bytes;
        match self {
            Element::Int8 => f64::from(a.cast_signed()),
            Element::Uint8 | Element::Uint8Clamped => f64::from(a),
            Element::Int16 => f64::from(i16::from_le_bytes([a, b])),
            Element::Uint16 => f64::from(u16::from_le_bytes([a, b])),
            Element::Int32 => f64::from(i32::from_le_bytes([a, b, c, d])),
            Element::Uint32 => f64::from(u32::from_le_bytes([a, b, c, d])),
            Element::Float16 => luna_js_num::from_f16_bits(u16::from_le_bytes([a, b])),
            Element::Float32 => f64::from(f32::from_le_bytes([a, b, c, d])),
            Element::Float64 => f64::from_le_bytes(bytes),
            Element::BigInt64 | Element::BigUint64 => unreachable!("a BigInt element"),
        }
    }
}

/// ECMA-262's ToUint8Clamp: NaN is 0, and a value between two integers rounds to the
/// nearest, ties to even.
fn to_uint8_clamp(x: f64) -> u8 {
    if x.is_nan() || x <= 0.0 {
        return 0;
    }
    if x >= 255.0 {
        return 255;
    }
    let floor = x.floor();
    let rounded = match x - floor {
        half if half < 0.5 => floor,
        half if half > 0.5 => floor + 1.0,
        _ if floor % 2.0 == 0.0 => floor,
        _ => floor + 1.0,
    };
    rounded as u8
}

/// The low 64 bits of a BigInt in two's complement: what a 64-bit element stores.
pub(crate) fn bigint_bits(big: &BigInt) -> u64 {
    match big.as_i64() {
        Some(small) => small as u64,
        None => big.limbs()[0],
    }
}

impl Runtime {
    /// The buffer `value` holds, when it is an `ArrayBuffer` or a `SharedArrayBuffer`.
    pub(crate) fn buffer_of<'a>(&'a self, value: &'a Value) -> Option<&'a Buffer> {
        match self.heap.payload::<JsObject>(value)?.class() {
            Class::ArrayBuffer(buffer) => Some(buffer),
            _ => None,
        }
    }

    /// The buffer of `object`, an `ArrayBuffer` or a `SharedArrayBuffer`.
    pub(crate) fn buffer<'a>(&'a self, object: &'a Object) -> &'a Buffer {
        match self.heap.get(object).class() {
            Class::ArrayBuffer(buffer) => buffer,
            _ => unreachable!("an ArrayBuffer or a SharedArrayBuffer"),
        }
    }

    pub(crate) fn buffer_mut<'a>(&'a mut self, object: &'a Object) -> &'a mut Buffer {
        match self.heap.get_mut(object).class_mut() {
            Class::ArrayBuffer(buffer) => buffer,
            _ => unreachable!("an ArrayBuffer or a SharedArrayBuffer"),
        }
    }

    /// ECMA-262's ToIndex.
    pub(crate) fn to_index(&mut self, value: &Value) -> Result<u64, Exception> {
        let integer = self.to_integer_or_infinity(value)?;
        if !(0.0..=9_007_199_254_740_991.0).contains(&integer) {
            return Err(self.range_error("the index must be from 0 to 2^53 - 1"));
        }
        Ok(integer as u64)
    }

    /// Charges a unit for each 64 of `bytes` copied, filled or zeroed.
    pub(crate) fn charge_bytes(&mut self, bytes: u64) -> Result<(), Exception> {
        self.charge(bytes.div_ceil(BYTES_PER_UNIT))
    }

    /// ECMA-262's AllocateArrayBuffer and AllocateSharedArrayBuffer: a new buffer of `len`
    /// zero bytes whose prototype is the `prototype` of `new_target`, resizable or growable
    /// up to `max` when there is one. The object is made first, as ECMA-262 orders it; the
    /// lengths are then checked against the bound and the memory cap before any byte is.
    pub(crate) fn allocate_buffer(
        &mut self,
        new_target: &Value,
        default: Intrinsic,
        len: u64,
        max: Option<u64>,
        shared: bool,
    ) -> Result<Object, Exception> {
        if max.is_some_and(|max| len > max) {
            return Err(self.range_error("the byte length is greater than the maximum"));
        }
        let proto = self.prototype_from_constructor(new_target, default)?;
        let reserved = match shared {
            true => max.unwrap_or(len),
            false => len,
        };
        if len > MAX_BYTE_LENGTH || max.is_some_and(|max| max > MAX_BYTE_LENGTH) {
            return Err(self.range_error("invalid array buffer length"));
        }
        if !self.fits(reserved) {
            return Err(Exception::terminated(Terminated::Memory));
        }
        self.charge_bytes(reserved)?;
        let (len, max) = (len as usize, max.map(|max| max as usize));
        let data = match shared {
            true => match SharedBlock::new(len, max.unwrap_or(len)) {
                Some(block) => Data::Shared(block),
                None => return Err(self.range_error("out of memory for the array buffer")),
            },
            false => Data::Owned(self.zeroed(len)?),
        };
        let buffer = Box::new(Buffer { data, max });
        Ok(self.alloc_object(&proto, Vec::new(), Vec::new(), Class::ArrayBuffer(buffer)))
    }

    /// `len` zero bytes, which the caller has room and fuel for.
    fn zeroed(&mut self, len: usize) -> Result<Vec<u8>, Exception> {
        let mut bytes = Vec::new();
        if bytes.try_reserve_exact(len).is_err() {
            return Err(self.range_error("out of memory for the array buffer"));
        }
        bytes.resize(len, 0);
        Ok(bytes)
    }

    /// Resizes the bytes of the buffer `object` owns to `len`, zeroing what it gains: the
    /// room for what the vector grows by is checked first, and every byte it keeps or gains
    /// is charged, since growing may copy them.
    pub(crate) fn resize_owned(&mut self, object: &Object, len: usize) -> Result<(), Exception> {
        let Data::Owned(bytes) = &self.buffer(object).data else {
            unreachable!("a buffer that owns its bytes");
        };
        let grows = len.saturating_sub(bytes.capacity());
        if !self.fits(grows as u64) {
            return Err(Exception::terminated(Terminated::Memory));
        }
        self.charge_bytes(len as u64)?;
        let Data::Owned(bytes) = &mut self.buffer_mut(object).data else {
            unreachable!("a buffer that owns its bytes");
        };
        let reserved = match len > bytes.len() {
            true => bytes.try_reserve_exact(len - bytes.len()).is_ok(),
            false => true,
        };
        if !reserved {
            return Err(self.range_error("out of memory for the array buffer"));
        }
        bytes.resize(len, 0);
        bytes.shrink_to_fit();
        self.heap.reaccount(object);
        Ok(())
    }

    /// Whether the buffers `a` and `b` hold the same bytes: one object, or two shared buffers
    /// over one block.
    pub(crate) fn same_bytes(&self, a: &Object, b: &Object) -> bool {
        Object::ptr_eq(a, b)
            || matches!((&self.buffer(a).data, &self.buffer(b).data),
                (Data::Shared(a), Data::Shared(b)) if Arc::ptr_eq(a, b))
    }

    /// Copies `count` bytes from `from` at `from_at` to `to` at `to_at`, both buffers that
    /// have them, a chunk at a time: the ranges may overlap within the same bytes. A target
    /// the host lent read-only throws a `TypeError` before anything is copied.
    pub(crate) fn copy_bytes(
        &mut self,
        from: &Object,
        from_at: usize,
        to: &Object,
        to_at: usize,
        count: usize,
    ) -> Result<(), Exception> {
        if self.buffer(to).is_read_only() {
            return Err(self.type_error("the target buffer is read-only"));
        }
        self.charge_bytes(count as u64)?;
        let mut chunk = [0; CHUNK];
        let backwards = self.same_bytes(from, to) && to_at > from_at;
        let starts = (0..count).step_by(CHUNK);
        let mut copy = |rt: &mut Runtime, start: usize| {
            let part = &mut chunk[..CHUNK.min(count - start)];
            rt.buffer(from).read(from_at + start, part);
            rt.buffer_mut(to).write(to_at + start, part);
        };
        match backwards {
            true => starts.rev().for_each(|start| copy(self, start)),
            false => starts.for_each(|start| copy(self, start)),
        }
        Ok(())
    }

    /// ECMA-262's DetachArrayBuffer for the engine and the host: `false`, changing nothing,
    /// when `value` is no `ArrayBuffer` or is a `SharedArrayBuffer`. A host's memory is no
    /// longer referred to once its buffer is detached.
    pub fn detach(&mut self, value: &Value) -> bool {
        let Some(object) = value.to_ref::<JsObject>() else {
            return false;
        };
        match self.buffer_of(value) {
            Some(buffer) if !buffer.is_shared() => {
                self.buffer_mut(&object).data = Data::Detached;
                self.heap.reaccount(&object);
                true
            }
            _ => false,
        }
    }

    /// An `ArrayBuffer` over memory the host lends, read and written in place and not
    /// counted against the memory cap. A store through any view of a read-only one throws a
    /// `TypeError`. No script can detach or transfer it; the host ends it with
    /// [`Runtime::detach`], after which the runtime no longer refers to the memory.
    pub fn external_buffer(&mut self, external: External) -> Object {
        let buffer = Box::new(Buffer {
            data: Data::External(external),
            max: None,
        });
        let proto = self.intrinsic(Intrinsic::ArrayBufferPrototype);
        self.alloc_object(&proto, Vec::new(), Vec::new(), Class::ArrayBuffer(buffer))
    }

    /// A new `ArrayBuffer` of the current realm that owns `bytes`, counted against the
    /// memory cap and charged as a copy of them.
    pub fn new_array_buffer(&mut self, bytes: Vec<u8>) -> Result<Object, Exception> {
        if !self.fits(bytes.len() as u64) {
            return Err(Exception::terminated(Terminated::Memory));
        }
        self.charge_bytes(bytes.len() as u64)?;
        let buffer = Box::new(Buffer {
            data: Data::Owned(bytes),
            max: None,
        });
        let proto = self.intrinsic(Intrinsic::ArrayBufferPrototype);
        let object = Class::ArrayBuffer(buffer);
        Ok(self.alloc_object(&proto, Vec::new(), Vec::new(), object))
    }

    /// Where the bytes of the `ArrayBuffer` `value` are now, and how many there are: `None`
    /// for any other value, a detached buffer and a `SharedArrayBuffer`. The place stays
    /// the bytes' until a script resizes, transfers or detaches the buffer, or the host
    /// detaches it.
    pub fn array_buffer_bytes(&mut self, value: &Value) -> Option<(*mut u8, usize)> {
        let object = value.to_ref::<JsObject>()?;
        if !matches!(self.heap.get(&object).class(), Class::ArrayBuffer(_)) {
            return None;
        }
        match &mut self.buffer_mut(&object).data {
            Data::Owned(bytes) => Some((bytes.as_mut_ptr(), bytes.len())),
            Data::External(external) => {
                let bytes = external.bytes();
                Some((bytes.as_ptr().cast_mut(), bytes.len()))
            }
            Data::Shared(_) | Data::Detached => None,
        }
    }
}

pub(super) fn install(rt: &mut Runtime) {
    let object_prototype = rt.intrinsic(Intrinsic::ObjectPrototype);
    let prototype = rt.object_with_proto(&object_prototype);
    rt.set_intrinsic(Intrinsic::ArrayBufferPrototype, prototype.clone().into());
    let constructor = rt.native_constructor("ArrayBuffer", 1, call, construct, Value::UNDEFINED);
    rt.set_intrinsic(Intrinsic::ArrayBuffer, constructor.clone().into());
    rt.methods(&constructor, &[("isView", 1, is_view)]);
    species(rt, &constructor);
    rt.getter(&prototype, "byteLength", byte_length);
    rt.getter(&prototype, "maxByteLength", max_byte_length);
    rt.getter(&prototype, "resizable", resizable);
    rt.getter(&prototype, "detached", detached);
    rt.methods(
        &prototype,
        &[
            ("resize", 1, resize),
            ("slice", 2, slice),
            ("transfer", 0, transfer),
            ("transferToFixedLength", 0, transfer_to_fixed_length),
        ],
    );
    super::iterator::to_string_tag(rt, &prototype, "ArrayBuffer");
    rt.link(&constructor, &prototype);
}

fn call(call: &mut Call<'_>, _: Value, _: &[Value]) -> Completion {
    Err(call.rt.type_error("ArrayBuffer must be called with new"))
}

/// GetArrayBufferMaxByteLengthOption: the `maxByteLength` of the options, when they are an
/// object that has one.
pub(super) fn max_byte_length_option(
    rt: &mut Runtime,
    options: &Value,
) -> Result<Option<u64>, Exception> {
    let Some(options) = options.to_ref::<JsObject>() else {
        return Ok(None);
    };
    let key = rt.name("maxByteLength");
    let max = rt.get(&options, key.atom(), &options.clone().into())?;
    match max.is_undefined() {
        true => Ok(None),
        false => rt.to_index(&max).map(Some),
    }
}

fn construct(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let len = rt.to_index(&arg(args, 0))?;
    let max = max_byte_length_option(rt, &arg(args, 1))?;
    let new_target = call.new_target.clone();
    let made = rt.allocate_buffer(
        &new_target,
        Intrinsic::ArrayBufferPrototype,
        len,
        max,
        false,
    )?;
    Ok(made.into())
}

/// `ArrayBuffer.isView(arg)`: whether it is a typed array or a `DataView`.
fn is_view(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let value = arg(args, 0);
    let class = call
        .rt
        .heap
        .payload::<JsObject>(&value)
        .map(JsObject::class);
    let view = matches!(class, Some(Class::TypedArray(_) | Class::DataView(_)));
    Ok(Value::boolean(view))
}

/// The `this` of a method of `ArrayBuffer.prototype`, or of `SharedArrayBuffer.prototype`
/// when `shared`: a buffer of that kind.
pub(super) fn this_buffer(
    rt: &mut Runtime,
    this: &Value,
    shared: bool,
    method: &str,
) -> Result<Object, Exception> {
    match rt.buffer_of(this) {
        Some(buffer) if buffer.is_shared() == shared => {
            Ok(this.to_ref().expect("a buffer is an object"))
        }
        _ => {
            let kind = if shared {
                "SharedArrayBuffer"
            } else {
                "ArrayBuffer"
            };
            Err(rt.type_error(&format!("{method} needs an {kind} as its this")))
        }
    }
}

fn byte_length(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    let buffer = this_buffer(call.rt, &this, false, "ArrayBuffer.prototype.byteLength")?;
    Ok(super::number(call.rt.buffer(&buffer).len() as f64))
}

fn max_byte_length(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    let buffer = this_buffer(call.rt, &this, false, "ArrayBuffer.prototype.maxByteLength")?;
    let buffer = call.rt.buffer(&buffer);
    let max = match (buffer.is_detached(), buffer.max) {
        (true, _) => 0,
        (false, Some(max)) => max,
        (false, None) => buffer.len(),
    };
    Ok(super::number(max as f64))
}

fn resizable(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    let buffer = this_buffer(call.rt, &this, false, "ArrayBuffer.prototype.resizable")?;
    Ok(Value::boolean(call.rt.buffer(&buffer).max.is_some()))
}

fn detached(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    let buffer = this_buffer(call.rt, &this, false, "ArrayBuffer.prototype.detached")?;
    Ok(Value::boolean(call.rt.buffer(&buffer).is_detached()))
}

/// `ArrayBuffer.prototype.resize(newLength)`.
fn resize(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let buffer = this_buffer(rt, &this, false, "ArrayBuffer.prototype.resize")?;
    let Some(max) = rt.buffer(&buffer).max else {
        return Err(rt.type_error("the ArrayBuffer is not resizable"));
    };
    let len = rt.to_index(&arg(args, 0))?;
    if rt.buffer(&buffer).is_detached() {
        return Err(rt.type_error("the ArrayBuffer is detached"));
    }
    if len > max as u64 {
        return Err(rt.range_error("the new length is greater than the maximum byte length"));
    }
    rt.resize_owned(&buffer, len as usize)?;
    Ok(Value::UNDEFINED)
}

/// A relative index of `slice` and its kin: from the end when negative, clamped to
/// `0..=len`.
pub(crate) fn relative(
    rt: &mut Runtime,
    value: &Value,
    len: u64,
    default: u64,
) -> Result<u64, Exception> {
    if value.is_undefined() {
        return Ok(default);
    }
    let relative = rt.to_integer_or_infinity(value)?;
    let len = len as f64;
    Ok(match relative {
        r if r < 0.0 => (len + r).max(0.0),
        r => r.min(len),
    } as u64)
}

/// `ArrayBuffer.prototype.slice(start, end)`.
fn slice(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let buffer = this_buffer(rt, &this, false, "ArrayBuffer.prototype.slice")?;
    if rt.buffer(&buffer).is_detached() {
        return Err(rt.type_error("the ArrayBuffer is detached"));
    }
    let len = rt.buffer(&buffer).len() as u64;
    let first = relative(rt, &arg(args, 0), len, 0)?;
    let end = relative(rt, &arg(args, 1), len, len)?;
    let new_len = end.saturating_sub(first);
    let constructor = rt.species_constructor(&buffer, Intrinsic::ArrayBuffer)?;
    let made = rt.construct(&constructor, &[super::number(new_len as f64)], &constructor)?;
    let target = this_buffer(rt, &made, false, "ArrayBuffer.prototype.slice's species")?;
    if rt.buffer(&target).is_detached() {
        return Err(rt.type_error("the new ArrayBuffer is detached"));
    }
    if Object::ptr_eq(&target, &buffer) {
        return Err(rt.type_error("the species constructor gave the same ArrayBuffer"));
    }
    if (rt.buffer(&target).len() as u64) < new_len {
        return Err(rt.type_error("the new ArrayBuffer is too short"));
    }
    if rt.buffer(&buffer).is_detached() {
        return Err(rt.type_error("the ArrayBuffer is detached"));
    }
    if rt.buffer(&target).is_read_only() {
        return Err(rt.type_error("the new ArrayBuffer is read-only"));
    }
    let current = rt.buffer(&buffer).len() as u64;
    if first < current {
        let count = new_len.min(current - first);
        rt.copy_bytes(&buffer, first as usize, &target, 0, count as usize)?;
    }
    Ok(made)
}

fn transfer(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    copy_and_detach(call.rt, &this, &arg(args, 0), true)
}

fn transfer_to_fixed_length(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    copy_and_detach(call.rt, &this, &arg(args, 0), false)
}

/// ECMA-262's ArrayBufferCopyAndDetach: a new buffer of `new_length` bytes, the old one's
/// first among them, resizable as the old one when `preserve` and it was; the old one is
/// detached. The bytes the old one owned move to the new one without a copy.
fn copy_and_detach(
    rt: &mut Runtime,
    this: &Value,
    new_length: &Value,
    preserve: bool,
) -> Completion {
    let method = match preserve {
        true => "ArrayBuffer.prototype.transfer",
        false => "ArrayBuffer.prototype.transferToFixedLength",
    };
    let buffer = this_buffer(rt, this, false, method)?;
    let len = match new_length.is_undefined() {
        true => rt.buffer(&buffer).len() as u64,
        false => rt.to_index(new_length)?,
    };
    if rt.buffer(&buffer).is_detached() {
        return Err(rt.type_error("the ArrayBuffer is detached"));
    }
    let max = match preserve {
        true => rt.buffer(&buffer).max.map(|max| max as u64),
        false => None,
    };
    if matches!(rt.buffer(&buffer).data, Data::External(_)) {
        return Err(rt.type_error("the host's ArrayBuffer cannot be transferred"));
    }
    if max.is_some_and(|max| len > max) {
        return Err(rt.range_error("the byte length is greater than the maximum"));
    }
    if len > MAX_BYTE_LENGTH {
        return Err(rt.range_error("invalid array buffer length"));
    }
    let Data::Owned(owned) = &rt.buffer(&buffer).data else {
        unreachable!("an ArrayBuffer that is neither detached nor the host's owns its bytes");
    };
    // The room is checked before the old buffer is detached.
    if !rt.fits((len as usize).saturating_sub(owned.capacity()) as u64) {
        return Err(Exception::terminated(Terminated::Memory));
    }
    let constructor = rt.intrinsic(Intrinsic::ArrayBuffer);
    let made = rt.allocate_buffer(&constructor, Intrinsic::ArrayBufferPrototype, 0, max, false)?;
    let bytes = std::mem::replace(&mut rt.buffer_mut(&buffer).data, Data::Detached);
    rt.heap.reaccount(&buffer);
    rt.buffer_mut(&made).data = bytes;
    rt.heap.reaccount(&made);
    rt.resize_owned(&made, len as usize)?;
    Ok(made.into())
}

/// What a typed array or a `DataView` holds: its buffer and where in it it looks.
#[derive(Clone)]
pub struct View {
    pub(crate) buffer: Object,
    /// Where the view starts in the buffer, in bytes.
    pub(crate) offset: usize,
    /// How long the view is: elements for a typed array, bytes for a `DataView`; `None`
    /// when it tracks the length of its resizable or growable buffer.
    pub(crate) length: Option<usize>,
    /// What it reads the bytes as: a `DataView`'s are `Uint8`.
    pub(crate) element: Element,
}

impl View {
    /// The view's copy for the heap `copier` copies into.
    pub(crate) fn copy(&self, copier: &mut Copier<'_>) -> View {
        View {
            buffer: copier.cell(&self.buffer),
            offset: self.offset,
            length: self.length,
            element: self.element,
        }
    }
}

impl Runtime {
    /// The bytes a view sees in its buffer as the buffer is now, or `None` when the view is
    /// out of bounds: its buffer detached, or shrunk past the view's end.
    pub(crate) fn view_bytes(&self, view: &View) -> Option<usize> {
        let buffer = self.buffer(&view.buffer);
        let len = buffer.len();
        if buffer.is_detached() || view.offset > len {
            return None;
        }
        match view.length {
            None => {
                let size = view.element.size();
                Some((len - view.offset) / size * size)
            }
            Some(length) => {
                let bytes = length * view.element.size();
                (view.offset + bytes <= len).then_some(bytes)
            }
        }
    }
}
