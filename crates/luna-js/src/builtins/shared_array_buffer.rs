//! `SharedArrayBuffer`: fixed or growable, its bytes a block that runtimes on other threads
//! share. A growable one is allocated at its maximum and counted so in every runtime that
//! holds it; it only grows.

use super::array_buffer::{Data, max_byte_length_option, relative, this_buffer};
use super::{arg, map::species, number};
use crate::heap::Value;
use crate::object::{Call, Completion, Object};
use crate::realm::Intrinsic;
use crate::runtime::Runtime;

pub(super) fn install(rt: &mut Runtime) {
    let object_prototype = rt.intrinsic(Intrinsic::ObjectPrototype);
    let prototype = rt.object_with_proto(&object_prototype);
    rt.set_intrinsic(
        Intrinsic::SharedArrayBufferPrototype,
        prototype.clone().into(),
    );
    let constructor =
        rt.native_constructor("SharedArrayBuffer", 1, call, construct, Value::UNDEFINED);
    rt.set_intrinsic(Intrinsic::SharedArrayBuffer, constructor.clone().into());
    species(rt, &constructor);
    rt.getter(&prototype, "byteLength", byte_length);
    rt.getter(&prototype, "maxByteLength", max_byte_length);
    rt.getter(&prototype, "growable", growable);
    rt.methods(&prototype, &[("grow", 1, grow), ("slice", 2, slice)]);
    super::iterator::to_string_tag(rt, &prototype, "SharedArrayBuffer");
    rt.link(&constructor, &prototype);
}

fn call(call: &mut Call<'_>, _: Value, _: &[Value]) -> Completion {
    Err(call
        .rt
        .type_error("SharedArrayBuffer must be called with new"))
}

fn construct(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let len = rt.to_index(&arg(args, 0))?;
    let max = max_byte_length_option(rt, &arg(args, 1))?;
    let new_target = call.new_target.clone();
    let default = Intrinsic::SharedArrayBufferPrototype;
    Ok(rt
        .allocate_buffer(&new_target, default, len, max, true)?
        .into())
}

fn byte_length(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    let buffer = this_buffer(
        call.rt,
        &this,
        true,
        "SharedArrayBuffer.prototype.byteLength",
    )?;
    Ok(number(call.rt.buffer(&buffer).len() as f64))
}

fn max_byte_length(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    let method = "SharedArrayBuffer.prototype.maxByteLength";
    let buffer = this_buffer(call.rt, &this, true, method)?;
    let buffer = call.rt.buffer(&buffer);
    Ok(number(buffer.max.unwrap_or(buffer.len()) as f64))
}

fn growable(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    let buffer = this_buffer(call.rt, &this, true, "SharedArrayBuffer.prototype.growable")?;
    Ok(Value::boolean(call.rt.buffer(&buffer).max.is_some()))
}

/// `SharedArrayBuffer.prototype.grow(newLength)`: every runtime that holds the block sees
/// the new length.
fn grow(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let buffer = this_buffer(rt, &this, true, "SharedArrayBuffer.prototype.grow")?;
    if rt.buffer(&buffer).max.is_none() {
        return Err(rt.type_error("the SharedArrayBuffer is not growable"));
    }
    let len = rt.to_index(&arg(args, 0))?;
    let Data::Shared(block) = &rt.buffer(&buffer).data else {
        unreachable!("a SharedArrayBuffer has a shared block");
    };
    let grown = usize::try_from(len).is_ok_and(|len| block.grow(len));
    if !grown {
        let message = "a SharedArrayBuffer grows to at most its maximum and never shrinks";
        return Err(rt.range_error(message));
    }
    Ok(Value::UNDEFINED)
}

/// `SharedArrayBuffer.prototype.slice(start, end)`.
fn slice(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let buffer = this_buffer(rt, &this, true, "SharedArrayBuffer.prototype.slice")?;
    let len = rt.buffer(&buffer).len() as u64;
    let first = relative(rt, &arg(args, 0), len, 0)?;
    let end = relative(rt, &arg(args, 1), len, len)?;
    let new_len = end.saturating_sub(first);
    let constructor = rt.species_constructor(&buffer, Intrinsic::SharedArrayBuffer)?;
    let made = rt.construct(&constructor, &[number(new_len as f64)], &constructor)?;
    let target = this_buffer(
        rt,
        &made,
        true,
        "SharedArrayBuffer.prototype.slice's species",
    )?;
    if same_block(rt, &target, &buffer) {
        return Err(rt.type_error("the species constructor gave the same SharedArrayBuffer"));
    }
    if (rt.buffer(&target).len() as u64) < new_len {
        return Err(rt.type_error("the new SharedArrayBuffer is too short"));
    }
    rt.copy_bytes(&buffer, first as usize, &target, 0, new_len as usize)?;
    Ok(made)
}

/// Whether two shared buffers hold one block.
fn same_block(rt: &Runtime, a: &Object, b: &Object) -> bool {
    match (&rt.buffer(a).data, &rt.buffer(b).data) {
        (Data::Shared(a), Data::Shared(b)) => std::sync::Arc::ptr_eq(a, b),
        _ => false,
    }
}
