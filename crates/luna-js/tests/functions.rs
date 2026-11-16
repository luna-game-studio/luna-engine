//! Native functions and the intrinsics a realm starts with.

use luna_js::atom::{Atom, Name};
use luna_js::heap::{Ref, Value};
use luna_js::object::{Call, Class, Object};
use luna_js::realm::Intrinsic;
use luna_js::string::JsString;
use luna_js::{Completion, Runtime};

fn text(value: &Value) -> String {
    let string = JsString::from_value(value).expect("a string");
    String::from_utf16(&string.units().collect::<Vec<_>>()).unwrap()
}

/// Returns the sum of its numeric arguments, its data and its receiver.
fn sum(call: &mut Call<'_>, this: Value, args: &[Value]) -> Completion {
    let numbers = args.iter().chain([&call.data, &this]);
    let total: f64 = numbers.filter_map(Value::as_number).sum();
    Ok(Value::number(total))
}

#[test]
fn a_native_function_has_its_length_and_name_as_non_writable_configurable_properties() {
    let mut rt = Runtime::new();
    rt.new_realm();
    let function = rt.native_function("sum", 2, sum, Value::UNDEFINED);

    let keys = rt.own_property_keys(&function).unwrap();
    let keys: Vec<String> = keys.iter().map(|key| rt.describe(key.atom())).collect();
    assert_eq!(keys, ["length", "name"]);
    for (key, expected) in [(Atom::LENGTH, "2"), (Atom::NAME, "sum")] {
        let own = rt.get_own_property(&function, key).unwrap().unwrap();
        let value = own.value.unwrap();
        let shown = value
            .as_int32()
            .map_or_else(|| text(&value), |length| length.to_string());
        assert_eq!(shown, expected);
        assert_eq!(
            (own.writable, own.enumerable, own.configurable),
            (Some(false), Some(false), Some(true))
        );
        // Read-only to an assignment, and gone once deleted.
        let receiver = Value::from(function.clone());
        assert!(
            !rt.set(&function, &Name::fixed(key), Value::int32(9), &receiver)
                .unwrap()
        );
        assert!(rt.delete(&function, key).unwrap());
    }
    assert!(rt.own_property_keys(&function).unwrap().is_empty());

    // It is a function of the realm's `%Function.prototype%`, called but not constructed.
    let function = Value::from(function);
    assert!(rt.is_callable(&function) && !rt.is_constructor(&function));
    let proto = rt.get_prototype_of(&function.to_ref().unwrap()).unwrap();
    assert_eq!(
        proto.bits(),
        rt.intrinsic(Intrinsic::FunctionPrototype).bits()
    );
    let (this, args) = (Value::int32(1), [Value::int32(2), Value::number(0.5)]);
    assert_eq!(
        rt.call(&function, &this, &args).unwrap().as_number(),
        Some(3.5)
    );
    assert!(rt.construct(&function, &[], &function).is_err());
    let not_callable = Value::from(rt.new_object());
    assert!(rt.call(&not_callable, &this, &[]).is_err());
}

/// Returns its data when called, and an object holding `new.target` when constructed.
fn data(call: &mut Call<'_>, _: Value, _: &[Value]) -> Completion {
    Ok(call.data.clone())
}

fn made(call: &mut Call<'_>, this: Value, _: &[Value]) -> Completion {
    assert!(this.is_undefined());
    let object = call.rt.new_object();
    let key = call.rt.name("target");
    let target =
        luna_js::object::Descriptor::data(call.new_target.clone(), luna_js::object::Flags::ALL);
    call.rt.define_own_property(&object, &key, &target)?;
    Ok(object.into())
}

/// Returns an object made in the realm the runtime is running: the function's own.
fn fresh(call: &mut Call<'_>, _: Value, _: &[Value]) -> Completion {
    assert!(Ref::ptr_eq(&call.rt.realm(), &call.realm));
    Ok(call.rt.new_object().into())
}

#[test]
fn a_native_function_carries_its_host_data_and_its_realm() {
    let mut rt = Runtime::new();
    let first = rt.new_realm();
    let second = rt.new_realm();
    assert!(
        Ref::ptr_eq(&rt.realm(), &first),
        "the first realm is the current one"
    );

    let host = Value::from(JsString::from_str(&mut rt.heap, "host data"));
    let function = Value::from(rt.native_function("data", 0, data, host.clone()));
    let returned = rt.call(&function, &Value::UNDEFINED, &[]).unwrap();
    assert_eq!(
        returned.bits(),
        host.bits(),
        "the very value it was created with"
    );
    assert!(Ref::ptr_eq(
        &rt.function_realm(&function).unwrap().unwrap(),
        &first
    ));

    // A constructor is given `new.target`, and a call is not.
    let constructor = Value::from(rt.native_constructor("Made", 0, data, made, host));
    assert!(rt.is_constructor(&constructor));
    let object: Object = rt
        .construct(&constructor, &[], &function)
        .unwrap()
        .to_ref()
        .unwrap();
    let key = rt.name("target");
    let target = rt.get(&object, key.atom(), &object.clone().into()).unwrap();
    assert_eq!(target.bits(), function.bits());
    assert_eq!(
        text(&rt.call(&constructor, &Value::UNDEFINED, &[]).unwrap()),
        "host data"
    );

    // A function runs in the realm it was created in, whichever is current when it is
    // called, and the caller's realm is current again after.
    let other_proto = rt.heap.get(&second).intrinsic(Intrinsic::ObjectPrototype);
    let in_second = {
        let outer = rt.enter(&second);
        let function = Value::from(rt.native_function("fresh", 0, fresh, Value::UNDEFINED));
        rt.leave(outer);
        function
    };
    assert!(Ref::ptr_eq(
        &rt.function_realm(&in_second).unwrap().unwrap(),
        &second
    ));
    let object: Object = rt
        .call(&in_second, &Value::UNDEFINED, &[])
        .unwrap()
        .to_ref()
        .unwrap();
    assert_eq!(
        rt.get_prototype_of(&object).unwrap().bits(),
        other_proto.bits()
    );
    assert!(Ref::ptr_eq(&rt.realm(), &first));
    let function_proto = rt.get_prototype_of(&in_second.to_ref().unwrap()).unwrap();
    let second_function_proto = rt.heap.get(&second).intrinsic(Intrinsic::FunctionPrototype);
    assert_eq!(function_proto.bits(), second_function_proto.bits());
}

