//! Objects share shapes, follow the ordinary internal methods, and give their names back.

use luna_js::Runtime;
use luna_js::atom::Name;
use luna_js::heap::{Ref, Value};
use luna_js::object::{Descriptor, Flags, Object};

fn runtime() -> Runtime {
    let mut rt = Runtime::new();
    rt.new_realm();
    rt
}

fn data(value: i32) -> Descriptor {
    Descriptor::data(Value::int32(value), Flags::ALL)
}

/// Defines a writable, enumerable, configurable property.
fn put(rt: &mut Runtime, object: &Object, key: &str, value: i32) {
    let name = rt.name(key);
    assert!(rt.define_own_property(object, &name, &data(value)).unwrap());
}

fn read(rt: &mut Runtime, object: &Object, key: &str) -> Option<i32> {
    let name = rt.name(key);
    let receiver = Value::from(object.clone());
    rt.get(object, name.atom(), &receiver).unwrap().as_int32()
}

fn keys(rt: &mut Runtime, object: &Object) -> Vec<String> {
    let names = rt.own_property_keys(object).unwrap();
    names.iter().map(|name| rt.describe(name.atom())).collect()
}

#[test]
fn objects_built_with_the_same_keys_in_the_same_order_share_a_shape() {
    let mut rt = runtime();
    let (one, two, other) = (rt.new_object(), rt.new_object(), rt.new_object());
    assert!(Ref::ptr_eq(&rt.shape(&one), &rt.shape(&two)));
    for object in [&one, &two] {
        put(&mut rt, object, "x", 1);
        put(&mut rt, object, "y", 2);
    }
    put(&mut rt, &other, "y", 2);
    put(&mut rt, &other, "x", 1);
    assert!(Ref::ptr_eq(&rt.shape(&one), &rt.shape(&two)));
    assert!(!Ref::ptr_eq(&rt.shape(&one), &rt.shape(&other)));
    assert_eq!(read(&mut rt, &one, "y"), Some(2));
    assert_eq!(read(&mut rt, &other, "x"), Some(1));

    // Not the same shape with other attributes, or another prototype.
    let (hidden, child) = (rt.new_object(), rt.object_with_proto(&one.clone().into()));
    let x = rt.name("x");
    let read_only = Descriptor::data(Value::int32(1), Flags::ENUMERABLE);
    assert!(rt.define_own_property(&hidden, &x, &read_only).unwrap());
    put(&mut rt, &hidden, "y", 2);
    put(&mut rt, &child, "x", 1);
    put(&mut rt, &child, "y", 2);
    assert!(!Ref::ptr_eq(&rt.shape(&one), &rt.shape(&hidden)));
    assert!(!Ref::ptr_eq(&rt.shape(&one), &rt.shape(&child)));
}

#[test]
fn adding_a_property_follows_an_existing_transition_and_creates_one_when_none_exists() {
    let mut rt = runtime();
    let first = rt.new_object();
    let empty = rt.shape(&first);
    put(&mut rt, &first, "a", 1);
    let with_a = rt.shape(&first);
    assert!(
        !Ref::ptr_eq(&empty, &with_a),
        "no transition existed: one was created"
    );
    assert_eq!(rt.heap.get(&with_a).len(), 1);

    let second = rt.new_object();
    let before = rt.heap.accounted();
    put(&mut rt, &second, "a", 5);
    assert!(
        Ref::ptr_eq(&rt.shape(&second), &with_a),
        "the transition is followed"
    );
    assert_eq!(rt.heap.accounted(), before + 8, "only the slot is new");

    // Slots are in the order the properties were added.
    put(&mut rt, &second, "b", 6);
    let shape = rt.shape(&second);
    let (a, b) = (rt.name("a"), rt.name("b"));
    assert_eq!(rt.heap.get(&shape).find(a.atom()), Some((0, Flags::ALL)));
    assert_eq!(rt.heap.get(&shape).find(b.atom()), Some((1, Flags::ALL)));
    assert!(
        Ref::ptr_eq(&rt.shape(&first), &with_a),
        "a shared shape never changes"
    );
}

