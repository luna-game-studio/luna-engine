//! `Proxy` (ECMA-262 28.2): the constructor and `Proxy.revocable`.

use super::{HIDDEN, arg};
use crate::heap::Value;
use crate::object::{Call, Completion, Flags};
use crate::realm::Intrinsic;
use crate::runtime::Runtime;

pub(super) fn install(rt: &mut Runtime) {
    let proxy = rt.native_constructor("Proxy", 2, call, construct, Value::UNDEFINED);
    rt.set_intrinsic(Intrinsic::Proxy, proxy.clone().into());
    rt.methods(&proxy, &[("revocable", 2, revocable)]);
}

fn call(call: &mut Call<'_>, _: Value, _: &[Value]) -> Completion {
    Err(call.rt.type_error("Proxy must be called with new"))
}

fn construct(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    Ok(call.rt.proxy_create(&arg(args, 0), &arg(args, 1))?.into())
}

fn revocable(call: &mut Call<'_>, _: Value, args: &[Value]) -> Completion {
    let rt = &mut *call.rt;
    let proxy: Value = rt.proxy_create(&arg(args, 0), &arg(args, 1))?.into();
    let held = rt.record(vec![proxy.clone()]);
    let revoke = rt.native_function("", 0, revoke, held);
    let result = rt.new_object();
    for (name, value) in [("proxy", proxy), ("revoke", revoke.into())] {
        let key = rt.name(name);
        rt.define(&result, &key, value, HIDDEN.with(Flags::ENUMERABLE));
    }
    Ok(result.into())
}

/// Revokes the proxy it was made with, once; later calls do nothing.
fn revoke(call: &mut Call<'_>, _: Value, _: &[Value]) -> Completion {
    let proxy = call.rt.record_get(&call.data, 0);
    call.rt.record_set(&call.data, 0, Value::NULL);
    call.rt.proxy_revoke(&proxy);
    Ok(Value::UNDEFINED)
}
