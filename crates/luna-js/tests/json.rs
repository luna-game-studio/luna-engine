//! `JSON.parse` and `JSON.stringify`: every value form, the reviver, `toJSON`, replacers,
//! cycles, BigInts, numbers and the indentation. The expected output of each test is what
//! Node 24 prints for its program.

/// Runs `source` and returns what it printed; fails on an exception.
fn printed(source: &str) -> String {
    let mut host = luna_js::testing::Host::new();
    if let Err(thrown) = host.run("test.js", source) {
        panic!("{}", host.describe(&thrown));
    }
    host.take_output()
}

#[test]
fn parse_reads_every_value_form_and_throws_syntax_error_at_the_first_bad_character() {
    let source = r#"
        function show(v) {
            if (typeof v !== 'object' || v === null) return typeof v === 'string' ? '"' + vis(v) + '"' : String(v);
            var keys = Object.keys(v), parts = [];
            for (var i = 0; i < keys.length; i++) parts.push(Array.isArray(v) ? show(v[keys[i]]) : keys[i] + ':' + show(v[keys[i]]));
            return Array.isArray(v) ? '[' + parts.join(',') + ']' : '{' + parts.join(',') + '}';
        }
        function vis(s) { var out = ''; for (var i = 0; i < s.length; i++) { var c = s.charCodeAt(i); out += c < 0x20 || c > 0x7e ? '<' + c.toString(16) + '>' : s[i]; } return out; }
        var texts = [' null ', 'true', 'false', '0', '-0', '1.5e3', '-12.25E-2', '123456789012345678901234567890', '"a\\"\\\\\\/\\b\\f\\n\\r\\t\\u00e9\\u20AC\\ud800"', '[]', '{}', ' [ 1 , [ 2 , { "a" : [ ] } ] ] ', '{"a":1,"b":{"c":[true,null]}}', '\t\r\n 7 \n', '"€ÿ"'];
        for (var i = 0; i < texts.length; i++) { var v = JSON.parse(texts[i]); print(i, typeof v, show(v), 1 / v === -Infinity); }
        var bad = ['', ' ', '01', '1.', '.5', '+1', '-', '1e', '1e+', 'tru', 'nul', 'undefined', 'NaN', 'Infinity', "'a'", '"a', '"\\x41"', '"\\u12G4"', '"\u0001"', '"\t"', '[1,]', '[,1]', '{"a":1,}', '{a:1}', '{"a" 1}', '{"a":}', '[1 2]', '1 2', '\u00a0 1', '\u2028 1', '\ufeff1', '0x10', '"\\u{41}"', '[', '{', '{"a"', '[1', '/* */1', '1//'];
        var r = []; for (var j = 0; j < bad.length; j++) { try { JSON.parse(bad[j]); r.push('ok'); } catch (e) { r.push(e.constructor === SyntaxError ? 'S' : e.constructor.name); } } print(r.join(''));
        print(JSON.parse(1), JSON.parse(null), JSON.parse(true), JSON.parse({ toString: function () { return '[5]'; } })[0], JSON.parse('"\ud800"').charCodeAt(0));
        print(JSON.parse.length, JSON.parse.name, Object.prototype.toString.call(JSON), JSON[Symbol.toStringTag]);
    "#;
    let expected = r#"0 object null false
1 boolean true false
2 boolean false false
3 number 0 false
4 number 0 true
5 number 1500 false
6 number -0.1225 false
7 number 1.2345678901234568e+29 false
8 string "a"\/<8><c><a><d><9><e9><20ac><d800>" false
9 object [] false
10 object {} false
11 object [1,[2,{a:[]}]] false
12 object {a:1,b:{c:[true,null]}} false
13 number 7 false
14 string "<20ac><ff>" false
SSSSSSSSSSSSSSSSSSSSSSSSSSSSSSSSSSSSSSS
1 null true 5 55296
2 parse [object JSON] JSON
"#;
    assert_eq!(printed(source), expected);
}