#[test]
fn an_object_deleting_and_redefining_many_properties_gets_a_shape_of_its_own() {
    let mut rt = runtime();
    let (churned, calm) = (rt.new_object(), rt.new_object());
    for object in [&churned, &calm] {
        for (index, key) in ["a", "b", "c", "d"].into_iter().enumerate() {
            put(&mut rt, object, key, index as i32);
        }
    }
    assert!(rt.heap.get(&rt.shape(&churned)).is_shared());

    // A few changes of attributes keep the shapes shared: the same changes lead to the same
    // shape.
    let b = rt.name("b");
    let enumerable = |on| Descriptor {
        enumerable: Some(on),
        ..Descriptor::default()
    };
    for object in [&churned, &calm] {
        assert!(
            rt.define_own_property(object, &b, &enumerable(false))
                .unwrap()
        );
    }
    assert!(Ref::ptr_eq(&rt.shape(&churned), &rt.shape(&calm)));
    assert_eq!(keys(&mut rt, &churned), ["a", "b", "c", "d"]);
    assert_eq!(read(&mut rt, &churned, "d"), Some(3));

    // Many of them give the object a shape no other object has.
    for round in 0..8 {
        let on = round % 2 == 0;
        assert!(
            rt.define_own_property(&churned, &b, &enumerable(on))
                .unwrap()
        );
    }
    let own = rt.shape(&churned);
    assert!(!rt.heap.get(&own).is_shared());
    assert!(rt.heap.get(&rt.shape(&calm)).is_shared());

    // It then changes in place, and still answers like any object.
    put(&mut rt, &churned, "e", 9);
    assert!(Ref::ptr_eq(&rt.shape(&churned), &own));
    assert_eq!(keys(&mut rt, &churned), ["a", "b", "c", "d", "e"]);
    assert_eq!(read(&mut rt, &churned, "c"), Some(2));
    assert_eq!(read(&mut rt, &churned, "e"), Some(9));
    assert_eq!(read(&mut rt, &churned, "x"), None);

    // A deletion gives an object a shape of its own at once, as in QuickJS.
    let a = rt.name("a");
    assert!(rt.delete(&calm, a.atom()).unwrap());
    assert!(!rt.heap.get(&rt.shape(&calm)).is_shared());
    assert_eq!(keys(&mut rt, &calm), ["b", "c", "d"]);
    assert_eq!(read(&mut rt, &calm, "a"), None);

    // An object with very many properties has one too: finding a shared shape for the next
    // key would compare all of them.
    let big = rt.new_object();
    for index in 0..200 {
        put(&mut rt, &big, &format!("k{index}"), index);
    }
    assert!(!rt.heap.get(&rt.shape(&big)).is_shared());
    assert_eq!(read(&mut rt, &big, "k150"), Some(150));
}

#[test]
fn own_property_keys_list_integer_keys_ascending_then_strings_then_symbols_in_creation_order() {
    let mut rt = runtime();
    let object = rt.new_object();
    let (first, second) = (rt.new_symbol(Some("first")), rt.new_symbol(None));
    let names = [
        rt.name("b"),
        second.name(),
        rt.name("10"),
        rt.name("a"),
        rt.name("4294967294"),
        first.name(),
        rt.name("2"),
        rt.name("4294967295"),
        rt.name("-1"),
        rt.name("01"),
        rt.name("2147483648"),
    ];
    for name in &names {
        assert!(rt.define_own_property(&object, name, &data(0)).unwrap());
    }
    // 4294967295 is not an array index, and neither are the texts no integer is written as.
    assert_eq!(
        keys(&mut rt, &object),
        [
            "2",
            "10",
            "2147483648",
            "4294967294",
            "b",
            "a",
            "4294967295",
            "-1",
            "01",
            "Symbol()",
            "Symbol(first)"
        ]
    );
}

/// What `get_own_property` gives, as text: `value/get,set` then the attributes.
fn describe(rt: &mut Runtime, object: &Object, name: &Name) -> String {
    let Some(found) = rt.get_own_property(object, name.atom()).unwrap() else {
        return "none".to_string();
    };
    let what = match (&found.value, &found.get, &found.set) {
        (Some(value), None, None) => format!("{value:?}"),
        (None, Some(get), Some(set)) => {
            format!("get:{} set:{}", !get.is_undefined(), !set.is_undefined())
        }
        _ => panic!("a complete descriptor is a data or an accessor descriptor"),
    };
    let flag = |on: Option<bool>, letter: &str| match on {
        Some(true) => letter.to_string(),
        Some(false) => "-".to_string(),
        None => "?".to_string(),
    };
    let writable = found
        .writable
        .map_or(String::new(), |on| flag(Some(on), "w"));
    let enumerable = flag(found.enumerable, "e");
    format!(
        "{what} {writable}{enumerable}{}",
        flag(found.configurable, "c")
    )
}

