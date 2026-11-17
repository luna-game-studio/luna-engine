//! Calls: frames on the value stack, tail calls, closures and what `toString` gives.

use std::thread;

use luna_js::heap::Value;
use luna_js::object::{Descriptor, JsObject};
use luna_js::string::JsString;
use luna_js::testing::{Host, text};
use luna_js::{Completion, Position};

/// Runs `source` and returns what it printed; fails on an exception.
fn printed(source: &str) -> String {
    let mut host = Host::new();
    if let Err(thrown) = host.run("test.js", source) {
        panic!("{}", host.describe(&thrown));
    }
    host.take_output()
}

/// The global `name` of `host`.
fn global(host: &mut Host, name: &str) -> Value {
    let (object, key) = (host.rt.global(), host.rt.name(name));
    host.rt
        .get(&object, key.atom(), &object.clone().into())
        .unwrap()
}

fn string(completion: Completion) -> String {
    let value = completion.expect("no exception");
    text(&JsString::from_value(&value).expect("a string"))
}

#[test]
fn a_javascript_call_does_not_grow_the_rust_stack() {
    let run = || {
        let source = "
            function down(n) { return n == 0 ? 0 : 1 + down(n - 1); }
            print(down(10000));
            function Chain(n) { this.rest = n == 0 ? null : new Chain(n - 1); }
            var chain = new Chain(10000), length = 0;
            while (chain) { length++; chain = chain.rest; }
            print(length);";
        printed(source)
    };
    let thread = thread::Builder::new().stack_size(256 * 1024).spawn(run);
    assert_eq!(thread.unwrap().join().unwrap(), "10000\n10001\n");
}

#[test]
fn a_strict_tail_call_reuses_the_frame() {
    let count = "
        function count(n, sum) { return n == 0 ? sum : count(n - 1, sum + 1); }
        print(count(1000000, 0));";
    assert_eq!(printed(&format!("'use strict';{count}")), "1000000\n");

    // Without tail calls the frames pile up to the stack limit, which is an error to catch.
    let mut host = Host::new();
    let thrown = host.run("test.js", count).unwrap_err();
    assert_eq!(
        host.describe(&thrown),
        "RangeError: Maximum call stack size exceeded"
    );
    assert_eq!(
        printed(&format!("try {{ {count} }} catch (e) {{ print(e.name); }}")),
        "RangeError\n"
    );

    // A tail call through `&&`, `||`, `??`, a comma, an arrow's body and a method; two
    // functions calling each other; more arguments than the caller's frame had.
    let forms = "'use strict';
        function and(n) { return n == 0 || and(n - 1); }
        function or(n) { return n != 0 && or(n - 1); }
        function nullish(n) { return n == 0 ? 'end' : null ?? nullish(n - 1); }
        function comma(n) { return n == 0 ? 'end' : (n, comma(n - 1)); }
        var arrow = n => n == 0 ? 'end' : arrow(n - 1);
        var o = { method(n) { return n == 0 ? this.name : this.method(n - 1); }, name: 'o' };
        function even(n) { return n == 0 ? true : odd(n - 1); }
        function odd(n) { return n == 0 ? false : even(n - 1); }
        function wide(n, a, b, c, d, e) { return n == 0 ? a + b + c + d + e : wide(n - 1, 1, 2, 3, 4, 5); }
        function narrow(n) { return wide(n); }
        print(and(300000), or(300000), nullish(300000), comma(300000), arrow(300000));
        print(o.method(300000), even(300001), narrow(300000));";
    assert_eq!(printed(forms), "true false end end end\no false 15\n");

    // Inside a `try`, and under `new`, a call in return position is an ordinary call.
    let not_tail = "'use strict';
        function caught(n) { try { return n == 0 ? 0 : caught(n - 1); } catch (e) { return e.name; } }
        function finished(n) { try { return n == 0 ? 0 : finished(n - 1); } finally { n; } }
        function Made(n) { this.n = n; return n == 0 ? undefined : helper(n); }
        function helper(n) { return 5; }
        print(caught(1000000), new Made(3).n);
        try { finished(1000000); } catch (e) { print(e.name); }";
    assert_eq!(printed(not_tail), "RangeError 3\nRangeError\n");
}