#[test]
fn parse_keeps_duplicate_keys_last_wins_and_defines_proto_as_an_own_property() {
    let source = r#"
        var o = JSON.parse('{"a":1,"b":2,"a":3,"__proto__":{"x":1},"0":4,"10":5,"1":6}');
        print(Object.keys(o).join(), o.a, Object.getPrototypeOf(o) === Object.prototype, o.__proto__.x, o.hasOwnProperty('__proto__'), o.x);
        var d = Object.getOwnPropertyDescriptor(o, 'a'); print(d.value, d.writable, d.enumerable, d.configurable);
        var a = JSON.parse('[1,2,3]'); print(Array.isArray(a), a.length, Object.getPrototypeOf(a) === Array.prototype);
        Object.defineProperty(Object.prototype, 'q', { set: function () { throw new Error('setter'); }, configurable: true });
        print(JSON.parse('{"q":1}').q); delete Object.prototype.q;
        print(Object.keys(JSON.parse('{"b":1,"a":2,"b":3}')).join());
    "#;
    let expected = r#"0,1,10,a,b,__proto__ 3 true 1 true undefined
3 true true true
true 3 true
1
b,a
"#;
    assert_eq!(printed(source), expected);
}

#[test]
fn the_reviver_runs_depth_first_and_deletes_a_property_it_returns_undefined_for() {
    let source = r#"
        var log = [];
        var r = JSON.parse('{"a":[1,{"b":2}],"c":3,"d":4}', function (k, v) { log.push(typeof this + ':' + k + '=' + (typeof v === 'object' ? (Array.isArray(v) ? 'arr' : 'obj') : v)); return k === 'c' ? undefined : (typeof v === 'number' ? v * 10 : v); });
        print(log.join(' '));
        print(Object.keys(r).join(), r.a[0], r.a[1].b, r.d, 'c' in r);
        var arr = JSON.parse('[1,2,3]', function (k, v) { return k === '1' ? undefined : v; }); print(arr.length, 1 in arr, arr[2]);
        print(JSON.parse('5', function (k, v) { return [k, v, this[''] === v]; }).join());
        var calls = 0; JSON.parse('{"a":{"b":1},"c":2}', function (k, v) { if (k === 'a') { this.c = 'changed'; } calls++; return v; });
        print(calls);
        print(JSON.parse('{"a":1}', function (k, v) { if (k === '') { return v; } this.extra = 9; return v; }).extra);
        var n = JSON.parse('[[1]]', function (k, v) { if (k === '0' && Array.isArray(v) && v.length === 1 && Array.isArray(v[0])) { v[0] = 7; } return v; }); print(JSON.stringify(n));
        print(JSON.parse('1', null), JSON.parse('2', 3));
        try { JSON.parse('[1]', function () { throw new RangeError('r'); }); } catch (e) { print(e.constructor.name); }
    "#;
    let expected = r#"object:0=1 object:b=2 object:1=obj object:a=arr object:c=3 object:d=4 object:=obj
a,d 10 20 40 false
3 false 3
,5,true
4
9
[[1]]
1 2
RangeError
"#;
    assert_eq!(printed(source), expected);
}

#[test]
fn stringify_escapes_lone_surrogates() {
    let source = r#"
        function vis(s) { var out = ''; for (var i = 0; i < s.length; i++) { var c = s.charCodeAt(i); out += c < 0x20 || c > 0x7e ? '<' + c.toString(16) + '>' : s[i]; } return out; }
        print(JSON.stringify('\ud800'), JSON.stringify('\udc00a'), vis(JSON.stringify('😀')), vis(JSON.stringify('a\udbff\udfff\udfff')), JSON.stringify('\ude00\ud83d'));
        print(vis(JSON.stringify('\u0000\u0001\u001f \u007fé\u2028\u2029\ufeff"\\/\b\f\n\r\t')));
        print(JSON.stringify({ '\ud800': '\udfff' }), vis(JSON.stringify(['𐀀'])), vis(JSON.stringify('\ud800𐀀\udc00')));
    "#;
    let expected = r#""\ud800" "\udc00a" "<d83d><de00>" "a<dbff><dfff>\udfff" "\ude00\ud83d"
"\u0000\u0001\u001f <7f><e9><2028><2029><feff>\"\\/\b\f\n\r\t"
{"\ud800":"\udfff"} ["<d800><dc00>"] "\ud800<d800><dc00>\udc00"
"#;
    assert_eq!(printed(source), expected);
}