#[test]
fn define_own_property_follows_validate_and_apply_property_descriptor_for_every_attribute_change() {
    let mut rt = runtime();
    let object = rt.new_object();
    let p = rt.name("p");
    let function = |rt: &mut Runtime| -> Value { rt.new_object().into() };
    let (getter, setter, other) = (function(&mut rt), function(&mut rt), function(&mut rt));
    let define = |rt: &mut Runtime, descriptor: Descriptor| {
        rt.define_own_property(&object, &p, &descriptor).unwrap()
    };
    let fields = Descriptor::default;

    // A new property takes the default for each field the descriptor leaves out.
    let blank = rt.new_object();
    assert!(rt.define_own_property(&blank, &p, &fields()).unwrap());
    assert_eq!(describe(&mut rt, &blank, &p), "undefined ---");
    assert!(define(&mut rt, data(1)));
    assert_eq!(describe(&mut rt, &object, &p), "1 wec");

    // A configurable property changes one attribute at a time and keeps the others.
    let writable = |on| Descriptor {
        writable: Some(on),
        ..fields()
    };
    let enumerable = |on| Descriptor {
        enumerable: Some(on),
        ..fields()
    };
    let configurable = |on| Descriptor {
        configurable: Some(on),
        ..fields()
    };
    let value = |value| Descriptor {
        value: Some(Value::int32(value)),
        ..fields()
    };
    assert!(define(&mut rt, writable(false)));
    assert_eq!(describe(&mut rt, &object, &p), "1 -ec");
    assert!(
        define(&mut rt, value(2)),
        "configurable, so its value still changes"
    );
    assert!(define(&mut rt, enumerable(false)));
    assert_eq!(describe(&mut rt, &object, &p), "2 --c");
    assert!(define(&mut rt, writable(true)));
    assert!(define(&mut rt, enumerable(true)));
    assert_eq!(describe(&mut rt, &object, &p), "2 wec");

    // Data to accessor and back: the attributes both kinds have stay, the others reset.
    let accessor = |get: &Value, set: &Value| Descriptor {
        get: Some(get.clone()),
        set: Some(set.clone()),
        ..fields()
    };
    assert!(define(&mut rt, accessor(&getter, &Value::UNDEFINED)));
    assert_eq!(describe(&mut rt, &object, &p), "get:true set:false ec");
    let only_set = Descriptor {
        set: Some(setter.clone()),
        ..fields()
    };
    assert!(define(&mut rt, only_set));
    assert_eq!(describe(&mut rt, &object, &p), "get:true set:true ec");
    assert!(define(&mut rt, value(3)));
    assert_eq!(describe(&mut rt, &object, &p), "3 -ec");

    // A non-configurable, writable data property: its value changes and it may become
    // read-only, and nothing else.
    assert!(define(&mut rt, writable(true)));
    assert!(define(&mut rt, configurable(false)));
    assert_eq!(describe(&mut rt, &object, &p), "3 we-");
    assert!(!define(&mut rt, configurable(true)));
    assert!(!define(&mut rt, enumerable(false)));
    assert!(!define(&mut rt, accessor(&getter, &setter)));
    assert!(
        define(&mut rt, enumerable(true)),
        "the attribute it has already"
    );
    assert!(define(&mut rt, value(4)));
    assert!(define(&mut rt, writable(false)));
    assert_eq!(describe(&mut rt, &object, &p), "4 -e-");

    // Read-only and non-configurable: only what it already is.
    assert!(!define(&mut rt, writable(true)));
    assert!(!define(&mut rt, value(5)));
    assert!(define(&mut rt, value(4)), "the same value");
    assert!(define(&mut rt, fields()));
    assert_eq!(describe(&mut rt, &object, &p), "4 -e-");
    let zero = |number: f64| Descriptor {
        value: Some(Value::number(number)),
        ..fields()
    };
    let q = rt.name("q");
    let fixed_zero = Descriptor::data(Value::number(0.0), Flags::NONE);
    assert!(rt.define_own_property(&object, &q, &fixed_zero).unwrap());
    let define_q = |rt: &mut Runtime, d: Descriptor| rt.define_own_property(&object, &q, &d);
    assert!(
        !define_q(&mut rt, zero(-0.0)).unwrap(),
        "0 and -0 are not the same value"
    );
    assert!(
        define_q(&mut rt, value(0)).unwrap(),
        "0 as an integer is the same value"
    );
    let nan = rt.name("nan");
    let fixed_nan = Descriptor::data(Value::number(f64::NAN), Flags::NONE);
    assert!(rt.define_own_property(&object, &nan, &fixed_nan).unwrap());
    assert!(
        rt.define_own_property(&object, &nan, &zero(f64::NAN))
            .unwrap()
    );

    // A non-configurable accessor keeps its functions.
    let r = rt.name("r");
    let fixed = Descriptor {
        configurable: Some(false),
        ..accessor(&getter, &setter)
    };
    assert!(rt.define_own_property(&object, &r, &fixed).unwrap());
    let define = |rt: &mut Runtime, descriptor: Descriptor| {
        rt.define_own_property(&object, &r, &descriptor).unwrap()
    };
    assert!(define(&mut rt, accessor(&getter, &setter)));
    assert!(!define(&mut rt, accessor(&other, &setter)));
    assert!(!define(&mut rt, accessor(&getter, &other)));
    assert!(!define(&mut rt, value(1)));
    assert!(!define(&mut rt, configurable(true)));
    assert_eq!(describe(&mut rt, &object, &r), "get:true set:true --");

    // A property cannot be added to an object that is not extensible.
    assert!(rt.prevent_extensions(&object).unwrap());
    let s = rt.name("s");
    assert!(!rt.define_own_property(&object, &s, &data(1)).unwrap());
    assert_eq!(describe(&mut rt, &object, &s), "none");
}