#[test]
fn a_read_before_initialisation_through_a_closure_throws_a_reference_error() {
    let source = "
        function read() { return late; }
        try { read(); } catch (e) { print(e.name + ': ' + e.message); }
        let late = 1;
        print(read());
        {
            const get = () => inner, set = () => { inner = 2; };
            try { get(); } catch (e) { print(e.name); }
            try { set(); } catch (e) { print(e.name); }
            let inner = 1;
            set();
            print(get());
        }
        function f(a = b, b) { return a; }
        try { f(); } catch (e) { print(e.name); }
        print(f(1));
        function g(a = () => b, b = 2) { return a(); }
        print(g());";
    let expected = "ReferenceError: cannot access 'late' before initialization\n1\n\
        ReferenceError\nReferenceError\n2\nReferenceError\n1\n2\n";
    assert_eq!(printed(source), expected);
}

#[test]
fn function_to_string_returns_the_source_text_of_the_function() {
    let source = "
        function declared(a, b) { return a + b; /* kept */ }
        var expression = function named ( x ) { return x; };
        var arrow = (x) =>  x * 2;
        var o = { method(a) { return a; }, get value() { return 1; }, plain: function () {} };
        print(declared.toString());
        print(expression.toString());
        print(arrow.toString());
        print(o.method.toString());
        print(o.plain.toString());
        print('' + print);
        print(declared + '');";
    let expected = "function declared(a, b) { return a + b; /* kept */ }\n\
        function named ( x ) { return x; }\n\
        (x) =>  x * 2\n\
        method(a) { return a; }\n\
        function () {}\n\
        function print() {\n    [native code]\n}\n\
        function declared(a, b) { return a + b; /* kept */ }\n";
    assert_eq!(printed(source), expected);

    // On what is not a function it throws.
    let mut host = Host::new();
    host.run(
        "test.js",
        "var f = function () {}; var toString = f.toString;",
    )
    .unwrap();
    let to_string = global(&mut host, "toString");
    let thrown = host.rt.call(&to_string, &Value::int32(1), &[]).unwrap_err();
    assert!(host.describe(&thrown).starts_with("TypeError: "));
    let f = global(&mut host, "f");
    assert_eq!(string(host.rt.call(&to_string, &f, &[])), "function () {}");
}

#[test]
fn an_exception_position_names_the_throwing_line_and_column() {
    let at = |source: &str| {
        let mut host = Host::new();
        let thrown = host.run("test.js", source).unwrap_err();
        let Position {
            source,
            line,
            column,
        } = *thrown.at.expect("a position");
        assert_eq!(source, "test.js");
        (line, column)
    };
    assert_eq!(at("var a = 1;\n  throw a;"), (2, 3));
    // In a function called from elsewhere, it is where the function throws.
    assert_eq!(
        at("function f() {\n  var x = 1;\n    throw x;\n}\nf();"),
        (3, 5)
    );
    // What the engine throws is where the operation is.
    assert_eq!(at("var o = null;\nvar y = 1 +\n  o.field;"), (3, 3));
    assert_eq!(
        at("function g() { return 1; }\n\ng(\n  missing());"),
        (4, 3)
    );
    assert_eq!(at("var n = 1;\nn();"), (2, 1));
    // A `finally` block passes the exception on from where it was thrown.
    assert_eq!(
        at("try {\n  throw 1;\n} finally {\n  var done = true;\n}"),
        (2, 3)
    );
    assert_eq!(
        at("function h() { try { null.x; } finally { } }\ntry { h(); } finally { }"),
        (1, 22)
    );
    // Caught and thrown again, it is where it is thrown again.
    assert_eq!(at("try { throw 1; } catch (e) {\n throw e; }"), (2, 2));
}

