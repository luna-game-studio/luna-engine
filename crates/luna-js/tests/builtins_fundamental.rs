//! The global object and the fundamental objects: `Object`, `Function.prototype`, `Boolean`,
//! `Symbol`, `Error` and its kin, and the global functions.

use luna_js::testing::Host;

/// Runs `source` and returns what it printed; fails on an exception.
fn printed(source: &str) -> String {
    let mut host = Host::new();
    if let Err(thrown) = host.run("test.js", source) {
        panic!("{}", host.describe(&thrown));
    }
    host.take_output()
}

/// A function of an intrinsic: the expression of the object that has it, the expression of
/// its key, its `length` and its `name`.
type Function = (&'static str, &'static str, u32, &'static str);

/// The functions of clauses 19 and 20, with the `length` and `name` ECMA-262 gives each.
const FUNCTIONS: &[Function] = &[
    ("globalThis", "'isFinite'", 1, "isFinite"),
    ("globalThis", "'isNaN'", 1, "isNaN"),
    ("globalThis", "'parseFloat'", 1, "parseFloat"),
    ("globalThis", "'parseInt'", 2, "parseInt"),
    ("globalThis", "'Object'", 1, "Object"),
    ("globalThis", "'Function'", 1, "Function"),
    ("globalThis", "'Boolean'", 1, "Boolean"),
    ("globalThis", "'Symbol'", 0, "Symbol"),
    ("globalThis", "'Error'", 1, "Error"),
    ("globalThis", "'EvalError'", 1, "EvalError"),
    ("globalThis", "'RangeError'", 1, "RangeError"),
    ("globalThis", "'ReferenceError'", 1, "ReferenceError"),
    ("globalThis", "'SyntaxError'", 1, "SyntaxError"),
    ("globalThis", "'TypeError'", 1, "TypeError"),
    ("globalThis", "'URIError'", 1, "URIError"),
    ("globalThis", "'AggregateError'", 2, "AggregateError"),
    ("Object", "'assign'", 2, "assign"),
    ("Object", "'create'", 2, "create"),
    ("Object", "'defineProperties'", 2, "defineProperties"),
    ("Object", "'defineProperty'", 3, "defineProperty"),
    ("Object", "'entries'", 1, "entries"),
    ("Object", "'freeze'", 1, "freeze"),
    ("Object", "'fromEntries'", 1, "fromEntries"),
    (
        "Object",
        "'getOwnPropertyDescriptor'",
        2,
        "getOwnPropertyDescriptor",
    ),
    (
        "Object",
        "'getOwnPropertyDescriptors'",
        1,
        "getOwnPropertyDescriptors",
    ),
    ("Object", "'getOwnPropertyNames'", 1, "getOwnPropertyNames"),
    (
        "Object",
        "'getOwnPropertySymbols'",
        1,
        "getOwnPropertySymbols",
    ),
    ("Object", "'getPrototypeOf'", 1, "getPrototypeOf"),
    ("Object", "'hasOwn'", 2, "hasOwn"),
    ("Object", "'is'", 2, "is"),
    ("Object", "'isExtensible'", 1, "isExtensible"),
    ("Object", "'isFrozen'", 1, "isFrozen"),
    ("Object", "'isSealed'", 1, "isSealed"),
    ("Object", "'keys'", 1, "keys"),
    ("Object", "'preventExtensions'", 1, "preventExtensions"),
    ("Object", "'seal'", 1, "seal"),
    ("Object", "'setPrototypeOf'", 2, "setPrototypeOf"),
    ("Object", "'values'", 1, "values"),
    ("Object.prototype", "'constructor'", 1, "Object"),
    ("Object.prototype", "'hasOwnProperty'", 1, "hasOwnProperty"),
    ("Object.prototype", "'isPrototypeOf'", 1, "isPrototypeOf"),
    (
        "Object.prototype",
        "'propertyIsEnumerable'",
        1,
        "propertyIsEnumerable",
    ),
    ("Object.prototype", "'toLocaleString'", 0, "toLocaleString"),
    ("Object.prototype", "'toString'", 0, "toString"),
    ("Object.prototype", "'valueOf'", 0, "valueOf"),
    ("Function.prototype", "'constructor'", 1, "Function"),
    ("Function.prototype", "'apply'", 2, "apply"),
    ("Function.prototype", "'bind'", 1, "bind"),
    ("Function.prototype", "'call'", 1, "call"),
    ("Function.prototype", "'toString'", 0, "toString"),
    ("Boolean.prototype", "'constructor'", 1, "Boolean"),
    ("Boolean.prototype", "'toString'", 0, "toString"),
    ("Boolean.prototype", "'valueOf'", 0, "valueOf"),
    ("Symbol", "'for'", 1, "for"),
    ("Symbol", "'keyFor'", 1, "keyFor"),
    ("Symbol.prototype", "'constructor'", 0, "Symbol"),
    ("Symbol.prototype", "'toString'", 0, "toString"),
    ("Symbol.prototype", "'valueOf'", 0, "valueOf"),
    ("Error.prototype", "'constructor'", 1, "Error"),
    ("Error.prototype", "'toString'", 0, "toString"),
    ("EvalError.prototype", "'constructor'", 1, "EvalError"),
    ("RangeError.prototype", "'constructor'", 1, "RangeError"),
    (
        "ReferenceError.prototype",
        "'constructor'",
        1,
        "ReferenceError",
    ),
    ("SyntaxError.prototype", "'constructor'", 1, "SyntaxError"),
    ("TypeError.prototype", "'constructor'", 1, "TypeError"),
    ("URIError.prototype", "'constructor'", 1, "URIError"),
    (
        "AggregateError.prototype",
        "'constructor'",
        2,
        "AggregateError",
    ),
];

/// The other properties: the object's expression, the key's, what `typeof` gives the value
/// or the text of the value itself, and its attributes (writable, enumerable,
/// configurable; `a` for an accessor in place of the first).
const PROPERTIES: &[(&str, &str, &str, &str)] = &[
    ("globalThis", "'globalThis'", "object", "w-c"),
    ("globalThis", "'Infinity'", "Infinity", "---"),
    ("globalThis", "'NaN'", "NaN", "---"),
    ("globalThis", "'undefined'", "undefined", "---"),
    ("Object", "'prototype'", "object", "---"),
    ("Function", "'prototype'", "function", "---"),
    ("Boolean", "'prototype'", "object", "---"),
    ("Symbol", "'prototype'", "object", "---"),
    ("Error", "'prototype'", "object", "---"),
    ("TypeError", "'prototype'", "object", "---"),
    ("AggregateError", "'prototype'", "object", "---"),
    (
        "Function.prototype",
        "Symbol.hasInstance",
        "function",
        "---",
    ),
    ("Function.prototype", "'length'", "0", "--c"),
    ("Function.prototype", "'name'", "", "--c"),
    ("Symbol", "'asyncIterator'", "symbol", "---"),
    ("Symbol", "'hasInstance'", "symbol", "---"),
    ("Symbol", "'isConcatSpreadable'", "symbol", "---"),
    ("Symbol", "'iterator'", "symbol", "---"),
    ("Symbol", "'match'", "symbol", "---"),
    ("Symbol", "'matchAll'", "symbol", "---"),
    ("Symbol", "'replace'", "symbol", "---"),
    ("Symbol", "'search'", "symbol", "---"),
    ("Symbol", "'species'", "symbol", "---"),
    ("Symbol", "'split'", "symbol", "---"),
    ("Symbol", "'toPrimitive'", "symbol", "---"),
    ("Symbol", "'toStringTag'", "symbol", "---"),
    ("Symbol", "'unscopables'", "symbol", "---"),
    ("Symbol.prototype", "Symbol.toPrimitive", "function", "--c"),
    ("Symbol.prototype", "Symbol.toStringTag", "Symbol", "--c"),
    ("Symbol.prototype", "'description'", "undefined", "a-c"),
    ("Error.prototype", "'message'", "", "w-c"),
    ("Error.prototype", "'name'", "Error", "w-c"),
    ("RangeError.prototype", "'message'", "", "w-c"),
    ("RangeError.prototype", "'name'", "RangeError", "w-c"),
    ("AggregateError.prototype", "'message'", "", "w-c"),
    (
        "AggregateError.prototype",
        "'name'",
        "AggregateError",
        "w-c",
    ),
];

#[test]
fn every_intrinsic_of_clauses_19_and_20_has_the_length_name_and_attributes_ecma_262_gives() {
    let mut source = "
        function attributes(found) {
            return (found.get || found.set ? 'a' : found.writable ? 'w' : '-') +
                (found.enumerable ? 'e' : '-') + (found.configurable ? 'c' : '-');
        }
        function own(object, key) {
            var found = Object.getOwnPropertyDescriptor(object, key);
            return found ? attributes(found) : 'missing';
        }
        function fn(object, key) {
            var value = object[key];
            print(typeof value, value.length, value.name, own(value, 'length'), own(value, 'name'),
                own(object, key));
        }
        function property(object, key) {
            var found = Object.getOwnPropertyDescriptor(object, key);
            if (!found) return print('missing');
            var value = found.value, kind = typeof value;
            print(kind == 'string' || kind == 'number' || kind == 'undefined' ? '' + value : kind,
                attributes(found));
        }\n"
    .to_string();
    let mut expected = String::new();
    for (object, key, length, name) in FUNCTIONS {
        source.push_str(&format!("fn({object}, {key});\n"));
        expected.push_str(&format!("function {length} {name} --c --c w-c\n"));
    }
    for (object, key, value, attributes) in PROPERTIES {
        source.push_str(&format!("property({object}, {key});\n"));
        expected.push_str(&format!("{value} {attributes}\n"));
    }
    let printed = printed(&source);
    let wrong: Vec<String> = printed
        .lines()
        .zip(expected.lines())
        .zip(
            FUNCTIONS
                .iter()
                .map(|f| (f.0, f.1))
                .chain(PROPERTIES.iter().map(|p| (p.0, p.1))),
        )
        .filter(|((printed, expected), _)| printed != expected)
        .map(|((printed, expected), (object, key))| {
            format!("{object}[{key}]: {printed:?}, expected {expected:?}")
        })
        .collect();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    assert_eq!(printed.lines().count(), expected.lines().count());

    // The functions that have other names or attributes than a method's.
    let source = "
        var has = Function.prototype[Symbol.hasInstance], to = Symbol.prototype[Symbol.toPrimitive];
        var description = Object.getOwnPropertyDescriptor(Symbol.prototype, 'description');
        print(has.name, has.length, to.name, to.length, description.get.name, description.set);
        print(Object.getPrototypeOf(TypeError) === Error, Object.getPrototypeOf(AggregateError) === Error);
        print(Object.getPrototypeOf(RangeError.prototype) === Error.prototype);
        print(Object.getPrototypeOf(Function.prototype) === Object.prototype, typeof Function.prototype);
        print(Object.getPrototypeOf(Object.prototype), Object.getPrototypeOf(Boolean.prototype) === Object.prototype);
        print(globalThis === this, Object.prototype.toString.call(Boolean.prototype), Boolean.prototype.valueOf());";
    assert_eq!(
        self::printed(source),
        "[Symbol.hasInstance] 1 [Symbol.toPrimitive] 1 get description undefined\n\
         true true\ntrue\ntrue function\nnull true\ntrue [object Boolean] false\n"
    );
}

#[test]
fn object_define_properties_applies_descriptors_in_key_order_and_stops_at_the_first_failure() {
    let source = "
        var log = '';
        var read = function (name, value) {
            return { get value() { log += name; return value; }, enumerable: true };
        };
        var made = Object.defineProperties({}, { b: read('b', 1), 1: read('1', 2), a: read('a', 3) });
        print(log, Object.keys(made).join());

        var target = {};
        Object.defineProperty(target, 'fixed', { value: 1 });
        try {
            Object.defineProperties(target, { a: { value: 1 }, fixed: { value: 2 }, z: { value: 3 } });
        } catch (error) {
            print(error instanceof TypeError, 'a' in target, 'z' in target, target.fixed);
        }

        // Every descriptor is read before the first property is defined.
        target = {};
        try {
            Object.defineProperties(target, { a: { value: 1 }, b: 5 });
        } catch (error) {
            print(error instanceof TypeError, 'a' in target);
        }

        // A key that is not enumerable is not a descriptor.
        var descriptors = { seen: { value: 1 } };
        Object.defineProperty(descriptors, 'hidden', { value: { value: 2 }, enumerable: false });
        print(Object.getOwnPropertyNames(Object.defineProperties({}, descriptors)).join());";
    assert_eq!(
        printed(source),
        "1ba 1,b,a\ntrue true false 1\ntrue false\nseen\n"
    );
}

#[test]
fn object_assign_copies_own_enumerable_string_and_symbol_keys_in_order() {
    let source = "
        var log = '', symbol = Symbol('s');
        var source = {
            get b() { log += 'b'; return 1; },
            get 2() { log += '2'; return 2; },
            get a() { log += 'a'; return 3; },
        };
        Object.defineProperty(source, symbol, { get: function () { log += 's'; return 4; }, enumerable: true });
        Object.defineProperty(source, 'hidden', { get: function () { log += 'h'; return 5; } });
        function Inherits() { this.own = 6; }
        Inherits.prototype.inherited = 7;
        var target = {};
        print(Object.assign(target, source, null, undefined, new Inherits()) === target, log);
        print(target.b, target[2], target.a, target[symbol], 'hidden' in target, target.own, 'inherited' in target);
        print(Object.getOwnPropertyDescriptor(target, 'b').value);

        // An assignment the target refuses throws, and what was copied before stays.
        var frozen = Object.freeze({ a: 0 });
        try { Object.assign(frozen, { a: 1 }); } catch (error) { print(error instanceof TypeError, frozen.a); }
        try { Object.assign(null, {}); } catch (error) { print(error instanceof TypeError); }
        print(typeof Object.assign(true), Object.assign(true).valueOf());";
    assert_eq!(
        printed(source),
        "true 2bas\n1 2 3 4 false 6 false\n1\ntrue 0\ntrue\nobject true\n"
    );
}

#[test]
fn object_entries_keys_and_values_follow_own_property_keys_order() {
    let source = "
        var object = { b: 1, 10: 'x', a: 2, 2: 'y' };
        object[Symbol('s')] = 3;
        Object.defineProperty(object, 'hidden', { value: 4 });
        print(Object.keys(object).join());
        print(Object.values(object).join());
        var entries = Object.entries(object);
        print(entries.length, entries[0].join(), entries[3].join(), Array.isArray(entries[1]));
        print(Object.getOwnPropertyNames(object).join(), Object.getOwnPropertySymbols(object).length);

        // A key that is gone, or hidden, by the time it is reached is left out.
        var shrinking = { get first() { delete this.second; return 1; }, second: 2,
            get third() { Object.defineProperty(this, 'fourth', { enumerable: false }); return 3; },
            fourth: 4 };
        print(Object.values(shrinking).join());
        print(Object.keys([5, 6]).join(), Object.entries('').length, Object.keys(7).length);
        try { Object.keys(undefined); } catch (error) { print(error instanceof TypeError); }";
    assert_eq!(
        printed(source),
        "2,10,b,a\ny,x,1,2\n4 2,y a,2 true\n2,10,b,a,hidden 1\n1,3\n0,1 0 0\ntrue\n"
    );
}

#[test]
fn bound_functions_have_the_bound_name_and_length_and_construct_with_the_target() {
    let source = "
        function list(a, b, c) { return [this.tag, a, b, c].join(); }
        var bound = list.bind({ tag: 't' }, 1);
        print(bound.name, bound.length, bound(2, 3), bound.call({ tag: 'other' }, 4));
        print(list.bind(null, 1, 2, 3, 4).length, bound.bind(null).name);
        print(Object.prototype.hasOwnProperty.call(bound, 'prototype'), typeof bound);
        // Its text is ECMA-262's NativeFunction, which a name with a space is not.
        print(Object.getPrototypeOf(bound) === Function.prototype, bound.toString());

        function Point(x, y) { this.x = x; this.y = y; this.target = new.target; }
        var BoundPoint = Point.bind({ ignored: true }, 1);
        var point = new BoundPoint(2);
        print(point.x, point.y, point.target === Point, point.ignored);
        print(point instanceof Point, point instanceof BoundPoint, Object.getPrototypeOf(point) === Point.prototype);

        // The length follows the target's own `length`, when that is a number.
        function sized() {}
        Object.defineProperty(sized, 'length', { value: Infinity });
        print(sized.bind().length, sized.bind(null, 1).length);
        Object.defineProperty(sized, 'length', { value: -Infinity });
        print(sized.bind().length);
        Object.defineProperty(sized, 'length', { value: '3' });
        Object.defineProperty(sized, 'name', { value: 5 });
        print(sized.bind().length, '[' + sized.bind().name + ']');
        var arrow = () => 1;
        try { new (arrow.bind())(); } catch (error) { print(error instanceof TypeError); }
        try { Function.prototype.bind.call({}); } catch (error) { print(error instanceof TypeError); }";
    assert_eq!(
        printed(source),
        "bound list 2 t,1,2,3 t,1,4,\n0 bound bound list\nfalse function\n\
         true function () {\n    [native code]\n}\n1 2 true undefined\ntrue true true\n\
         Infinity Infinity\n0\n0 [bound ]\ntrue\ntrue\n"
    );
}

#[test]
fn symbol_for_returns_one_symbol_per_key_and_key_for_reads_it_back() {
    let source = "
        var first = Symbol.for('key'), second = Symbol.for('key');
        print(first === second, typeof first, first.description, Symbol.keyFor(first));
        print(Symbol('key') === first, Symbol.keyFor(Symbol('key')), Symbol.keyFor(Symbol.iterator));
        print(Symbol.for().description, Symbol.for(1) === Symbol.for('1'));
        print(first.toString(), Symbol().description, Symbol('').description === '', Symbol().toString());
        print(Object(first) == first, Object(first) === first, typeof Object(first), Object(first).valueOf() === first);
        print(Object.prototype.toString.call(first), first[Symbol.toPrimitive]() === first);
        try { Symbol.keyFor('key'); } catch (error) { print(error instanceof TypeError); }
        try { new Symbol(); } catch (error) { print(error instanceof TypeError); }
        try { first + ''; } catch (error) { print(error instanceof TypeError); }
        try { Symbol.for(first); } catch (error) { print(error instanceof TypeError); }
        try { Symbol.prototype.toString.call({}); } catch (error) { print(error instanceof TypeError); }";
    assert_eq!(
        printed(source),
        "true symbol key key\nfalse undefined undefined\nundefined true\n\
         Symbol(key) undefined true Symbol()\ntrue false object true\n\
         [object Symbol] true\ntrue\ntrue\ntrue\ntrue\ntrue\n"
    );
}

#[test]
fn an_error_with_a_cause_option_has_an_own_cause_and_one_without_has_none() {
    let source = "
        var has = function (object, key) { return Object.prototype.hasOwnProperty.call(object, key); };
        var error = new Error('m', { cause: 0 });
        var found = Object.getOwnPropertyDescriptor(error, 'cause');
        print(error.message, has(error, 'cause'), error.cause, found.writable, found.enumerable, found.configurable);
        print(has(new Error('m'), 'cause'), has(new Error('m', {}), 'cause'), has(new Error('m', 1), 'cause'));
        print(has(new RangeError('r', { cause: undefined }), 'cause'), has(Error('m', { cause: 1 }), 'cause'));
        function Options() {}
        Options.prototype.cause = 'inherited';
        print(new TypeError('t', new Options()).cause, has(new Error(undefined, { cause: 1 }), 'message'));
        print(Object.getOwnPropertyNames(new Error('m', { cause: 1 })).join());

        var error = new TypeError(7);
        print(error.message === '7', error.name, error instanceof TypeError, error instanceof Error, error.toString());
        print(Error.prototype.toString.call({ name: 'N' }), Error.prototype.toString.call({ message: 'm' }),
            Error.prototype.toString.call({ name: '', message: 'only' }), Error.prototype.toString.call({}));
        print(Object.prototype.toString.call(error), Error('called').message, Error() instanceof Error);
        try { Error.prototype.toString.call(1); } catch (thrown) { print(thrown instanceof TypeError); }
        try { null.property; } catch (thrown) { print(thrown.constructor === TypeError, thrown instanceof TypeError); }
        try { missing; } catch (thrown) { print(thrown.constructor === ReferenceError, thrown.name); }";
    assert_eq!(
        printed(source),
        "m true 0 true false true\nfalse false false\ntrue true\ninherited false\n\
         message,cause,stack\ntrue TypeError true true TypeError: 7\n\
         N Error: m only Error\n[object Error] called true\ntrue\ntrue true\n\
         true ReferenceError\n"
    );
}

#[test]
fn aggregate_error_keeps_its_errors_as_an_array() {
    let source = "
        var list = [1, 2], error = new AggregateError(list, 'm', { cause: 'c' });
        print(Array.isArray(error.errors), error.errors === list, error.errors.join(), error.message, error.cause);
        print(error.name, error instanceof AggregateError, error instanceof Error, error.toString());
        var found = Object.getOwnPropertyDescriptor(error, 'errors');
        print(found.writable, found.enumerable, found.configurable);
        print(Object.getOwnPropertyNames(error).join(), AggregateError([]).errors.length);
        print(Object.getOwnPropertyNames(new AggregateError([])).join());
        try { new AggregateError(); } catch (thrown) { print(thrown instanceof TypeError); }";
    assert_eq!(
        printed(source),
        "true false 1,2 m c\nAggregateError true true AggregateError: m\ntrue false true\n\
         message,cause,errors,stack 0\nerrors,stack\ntrue\n"
    );
}

#[test]
fn parse_int_and_parse_float_take_the_longest_valid_prefix_and_radix_rules() {
    let source = "
        var wide = '1';
        for (var zeros = 0; zeros < 54; zeros++) wide += '0';
        print(parseInt('  42px'), parseInt('-0x1F'), parseInt('0x'), parseInt('11', 2), parseInt('z', 36));
        print(parseInt('8', 8), parseInt('10', 37), parseInt('10', 1), parseInt('10', 0), parseInt(''));
        print(parseInt('0b11'), parseInt('1e3'), 1 / parseInt('-0'), parseInt('0x1F', 16), parseInt('0x1F', 10));
        print(parseInt('123', 4294967306), parseInt('9007199254740993'), parseInt('+7'), parseInt('- 7'));
        print(parseInt(0.0000005), parseInt(null), parseInt('Infinity'), parseInt(15.99), parseInt('17', 8));
        print(parseInt('100000000000000000000000'), parseInt('ff', 16), parseInt('FF', 16), parseInt('\\u00A0\\uFEFF\\n12'));
        print(parseInt(wide + '1', 2) === 36028797018963968, parseInt(wide + '1', 2) === parseInt(wide + '0', 2));

        print(parseFloat('3.14abc'), parseFloat('.5'), parseFloat('5.'), parseFloat('1e3x'), parseFloat('1e'));
        print(parseFloat('-.5e-2'), parseFloat('Infinityx'), parseFloat('-Infinity'), parseFloat('infinity'));
        print(parseFloat('0x10'), parseFloat('  \\n 7'), parseFloat(''), parseFloat('e5'), 1 / parseFloat('-0'));
        print(parseFloat('1_0'), parseFloat('+1.5e+2'), parseFloat('.'), parseFloat('1.5.5'), parseFloat('1e-'));
        print(isNaN('x'), isNaN('1'), isNaN(undefined), isFinite('1'), isFinite(Infinity), isFinite(null));";
    assert_eq!(
        printed(source),
        "42 -31 NaN 3 35\nNaN NaN NaN 10 NaN\n0 1 -Infinity 31 0\n\
         123 9007199254740992 7 NaN\n5 NaN NaN 15 15\n1e+23 255 255 12\ntrue true\n\
         3.14 0.5 5 1000 1\n-0.005 Infinity -Infinity NaN\n0 7 NaN NaN -Infinity\n\
         1 150 NaN 1.5 1\ntrue false true true false true\n"
    );
}

#[test]
fn a_new_error_has_an_own_stack_with_one_line_per_frame() {
    let source = "function inner() { return new Error('here'); }
function outer() { return inner(); }
var error = outer();
var found = Object.getOwnPropertyDescriptor(error, 'stack');
print(typeof found.value, found.writable, found.enumerable, found.configurable);
print(error.stack);
var method = { run() { return RangeError('called'); } };
print(method.run().stack);
print((function () { try { null.property; } catch (thrown) { return thrown.stack; } })());
print((() => new Error().stack)());";
    assert_eq!(
        printed(source),
        "string true false true\n    at inner (test.js:1:27)\n    at outer (test.js:2:27)\n    \
         at <script> (test.js:3:13)\n\n    at run (test.js:7:31)\n    at <script> (test.js:8:7)\n\n    \
         at <anonymous> (test.js:9:28)\n    at <script> (test.js:9:7)\n\n    \
         at <anonymous> (test.js:10:14)\n    at <script> (test.js:10:7)\n\n"
    );
}

#[test]
fn the_prototype_of_object_prototype_cannot_be_changed() {
    let source = "
        try { Object.setPrototypeOf(Object.prototype, {}); } catch (error) { print(error instanceof TypeError); }
        print(Object.setPrototypeOf(Object.prototype, null) === Object.prototype, Object.isExtensible(Object.prototype));
        print(Object.getPrototypeOf(Object.prototype));";
    assert_eq!(printed(source), "true\ntrue true\nnull\n");
}

#[test]
fn the_functions_of_a_script_are_keys_of_the_global_object_before_its_vars() {
    let keys = printed(
        "var a = 1; function f() {} var b; function g() {}
         var names = Object.getOwnPropertyNames(globalThis), last = [];
         for (var i = names.length - 7; i < names.length; i++) last.push(names[i]);
         print(last.join())",
    );
    assert_eq!(keys, "f,g,a,b,names,last,i\n");
}

#[test]
fn an_array_converts_to_a_string_through_its_join() {
    let shown = printed(
        "print([1, 2] + '', [[1], [2, 3]] + 1, [7] * [6], [null, undefined, 1] + '');
         var a = [1, 2]; a.join = function () { return 'mine'; };
         print(a + '', String(a));
         a.join = 1;
         print(a + '', Array.prototype.toString.call({ join: function () { return 'object'; } }));
         print(Array.prototype.toString.length, Array.prototype.toString.name);",
    );
    assert_eq!(
        shown,
        "1,2 1,2,31 42 ,,1\nmine mine\n[object Array] object\n0 toString\n"
    );
}

#[test]
fn a_number_halfway_between_two_shortest_strings_takes_the_one_that_ends_even() {
    let shown = printed(
        "print(2097152 + 1 / 2048, 2097152 + 3 / 2048, 2097152 + 5 / 2048);
         print(-9007199254740992 / 4294967295, 0.1 + 0.2, 1 / 3, 5e-324);",
    );
    assert_eq!(
        shown,
        "2097152.0004882812 2097152.0014648438 2097152.0024414062\n\
         -2097152.0004882812 0.30000000000000004 0.3333333333333333 5e-324\n"
    );
}

#[test]
fn a_power_of_two_takes_the_fewest_digits_that_read_back_as_it() {
    // Below a power of two the next Number is half as far as above it, so the shortest
    // digits that read back may be nearer the one above: ECMA-262 takes them, as V8 does.
    let shown = printed("print(2 ** -24, -(2 ** -24), 2 ** -25, 2 ** -70);");
    assert_eq!(
        shown,
        "5.960464477539063e-8 -5.960464477539063e-8 2.9802322387695312e-8 8.470329472543003e-22\n"
    );
}

#[test]
fn apply_reads_the_length_of_an_array_like_once() {
    let source = "
        var reads = 0;
        var list = { get length() { reads++; return 2; }, 0: 'a', 1: 'b' };
        var count = function () { return arguments.length; }.apply(null, list);
        print(count, reads);";
    assert_eq!(printed(source), "2 1\n");
}

#[test]
fn the_function_that_throws_a_type_error_is_frozen_in_its_length_and_name() {
    let source = "
        var thrower = Object.getOwnPropertyDescriptor(Function.prototype, 'caller').get;
        var length = Object.getOwnPropertyDescriptor(thrower, 'length');
        var name = Object.getOwnPropertyDescriptor(thrower, 'name');
        print(Object.isExtensible(thrower), length.value, length.configurable,
            name.value === '', name.configurable);";
    assert_eq!(printed(source), "false 0 false true false\n");
}