#[test]
fn get_and_set_walk_the_prototype_chain_and_set_on_a_read_only_inherited_property_fails() {
    let mut rt = runtime();
    let base = rt.new_object();
    let middle = rt.object_with_proto(&base.clone().into());
    let object = rt.object_with_proto(&middle.clone().into());
    let receiver = Value::from(object.clone());
    put(&mut rt, &base, "inherited", 1);
    let (inherited, fixed, missing) = (rt.name("inherited"), rt.name("fixed"), rt.name("missing"));
    let read_only = Descriptor::data(Value::int32(2), Flags::ENUMERABLE);
    assert!(rt.define_own_property(&base, &fixed, &read_only).unwrap());

    assert_eq!(read(&mut rt, &object, "inherited"), Some(1));
    assert!(rt.has_property(&object, inherited.atom()).unwrap());
    assert!(
        rt.get_own_property(&object, inherited.atom())
            .unwrap()
            .is_none()
    );
    assert!(
        rt.get(&object, missing.atom(), &receiver)
            .unwrap()
            .is_undefined()
    );
    assert!(!rt.has_property(&object, missing.atom()).unwrap());

    // Setting an inherited writable property makes an own one, and leaves the prototype's.
    assert!(
        rt.set(&object, &inherited, Value::int32(10), &receiver)
            .unwrap()
    );
    assert_eq!(read(&mut rt, &object, "inherited"), Some(10));
    assert_eq!(read(&mut rt, &base, "inherited"), Some(1));
    assert_eq!(describe(&mut rt, &object, &inherited), "10 wec");

    // A read-only one refuses, wherever it is on the chain.
    assert!(
        !rt.set(&object, &fixed, Value::int32(20), &receiver)
            .unwrap()
    );
    assert_eq!(read(&mut rt, &object, "fixed"), Some(2));
    assert!(
        rt.get_own_property(&object, fixed.atom())
            .unwrap()
            .is_none()
    );

    // An accessor on the chain is called with the receiver, for a read and for a write.
    fn stored(
        call: &mut luna_js::object::Call<'_>,
        this: Value,
        _: &[Value],
    ) -> luna_js::Completion {
        let object = this.to_ref().expect("the receiver is an object");
        let name = call.rt.name("stored");
        call.rt.get(&object, name.atom(), &this)
    }
    fn store(
        call: &mut luna_js::object::Call<'_>,
        this: Value,
        args: &[Value],
    ) -> luna_js::Completion {
        let object = this.to_ref().expect("the receiver is an object");
        let name = call.rt.name("stored");
        call.rt.set(&object, &name, args[0].clone(), &this)?;
        Ok(Value::UNDEFINED)
    }
    let (getter, setter) = (
        rt.native_function("get", 0, stored, Value::UNDEFINED),
        rt.native_function("set", 1, store, Value::UNDEFINED),
    );
    let through = rt.name("through");
    let accessor = Descriptor {
        get: Some(getter.into()),
        set: Some(setter.into()),
        enumerable: Some(true),
        configurable: Some(true),
        ..Descriptor::default()
    };
    assert!(
        rt.define_own_property(&middle, &through, &accessor)
            .unwrap()
    );
    assert!(
        rt.set(&object, &through, Value::int32(7), &receiver)
            .unwrap()
    );
    assert_eq!(
        read(&mut rt, &object, "stored"),
        Some(7),
        "stored on the receiver"
    );
    assert_eq!(read(&mut rt, &middle, "stored"), None);
    assert_eq!(read(&mut rt, &object, "through"), Some(7));

    // An accessor without a setter refuses a write; without a getter it reads undefined.
    let half = rt.name("half");
    let no_setter = Descriptor {
        get: Some(Value::UNDEFINED),
        configurable: Some(true),
        ..Descriptor::default()
    };
    assert!(rt.define_own_property(&base, &half, &no_setter).unwrap());
    assert!(!rt.set(&object, &half, Value::int32(1), &receiver).unwrap());
    assert!(
        rt.get(&object, half.atom(), &receiver)
            .unwrap()
            .is_undefined()
    );

    // The prototype chain is changed with the checks SetPrototypeOf makes.
    assert!(rt.set_prototype_of(&object, &Value::NULL).unwrap());
    assert!(rt.get_prototype_of(&object).unwrap().is_null());
    assert_eq!(read(&mut rt, &object, "fixed"), None);
    assert!(
        rt.set_prototype_of(&object, &middle.clone().into())
            .unwrap()
    );
    assert!(
        !rt.set_prototype_of(&base, &receiver).unwrap(),
        "a cycle is refused"
    );
    assert!(rt.prevent_extensions(&object).unwrap());
    assert!(!rt.set_prototype_of(&object, &Value::NULL).unwrap());
    assert!(
        rt.set_prototype_of(&object, &middle.into()).unwrap(),
        "the one it has"
    );
}