#[test]
fn a_function_called_from_rust_gets_its_this_and_arguments() {
    let mut host = Host::new();
    let source = "
        function sloppy(a, b) { return typeof this + ' ' + (this === globalObject) + ' ' + a + ' ' + b + ' ' + arguments.length; }
        function strict(a) { 'use strict'; return typeof this + ' ' + a; }
        function Made(a) { this.a = a; }
        var globalObject = this;
        var getter = { get deep() { return depth++ < 1000 ? this.deep : 'bottom'; } }, depth = 0;
        function reads() { try { return getter.deep; } catch (e) { return e.name + ' at ' + depth; } }";
    host.run("test.js", source).unwrap();
    let (sloppy, strict) = (global(&mut host, "sloppy"), global(&mut host, "strict"));
    let args = [Value::int32(1), Value::int32(2), Value::int32(3)];
    // Sloppy code sees the global object for no `this`, and a wrapper for a primitive.
    assert_eq!(
        string(host.rt.call(&sloppy, &Value::UNDEFINED, &args)),
        "object true 1 2 3"
    );
    assert_eq!(
        string(host.rt.call(&sloppy, &Value::int32(5), &[])),
        "object false undefined undefined 0"
    );
    assert_eq!(
        string(host.rt.call(&strict, &Value::int32(5), &args[..1])),
        "number 1"
    );
    assert_eq!(
        string(host.rt.call(&strict, &Value::UNDEFINED, &[])),
        "undefined undefined"
    );

    // `new` from Rust makes the object from the constructor's prototype.
    let made = global(&mut host, "Made");
    let object = host.rt.construct(&made, &args[..1], &made).ok().unwrap();
    let a = host.rt.name("a");
    assert_eq!(
        host.rt.get_v(&object, a.atom()).ok().unwrap().as_int32(),
        Some(1)
    );
    assert!(host.rt.instance_of(&object, &made).ok().unwrap());
    assert!(host.rt.construct(&sloppy, &[], &sloppy).is_ok());
    host.run("test.js", "var arrow = () => 1;").unwrap();
    let arrow = global(&mut host, "arrow");
    assert!(!host.rt.is_constructor(&arrow) && host.rt.is_callable(&arrow));
    assert!(host.rt.construct(&arrow, &[], &arrow).is_err());

    // A getter runs the interpreter again from native code: 256 such calls may be open,
    // this one from Rust among them.
    let reads = global(&mut host, "reads");
    assert_eq!(
        string(host.rt.call(&reads, &Value::UNDEFINED, &[])),
        "RangeError at 255"
    );
}