#[test]
fn a_realm_creates_its_object_and_function_prototypes_once_with_the_right_prototypes() {
    let mut rt = Runtime::new();
    let realm = rt.new_realm();
    let object_proto = rt.intrinsic(Intrinsic::ObjectPrototype);
    let function_proto = rt.intrinsic(Intrinsic::FunctionPrototype);

    // The same objects however often they are asked for.
    assert_eq!(
        rt.intrinsic(Intrinsic::ObjectPrototype).bits(),
        object_proto.bits()
    );
    assert_eq!(
        rt.heap
            .get(&realm)
            .intrinsic(Intrinsic::FunctionPrototype)
            .bits(),
        function_proto.bits()
    );

    // %Object.prototype% ends every chain; %Function.prototype% is a function that
    // inherits from it, takes anything and returns undefined.
    let object_proto_ref: Object = object_proto.to_ref().unwrap();
    assert!(rt.get_prototype_of(&object_proto_ref).unwrap().is_null());
    assert!(matches!(
        rt.heap.get(&object_proto_ref).class(),
        Class::Ordinary
    ));
    let function_proto_ref: Object = function_proto.to_ref().unwrap();
    assert_eq!(
        rt.get_prototype_of(&function_proto_ref).unwrap().bits(),
        object_proto.bits()
    );
    assert!(rt.is_callable(&function_proto) && !rt.is_constructor(&function_proto));
    let returned = rt
        .call(&function_proto, &Value::NULL, &[Value::int32(1)])
        .unwrap();
    assert!(returned.is_undefined());
    let length = rt
        .get(&function_proto_ref, Atom::LENGTH, &function_proto)
        .unwrap();
    let name = rt
        .get(&function_proto_ref, Atom::NAME, &function_proto)
        .unwrap();
    assert_eq!((length.as_int32(), text(&name).as_str()), (Some(0), ""));

    // What the realm creates starts from them.
    let object = rt.new_object();
    assert_eq!(
        rt.get_prototype_of(&object).unwrap().bits(),
        object_proto.bits()
    );
    let array = rt.new_array(Vec::new());
    let array_proto: Object = rt.get_prototype_of(&array).unwrap().to_ref().unwrap();
    assert!(matches!(rt.heap.get(&array_proto).class(), Class::Array(_)));
    assert_eq!(
        rt.get_prototype_of(&array_proto).unwrap().bits(),
        object_proto.bits()
    );

    // The errors the engine throws have the realm's prototypes, named as ECMA-262 names them.
    let error_proto = rt.intrinsic(Intrinsic::ErrorPrototype);
    let thrown: Object = rt.type_error("wrong").value.to_ref().unwrap();
    assert!(matches!(rt.heap.get(&thrown).class(), Class::Error));
    let proto: Object = rt.get_prototype_of(&thrown).unwrap().to_ref().unwrap();
    assert_eq!(
        Value::from(proto.clone()).bits(),
        rt.intrinsic(Intrinsic::TypeErrorPrototype).bits()
    );
    assert_eq!(
        rt.get_prototype_of(&proto).unwrap().bits(),
        error_proto.bits()
    );
    let read = |rt: &mut Runtime, key| text(&rt.get(&thrown, key, &thrown.clone().into()).unwrap());
    assert_eq!(
        (read(&mut rt, Atom::NAME), read(&mut rt, Atom::MESSAGE)),
        ("TypeError".into(), "wrong".into())
    );
    let bare: Object = rt
        .intrinsic(Intrinsic::RangeErrorPrototype)
        .to_ref()
        .unwrap();
    let message = rt.get(&bare, Atom::MESSAGE, &bare.clone().into()).unwrap();
    assert_eq!(text(&message), "");
    // Each native error's prototype has a `message` of its own.
    assert!(rt.get_own_property(&bare, Atom::MESSAGE).unwrap().is_some());

    // Another realm has its own.
    let other = rt.new_realm();
    let other_proto = rt.heap.get(&other).intrinsic(Intrinsic::ObjectPrototype);
    assert_ne!(other_proto.bits(), object_proto.bits());
}