#[test]
fn prevent_extensions_seal_and_freeze_follow_set_integrity_level() {
    let mut rt = runtime();
    let make = |rt: &mut Runtime| {
        let object = rt.new_object();
        put(rt, &object, "data", 1);
        let accessor = Descriptor {
            get: Some(Value::UNDEFINED),
            set: Some(Value::UNDEFINED),
            enumerable: Some(true),
            configurable: Some(true),
            ..Descriptor::default()
        };
        let name = rt.name("accessor");
        assert!(rt.define_own_property(&object, &name, &accessor).unwrap());
        object
    };
    let (data_name, accessor_name, more) = (rt.name("data"), rt.name("accessor"), rt.name("more"));
    let receiver = |object: &Object| Value::from(object.clone());

    let open = make(&mut rt);
    assert!(rt.is_extensible(&open).unwrap());
    assert!(!rt.is_sealed(&open).unwrap() && !rt.is_frozen(&open).unwrap());

    let closed = make(&mut rt);
    assert!(rt.prevent_extensions(&closed).unwrap());
    assert!(!rt.is_extensible(&closed).unwrap());
    assert!(
        !rt.set(&closed, &more, Value::int32(1), &receiver(&closed))
            .unwrap()
    );
    assert!(
        rt.delete(&closed, data_name.atom()).unwrap(),
        "what it has can still go"
    );
    assert!(!rt.is_sealed(&closed).unwrap());

    let sealed = make(&mut rt);
    assert!(rt.seal(&sealed).unwrap());
    assert!(rt.is_sealed(&sealed).unwrap() && !rt.is_frozen(&sealed).unwrap());
    assert_eq!(describe(&mut rt, &sealed, &data_name), "1 we-");
    assert_eq!(
        describe(&mut rt, &sealed, &accessor_name),
        "get:false set:false e-"
    );
    assert!(!rt.delete(&sealed, data_name.atom()).unwrap());
    assert!(
        rt.set(&sealed, &data_name, Value::int32(2), &receiver(&sealed))
            .unwrap()
    );
    assert_eq!(read(&mut rt, &sealed, "data"), Some(2));

    let frozen = make(&mut rt);
    assert!(rt.freeze(&frozen).unwrap());
    assert!(rt.is_sealed(&frozen).unwrap() && rt.is_frozen(&frozen).unwrap());
    assert_eq!(describe(&mut rt, &frozen, &data_name), "1 -e-");
    assert_eq!(
        describe(&mut rt, &frozen, &accessor_name),
        "get:false set:false e-"
    );
    assert!(
        !rt.set(&frozen, &data_name, Value::int32(2), &receiver(&frozen))
            .unwrap()
    );
    assert!(!rt.delete(&frozen, accessor_name.atom()).unwrap());

    // An object with no property is sealed and frozen as soon as it is not extensible.
    let empty = rt.new_object();
    assert!(rt.prevent_extensions(&empty).unwrap());
    assert!(rt.is_sealed(&empty).unwrap() && rt.is_frozen(&empty).unwrap());
}