#[test]
fn an_element_of_arguments_is_its_parameter_until_it_is_redefined() {
    let mut host = Host::new();
    let source = "
        function f(a, b) { return { args: arguments, a: () => a, b: () => b, set(x, y) { a = x; b = y; } }; }
        var made = f(1, 2);";
    host.run("test.js", source).unwrap();
    let made = global(&mut host, "made");
    let field = |host: &mut Host, of: &Value, key: &str| {
        let key = host.rt.name(key);
        host.rt.get_v(of, key.atom()).unwrap()
    };
    let args = field(&mut host, &made, "args");
    let args_object = args.to_ref::<JsObject>().unwrap();
    let (read_a, read_b) = (field(&mut host, &made, "a"), field(&mut host, &made, "b"));
    let set = field(&mut host, &made, "set");
    let (zero, one) = (host.rt.name("0"), host.rt.name("1"));
    let state = |host: &mut Host| {
        let call = |host: &mut Host, f: &Value| host.rt.call(f, &Value::UNDEFINED, &[]).unwrap();
        let (a, b) = (call(host, &read_a), call(host, &read_b));
        let element = |host: &mut Host, key: &luna_js::atom::Name| {
            host.rt.get_v(&args, key.atom()).unwrap().as_int32()
        };
        (
            a.as_int32(),
            b.as_int32(),
            element(host, &zero),
            element(host, &one),
        )
    };
    assert_eq!(state(&mut host), (Some(1), Some(2), Some(1), Some(2)));

    // Defining a value writes the parameter; the element reads as an ordinary property.
    let value = |value: i32| Descriptor {
        value: Some(Value::int32(value)),
        ..Descriptor::default()
    };
    assert!(
        host.rt
            .define_own_property(&args_object, &zero, &value(5))
            .unwrap()
    );
    assert_eq!(state(&mut host), (Some(5), Some(2), Some(5), Some(2)));
    let own = host
        .rt
        .get_own_property(&args_object, zero.atom())
        .unwrap()
        .unwrap();
    assert_eq!(
        (own.writable, own.enumerable, own.configurable),
        (Some(true), Some(true), Some(true))
    );

    // Made read-only with a value: the parameter gets the value, and from then on goes
    // its own way.
    let frozen = Descriptor {
        writable: Some(false),
        ..value(6)
    };
    assert!(
        host.rt
            .define_own_property(&args_object, &zero, &frozen)
            .unwrap()
    );
    assert_eq!(state(&mut host), (Some(6), Some(2), Some(6), Some(2)));
    // Made an accessor, the other one too.
    let getter = Descriptor {
        get: Some(read_a.clone()),
        ..Descriptor::default()
    };
    assert!(
        host.rt
            .define_own_property(&args_object, &one, &getter)
            .unwrap()
    );
    let both = [Value::int32(8), Value::int32(9)];
    host.rt.call(&set, &Value::UNDEFINED, &both).unwrap();
    assert_eq!(state(&mut host), (Some(8), Some(9), Some(6), Some(8)));

    // A definition the property refuses changes nothing: it is not configurable now.
    let enumerable = Descriptor {
        enumerable: Some(false),
        configurable: Some(false),
        ..Descriptor::default()
    };
    let made = host
        .run("test.js", "var again = f(1, 2);")
        .map(|_| global(&mut host, "again"))
        .unwrap();
    let args = field(&mut host, &made, "args")
        .to_ref::<JsObject>()
        .unwrap();
    assert!(
        host.rt
            .define_own_property(&args, &zero, &enumerable)
            .unwrap()
    );
    let back = Descriptor {
        enumerable: Some(true),
        ..Descriptor::default()
    };
    assert!(!host.rt.define_own_property(&args, &zero, &back).unwrap());
    // It is still the parameter.
    let set = field(&mut host, &made, "set");
    host.rt.call(&set, &Value::UNDEFINED, &both).unwrap();
    assert_eq!(
        host.rt.get(&args, zero.atom(), &made).unwrap().as_int32(),
        Some(8)
    );
    assert!(!host.rt.delete(&args, zero.atom()).unwrap());
}

#[test]
fn a_call_of_what_is_not_a_function_names_what_the_source_calls() {
    let failure = |source: &str| {
        let mut host = Host::new();
        let thrown = host.run("test.js", source).unwrap_err();
        host.describe(&thrown)
    };
    assert_eq!(
        failure("var object = {}; object.missing(1 ? 2 : 3);"),
        "TypeError: 'missing' is not a function"
    );
    assert_eq!(
        failure("var value = 1; value();"),
        "TypeError: 'value' is not a function"
    );
    assert_eq!(
        failure("var object = { plain: {} }; new object.plain();"),
        "TypeError: 'plain' is not a constructor"
    );
    assert_eq!(
        failure("'use strict'; function f(g) { return g.tail(); } f({});"),
        "TypeError: 'tail' is not a function"
    );
    // What a call's result or a computed member is has no name in the source.
    assert_eq!(
        failure("function f() { return 1; } f()();"),
        "TypeError: the value called is not a function"
    );
}