#[test]
fn stringify_calls_to_json_and_the_replacer_function_in_ecma_262_s_order() {
    let source = r#"
        var log = [];
        function rec(name) { return function (k, v) { log.push(name + '(' + k + ')'); return v; }; }
        var obj = { a: { toJSON: function (k) { log.push('toJSON(' + k + ')'); return { b: 1 }; } }, c: [2, { toJSON: rec('inner') }], d: undefined, e: function () {}, f: Symbol('s') };
        var out = JSON.stringify(obj, function (k, v) { log.push('replacer(' + k + ':' + (typeof v) + ')'); return v; });
        print(out);
        print(log.join(' '));
        print(JSON.stringify({ a: 1, b: [1, 2] }, function (k, v) { return typeof v === 'number' ? v + 1 : v; }));
        print(JSON.stringify(5, function (k, v) { return k === "" ? [k, this[k], typeof this] : v; }));
        print(JSON.stringify({ toJSON: function () { return undefined; } }), JSON.stringify([function () {}, undefined, Symbol()]), JSON.stringify(undefined), JSON.stringify(function () {}));
        print(JSON.stringify([new Number(3), new String('s'), new Boolean(false), Object(4n) instanceof BigInt]));
        var getterLog = []; JSON.stringify({ get x() { getterLog.push('x'); return 1; }, y: 2 }, function (k, v) { getterLog.push('r' + k); return v; }); print(getterLog.join());
        print(JSON.stringify({ a: 1 }, function (k, v) { return k === '' ? [1, 2] : v; }));
        print(JSON.stringify(Object.create({ inherited: 1 }, { own: { value: 2, enumerable: true }, hidden: { value: 3 } })));
    "#;
    let expected = r#"{"a":{"b":1},"c":[2,null]}
replacer(:object) toJSON(a) replacer(a:object) replacer(b:number) replacer(c:object) replacer(0:number) inner(1) replacer(1:undefined) replacer(d:undefined) replacer(e:function) replacer(f:symbol)
{"a":2,"b":[2,3]}
["",5,"object"]
undefined [null,null,null] undefined undefined
[3,"s",false,true]
r,x,rx,ry
[1,2]
{"own":2}
"#;
    assert_eq!(printed(source), expected);
}

#[test]
fn stringify_with_a_replacer_array_keeps_its_order_and_drops_duplicates() {
    let source = r#"
        var obj = { a: 1, b: 2, c: { a: 3, b: 4, d: 5 }, 1: 'one', d: [{ a: 6, z: 7 }] };
        print(JSON.stringify(obj, ['b', 'a', 'c', 'b', 1, 'd', new String('a'), new Number(1), {}, true, null]));
        print(JSON.stringify(obj, ['zz']), JSON.stringify([1, { a: 2 }], ['a']), JSON.stringify(obj, []));
        var arrLike = ['a']; arrLike[2] = 'b'; print(JSON.stringify({ a: 1, b: 2, undefined: 3 }, arrLike));
        print(JSON.stringify({ 1: 'x', '1.0': 'y' }, [1.0, 1.5]));
    "#;
    let expected = r#"{"b":2,"a":1,"c":{"b":4,"a":3,"d":5},"1":"one","d":[{"a":6}]}
{} [1,{"a":2}] {}
{"a":1,"b":2}
{"1":"x"}
"#;
    assert_eq!(printed(source), expected);
}

#[test]
fn stringify_of_a_cycle_throws_type_error() {
    let source = r#"
        var a = []; a.push(a);
        try { JSON.stringify(a); } catch (e) { print(e.constructor.name); }
        var o = { p: {} }; o.p.q = o;
        try { JSON.stringify(o); } catch (e) { print(e.constructor.name); }
        var shared = { x: 1 }; print(JSON.stringify({ a: shared, b: shared, c: [shared, shared] }));
        var t = { toJSON: function () { return t; } }; try { print(JSON.stringify(t)); } catch (e) { print(e.constructor.name); }
        var u = { a: { toJSON: function () { return u; } } }; try { JSON.stringify(u); } catch (e) { print(e.constructor.name); }
    "#;
    let expected = r#"TypeError
TypeError
{"a":{"x":1},"b":{"x":1},"c":[{"x":1},{"x":1}]}
{}
TypeError
"#;
    assert_eq!(printed(source), expected);
}