#[test]
fn a_cell_shared_by_two_shapes_frees_when_neither_holds_it() {
    let mut rt = runtime();
    // What making the realm left behind goes first.
    rt.collect();
    let start = rt.heap.accounted();
    let proto = rt.new_object();
    put(&mut rt, &proto, "inherited", 1);
    rt.collect();
    let with_proto = rt.heap.accounted();

    // Two shapes hold the prototype: the empty one and the one with a property.
    let (bare, full) = (
        rt.object_with_proto(&proto.clone().into()),
        rt.object_with_proto(&proto.clone().into()),
    );
    put(&mut rt, &full, "own", 2);
    assert!(!Ref::ptr_eq(&rt.shape(&bare), &rt.shape(&full)));
    drop(proto);
    assert_eq!(
        read(&mut rt, &full, "inherited"),
        Some(1),
        "the shapes keep it"
    );

    drop(bare);
    rt.collect();
    assert_eq!(
        read(&mut rt, &full, "inherited"),
        Some(1),
        "one shape still holds it"
    );
    assert!(rt.heap.accounted() > with_proto);

    drop(full);
    rt.collect();
    assert_eq!(
        rt.heap.accounted(),
        start,
        "the prototype went with its last shape"
    );

    // A cycle through a shape, an object that is its own prototype's prototype's child, is
    // freed by the pass too.
    let parent = rt.new_object();
    let child = rt.object_with_proto(&parent.clone().into());
    let back = rt.name("back");
    let link = Descriptor::data(child.clone().into(), Flags::ALL);
    assert!(rt.define_own_property(&parent, &back, &link).unwrap());
    drop((parent, child, back, link));
    assert!(rt.heap.accounted() > start);
    rt.collect();
    assert_eq!(rt.heap.accounted(), start);
}

#[test]
fn a_name_lives_as_long_as_something_holds_it_and_its_id_is_given_again_after() {
    let mut rt = runtime();
    rt.collect();
    let start = (rt.atoms.len(), rt.heap.accounted());

    // An id held by a live shape survives a pass.
    let keeper = rt.new_object();
    put(&mut rt, &keeper, "kept", 1);
    let kept = rt.name("kept").atom();
    rt.collect();
    assert_eq!(rt.describe(kept), "kept");
    assert_eq!(rt.name("kept").atom(), kept);
    assert_eq!(read(&mut rt, &keeper, "kept"), Some(1));

    // What a script that makes and drops many property names does: the table stays bounded.
    let mut most = 0;
    let rounds = if cfg!(miri) { 3 } else { 200 };
    for round in 0..rounds {
        let object = rt.new_object();
        for index in 0..50 {
            put(&mut rt, &object, &format!("name{round}_{index}"), index);
        }
        drop(object);
        rt.collect();
        most = most.max(rt.atoms.len());
        assert_eq!(rt.atoms.len(), start.0 + 1, "only the kept name is left");
    }
    assert!(most <= start.0 + 1);
    assert_eq!(rt.describe(kept), "kept");
    assert_eq!(read(&mut rt, &keeper, "kept"), Some(1));

    // The passes a growing heap runs by itself bound it as well.
    let passes = rt.heap.passes();
    let rounds = if cfg!(miri) { 300 } else { 2_000 };
    for round in 0..rounds {
        let object = rt.new_object();
        for index in 0..10 {
            put(&mut rt, &object, &format!("grown{round}_{index}"), index);
        }
    }
    assert!(
        rt.heap.passes() > passes,
        "the names' strings count toward the next pass"
    );
    assert!(rt.atoms.len() < 2_000, "{} names are left", rt.atoms.len());

    // A symbol's id goes the same way, and a name holds it like a string's.
    let symbol = rt.new_symbol(Some("mine"));
    let name = symbol.name();
    drop(symbol);
    rt.collect();
    assert_eq!(rt.describe(name.atom()), "Symbol(mine)");
    drop((name, keeper));
    rt.collect();
    assert_eq!((rt.atoms.len(), rt.heap.accounted()), start);
}