#[test]
fn a_null_object_throws_before_the_key_of_a_member_read_and_written_is_converted() {
    let source = "
        var log = '', key = { toString() { log += 'key '; return 'k'; } };
        var value = () => { log += 'value '; return 1; };
        var object = null;
        try { object[key] += value(); } catch (error) { log += error.constructor.name + ' '; }
        try { object[key]++; } catch (error) { log += error.constructor.name + ' '; }
        // A plain assignment evaluates its right side first, and converts the key last.
        try { object[key] = value(); } catch (error) { log += error.constructor.name + ' '; }
        object = { k: 1 };
        object[key] += value();
        print(log + object.k);";
    assert_eq!(
        printed(source),
        "TypeError TypeError value TypeError key value 2\n"
    );
}

#[test]
fn a_value_defined_on_an_element_of_arguments_reaches_its_parameter() {
    let source = "
        (function (a, b) {
            Object.defineProperty(arguments, '0', { value: 20, writable: false });
            Object.defineProperty(arguments, '1', { value: 30 });
            print(a, arguments[0], b, arguments[1]);
            a = 1; b = 2;
            print(a, arguments[0], b, arguments[1]);
        })(0, 1);";
    assert_eq!(printed(source), "20 20 30 30\n1 20 2 2\n");
}

#[test]
fn a_var_of_the_body_named_as_a_parameter_is_its_own_binding_when_the_parameters_have_expressions()
{
    let source = "print((function (a, b = () => a) { var a = 9; return [a, b()]; })(4));
        print((function (a, b = () => a) { var a; return [a, b()]; })(4));
        print(((a, b = () => a) => { var a = 9; return [a, b()]; })(4));
        print((function (a, b = () => a) { function a() {} return [typeof a, b()]; })(4));
        print((function (a, b = () => { a = 5; }) { var a; b(); return a; })(4));
        print((function (a, b = () => a) { var a = 9; return eval('a') + b(); })(4));";
    assert_eq!(printed(source), "9,4\n4,4\n9,4\nfunction,4\n4\n13\n");
}

#[test]
fn caller_and_arguments_of_a_sloppy_function_with_a_prototype_read_undefined_and_others_throw() {
    let source = "function kind(get) { try { return String(get()); } catch (e) { return e.constructor.name; } }
        function f() {}
        print(kind(() => f.caller), kind(() => f.arguments), kind(() => (function () {}).caller),
              kind(() => Function('').arguments));
        print(kind(() => (function () { 'use strict'; }).caller), kind(() => f.bind().caller),
              kind(() => (() => 1).caller), kind(() => ({ m() {} }).m.arguments),
              kind(() => (class {}).caller), kind(() => (function* () {}).caller),
              kind(() => (async function () {}).arguments), kind(() => Function.prototype.caller));
        print(kind(() => { f.caller = 1; }), kind(() => { f.arguments = 1; }));
        var caller = Object.getOwnPropertyDescriptor(Function.prototype, 'caller');
        var args = Object.getOwnPropertyDescriptor(Function.prototype, 'arguments');
        print(caller.get === caller.set && caller.get === args.get && args.get === args.set);
        print(kind(() => caller.get()), kind(() => caller.get.call(f, 1)), kind(() => caller.get.call({})));
        print(Object.hasOwn(f, 'caller'), Object.hasOwn(f, 'arguments'));";
    assert_eq!(
        printed(source),
        "undefined undefined undefined undefined\n\
         TypeError TypeError TypeError TypeError TypeError TypeError TypeError TypeError\n\
         TypeError TypeError\ntrue\nTypeError TypeError TypeError\nfalse false\n"
    );
}

#[test]
fn a_var_named_arguments_starts_with_the_value_the_parameters_left_it() {
    let source = "print((function (a = (arguments = 5)) { var arguments; return arguments; })());
        print((function (a = (arguments = 5), b = () => arguments) { var arguments = 6; return [arguments, b()]; })());
        print((function (a = 1) { var arguments; return arguments.length; })(1, 2));
        print((function (a) { var arguments; return arguments.length; })(1, 2, 3));";
    assert_eq!(printed(source), "5\n6,5\n2\n3\n");
}