#[test]
fn stringify_of_a_bigint_throws_type_error_unless_to_json_handles_it() {
    let source = r#"
        try { JSON.stringify(1n); } catch (e) { print(e.constructor.name); }
        try { JSON.stringify({ a: [2n] }); } catch (e) { print(e.constructor.name); }
        try { JSON.stringify(Object(3n)); } catch (e) { print(e.constructor.name); }
        BigInt.prototype.toJSON = function () { return this.toString() + 'n'; };
        print(JSON.stringify({ a: 1n, b: [2n ** 70n] }), JSON.stringify(5n));
        delete BigInt.prototype.toJSON;
        print(JSON.stringify(1n, function (k, v) { return typeof v === 'bigint' ? 'big' : v; }));
    "#;
    let expected = r#"TypeError
TypeError
TypeError
{"a":"1n","b":["1180591620717411303424n"]} "5n"
"big"
"#;
    assert_eq!(printed(source), expected);
}

#[test]
fn stringify_prints_numbers_with_number_to_string() {
    let source = r#"
        print(JSON.stringify([1e21, 1e-7, -0, 0, NaN, Infinity, -Infinity, 0.1, 123456789012345680000, 5e-324, 2 ** 53, -1.5, 1 / 3]));
        print(JSON.stringify(-0), JSON.stringify(NaN), JSON.stringify({ n: new Number(-0) }), JSON.stringify(Object(NaN)));
        var n = new Number(5); n.valueOf = function () { return 7; }; n.toString = function () { return '9'; }; print(JSON.stringify([n]));
        var s = new String('s'); s.toString = function () { return 'T'; }; s.valueOf = function () { return 'V'; }; print(JSON.stringify([s]));
    "#;
    let expected = r#"[1e+21,1e-7,0,0,null,null,null,0.1,123456789012345680000,5e-324,9007199254740992,-1.5,0.3333333333333333]
0 null {"n":0} null
[7]
["T"]
"#;
    assert_eq!(printed(source), expected);
}

#[test]
fn gap_is_clamped_to_ten_characters() {
    let source = r#"
        var v = { a: [1, { b: 2 }, []], c: {}, d: 'x' };
        print(JSON.stringify(v, null, 2));
        print(JSON.stringify(v, null, 20) === JSON.stringify(v, null, 10), JSON.stringify(v, null, 100).indexOf('"a"'));
        var dashed = JSON.stringify(v, null, '--------------x'); print(dashed.slice(2, dashed.indexOf('\n', 2)));
        print(JSON.stringify([1], null, 0), JSON.stringify([1], null, -5), JSON.stringify([1], null, 1.9), JSON.stringify([1], null, ''), JSON.stringify([1], null, true));
        print(JSON.stringify([1, [2]], null, new Number(3)), JSON.stringify([1], null, new String('ab')), JSON.stringify([1], null, '\t'));
        print(JSON.stringify({}, null, 2), JSON.stringify([], null, 2), JSON.stringify({ a: [] }, null, 2));
        print(JSON.stringify([1], null, Infinity).length, JSON.stringify([1], null, '€').length);
    "#;
    let expected = r#"{
  "a": [
    1,
    {
      "b": 2
    },
    []
  ],
  "c": {},
  "d": "x"
}
true 12
----------"a": [
[1] [1] [
 1
] [1] [1]
[
   1,
   [
      2
   ]
] [
ab1
] [
	1
]
{} [] {
  "a": []
}
15 6
"#;
    assert_eq!(printed(source), expected);
}

#[test]
fn nesting_deeper_than_the_rust_stack_holds_parses_revives_and_prints() {
    let source = r#"
        var depth = 200000, text = '['.repeat(depth) + ']'.repeat(depth);
        var value = JSON.parse(text), count = 0;
        print(JSON.stringify(value) === text);
        JSON.parse(text, function (k, v) { count++; return v; });
        var objects = '{"a":'.repeat(depth) + '1' + '}'.repeat(depth);
        print(count, JSON.stringify(JSON.parse(objects)) === objects);
    "#;
    assert_eq!(printed(source), "true\n200000 true\n");
}
