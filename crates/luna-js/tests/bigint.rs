//! BigInt values: one word while they fit it, limbs beyond; the operators with ECMA-262's
//! rules for mixing them with Numbers; `BigInt` and its prototype; compared with official
//! QuickJS where a result is the arithmetic's.

mod quickjs;

use luna_js::bigint::BigInt;
use luna_js::testing::Host;
use luna_js::testing::oracle::{difference, program, run};
use quickjs::quickjs;

/// Runs `source` and returns what it printed; fails on an exception.
fn printed(source: &str) -> String {
    let mut host = Host::new();
    if let Err(thrown) = host.run("test.js", source) {
        panic!("{}", host.describe(&thrown));
    }
    host.take_output()
}

/// What `source` prints on luna-js and on official QuickJS, when it differs.
fn compare(name: &str, source: &str) -> Option<String> {
    let program = program(source);
    let (luna, oracle) = (run(&program).unwrap(), quickjs(&program).unwrap());
    difference(name, &luna, &oracle)
}

/// The values at the edges of a word and of the limbs, both signs, and their neighbours.
const EDGES: &str = "var edges = [0n, 1n, -1n, 2n, -3n, 2n ** 31n, 2n ** 32n, -(2n ** 32n),
    2n ** 62n, 2n ** 63n - 1n, 2n ** 63n, 2n ** 63n + 1n, -(2n ** 63n), -(2n ** 63n) - 1n,
    -(2n ** 63n) + 1n, 2n ** 64n - 1n, 2n ** 64n, 2n ** 64n + 1n, -(2n ** 64n), -(2n ** 64n) + 1n,
    -(2n ** 64n) - 1n, 2n ** 127n, 2n ** 128n - 1n, 2n ** 128n, -(2n ** 128n), -(2n ** 128n) + 1n,
    2n ** 128n + 2n ** 64n, 0x123456789abcdef0123456789abcdef0123456789abcdefn,
    -0xfedcba9876543210fedcba9876543210fedcba98765432n, 10n ** 40n + 7n, 3n ** 100n];";

#[test]
fn small_bigints_stay_one_word_and_overflow_into_limbs_without_changing_results() {
    let mut host = Host::new();
    let source = "var small = 2n ** 63n - 1n, big = small + 1n, back = big - 1n,
        negative = -(2n ** 63n), below = negative - 1n, product = 4294967296n * 4294967296n,
        shifted = (1n << 200n) >> 130n, wrapped = BigInt.asIntN(64, 2n ** 64n + 5n);";
    host.run("test.js", source).unwrap();
    let mut cell = |name: &str| {
        let (global, key) = (host.rt.global(), host.rt.name(name));
        let value = host.rt.get(&global, key.atom(), &global.clone().into());
        BigInt::from_value(&value.unwrap()).expect("a BigInt")
    };
    for (name, small, limbs) in [
        ("small", true, 1),
        ("big", false, 2),
        ("back", true, 1),
        ("negative", true, 1),
        ("below", false, 2),
        ("product", false, 2),
        ("shifted", false, 2),
        ("wrapped", true, 1),
    ] {
        let value = cell(name);
        assert_eq!(
            (value.is_small(), value.limb_count()),
            (small, limbs),
            "{name}"
        );
    }
    assert_eq!(cell("back").as_i64(), Some(i64::MAX));
    assert_eq!(cell("negative").as_i64(), Some(i64::MIN));
    assert_eq!(cell("wrapped").as_i64(), Some(5));
    // Results are the same whichever form the operands take.
    assert_eq!(
        printed(
            "var a = 2n ** 63n - 1n, b = a + 1n;
             print(b, b - 1n === a, -b - 1n, (b * b) / b === b, b % 1000n, a + a, -a - a - 2n);
             print(typeof a, typeof b, a < b, b > a, a == b - 1n, String(b * b), (-b) >> 1n);"
        ),
        "9223372036854775808 true -9223372036854775809 true 808 18446744073709551614 -18446744073709551616\n\
         bigint bigint true true true 85070591730234615865843651857942052864 -4611686018427387904\n"
    );
}

#[test]
fn every_operator_on_bigints_matches_official_quickjs_at_limb_boundaries() {
    let source = format!(
        "{EDGES}
        var ops = [
            function (a, b) {{ return a + b; }}, function (a, b) {{ return a - b; }},
            function (a, b) {{ return a * b; }}, function (a, b) {{ return a / b; }},
            function (a, b) {{ return a % b; }}, function (a, b) {{ return a & b; }},
            function (a, b) {{ return a | b; }}, function (a, b) {{ return a ^ b; }},
            function (a, b) {{ return a << (b % 300n); }}, function (a, b) {{ return a >> (b % 300n); }},
            function (a, b) {{ return a ** (b < 0n ? -b % 9n : b % 9n); }},
            function (a, b) {{ return [a < b, a <= b, a > b, a >= b, a == b, a === b]; }},
        ];
        for (var i = 0; i < edges.length; i++) {{
            print(-edges[i], ~edges[i], edges[i] ** 3n, edges[i] >> 64n, edges[i] << 64n);
            for (var j = 0; j < edges.length; j++) {{
                var line = [];
                for (var k = 0; k < ops.length; k++) {{
                    try {{ line.push(ops[k](edges[i], edges[j])); }} catch (e) {{ line.push(e.name); }}
                }}
                print(line.join(' '));
            }}
        }}"
    );
    assert_eq!(compare("operators.js", &source), None);
}

#[test]
fn mixing_bigint_and_number_in_arithmetic_throws_a_type_error() {
    let source = "var line = [];
        var cases = [function () { return 1n + 1; }, function () { return 1 - 1n; },
            function () { return 2n * 0.5; }, function () { return 1n / 1; }, function () { return 1n % 1; },
            function () { return 2n ** 2; }, function () { return 1n & 1; }, function () { return 1 | 1n; },
            function () { return 1n ^ 1; }, function () { return 1n << 1; }, function () { return 1 >> 1n; },
            function () { return +1n; }, function () { return Math.abs(1n); }, function () { var x = 1n; x += 1; },
            function () { return 1n + undefined; }, function () { return 1n * null; }];
        for (var i = 0; i < cases.length; i++) {
            try { cases[i](); line.push('none'); } catch (e) { line.push(e.name); }
        }
        print(line.join(' '));
        // What does not mix: strings, comparisons and equality.
        print(1n + 'a', 'b' + 2n, 1n < 2, 2 > 1n, 1n == 1, 1n === 1, 0n == '', 1n == true, -0n, !0n, !!1n);";
    let ran = printed(source);
    let type_errors = ["TypeError"; 16].join(" ");
    assert_eq!(
        ran,
        format!("{type_errors}\n1a b2 true true true false true true 0 true true\n")
    );
}

#[test]
fn unsigned_right_shift_of_a_bigint_throws_a_type_error() {
    let source = "var line = [];
        var cases = [function () { return 8n >>> 1n; }, function () { return -8n >>> 0n; },
            function () { var x = 8n; x >>>= 1n; return x; }, function () { return 8n >>> 1; }];
        for (var i = 0; i < cases.length; i++) {
            try { line.push(cases[i]()); } catch (e) { line.push(e.name); }
        }
        print(line.join(' '), 8n >> 1n, -8n >> 1n, -9n >> 1n, 1n << -1n, -1n >> 1000n);";
    assert_eq!(
        printed(source),
        "TypeError TypeError TypeError TypeError 4 -4 -5 0 -1\n"
    );
}

#[test]
fn division_by_zero_throws_a_range_error() {
    let source = "var line = [];
        var cases = [function () { return 1n / 0n; }, function () { return 1n % 0n; },
            function () { return 0n / 0n; }, function () { return (2n ** 64n) % 0n; },
            function () { var x = 5n; x /= 0n; }, function () { return 2n ** -1n; },
            function () { return 2n ** (2n ** 64n); }, function () { return 1n << (2n ** 64n); },
            function () { return BigInt(1.5); }, function () { return BigInt(NaN); },
            function () { return BigInt(Infinity); }];
        for (var i = 0; i < cases.length; i++) {
            try { line.push(cases[i]()); } catch (e) { line.push(e.name); }
        }
        print(line.join(' '), 7n / 2n, -7n / 2n, 7n % -2n, -7n % 2n, 0n ** 0n, (-2n) ** 3n, 1n ** (2n ** 64n));";
    assert_eq!(
        printed(source),
        "RangeError RangeError RangeError RangeError RangeError RangeError RangeError RangeError \
         RangeError RangeError RangeError 3 -3 1 -1 1 -8 1\n"
    );
}

#[test]
fn bigint_compares_with_numbers_exactly_including_huge_and_fractional_ones() {
    let source = "print(2n ** 64n > 2 ** 64, 2n ** 64n == 2 ** 64, 2n ** 64n + 1n > 2 ** 64, 2n ** 64n - 1n < 2 ** 64);
        print(1n < 1.5, 2n > 1.5, -1n > -1.5, -2n < -1.5, 1n == 1.5, 1n <= 1, 1n >= 1);
        print(1n < NaN, 1n > NaN, 1n == NaN, 1n <= NaN, 1n >= NaN, 1n < Infinity, -(10n ** 400n) > -Infinity);
        print(10n ** 400n < Infinity, 10n ** 400n > 1.7976931348623157e308, 2n ** 1024n > 1.7976931348623157e308);
        print(9007199254740993n == 9007199254740992, 9007199254740993n > 9007199254740992, 0n == -0, 0n < 5e-324);
        print(1n < '2', '10' > 9n, 1n == '1', 1n == '1.0', 1n < 'x', 1n >= 'x', 2n ** 70n == '1180591620717411303424');";
    assert_eq!(
        printed(source),
        "false true true true\n\
         true true true true false true true\n\
         false false false false false true true\n\
         true true true\n\
         false true true true\n\
         true true true false false false true\n"
    );
}

#[test]
fn as_int_n_and_as_uint_n_wrap_at_every_width() {
    let source = "var widths = [0, 1, 63, 64, 65, 2 ** 53 - 1], values = [0n, 1n, -1n, 5n, -5n, 2n ** 63n, 2n ** 64n - 1n, -(2n ** 64n)];
        for (var w = 0; w < widths.length; w++) {
            var line = [];
            for (var v = 0; v < values.length; v++) {
                try { line.push(BigInt.asIntN(widths[w], values[v])); } catch (e) { line.push(e.name); }
                try { line.push(BigInt.asUintN(widths[w], values[v])); } catch (e) { line.push(e.name); }
            }
            print(widths[w], line.join(' '));
        }
        var errors = [];
        var cases = [function () { BigInt.asIntN(-1, 1n); }, function () { BigInt.asUintN(2 ** 53, 1n); },
            function () { BigInt.asIntN(1, 1); }, function () { BigInt.asUintN(1, '1.5'); }];
        for (var i = 0; i < cases.length; i++) try { cases[i](); } catch (e) { errors.push(e.name); }
        print(errors.join(' '), BigInt.asUintN('3', '15'), BigInt.asIntN(3.9, true), BigInt.asIntN(2, 3n));";
    let out = printed(source);
    let expected = "0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0\n\
        1 0 0 -1 1 -1 1 -1 1 -1 1 0 0 -1 1 0 0\n\
        63 0 0 1 1 -1 9223372036854775807 5 5 -5 9223372036854775803 0 0 -1 9223372036854775807 0 0\n\
        64 0 0 1 1 -1 18446744073709551615 5 5 -5 18446744073709551611 -9223372036854775808 9223372036854775808 -1 18446744073709551615 0 0\n\
        65 0 0 1 1 -1 36893488147419103231 5 5 -5 36893488147419103227 9223372036854775808 9223372036854775808 18446744073709551615 18446744073709551615 -18446744073709551616 18446744073709551616\n\
        9007199254740991 0 0 1 1 -1 RangeError 5 5 -5 RangeError 9223372036854775808 9223372036854775808 18446744073709551615 18446744073709551615 -18446744073709551616 RangeError\n\
        RangeError RangeError TypeError SyntaxError 7 1 -1\n";
    assert_eq!(out, expected);
}

#[test]
fn bigint_to_string_matches_official_quickjs_in_every_radix() {
    let source = format!(
        "{EDGES}
        edges.push(-(7n ** 300n), 36n ** 200n - 1n, 2n ** 4000n + 12345n);
        for (var radix = 2; radix <= 36; radix++) {{
            var line = [];
            for (var i = 0; i < edges.length; i++) line.push(edges[i].toString(radix));
            print(radix, line.join(' '));
        }}
        print(String(-(2n ** 64n)), (255n).toString(), (255n).toString(undefined), BigInt.prototype.toString.call(Object(-17n), 16));
        print(Object(5n).valueOf(), typeof Object(5n), Object(5n) + 1n);
        var refused = [];
        var cases = [function () {{ (1n).toString(1); }}, function () {{ (1n).toString(37); }},
            function () {{ BigInt.prototype.toString.call(1); }}, function () {{ BigInt.prototype.valueOf.call('1'); }},
            function () {{ new BigInt(1); }}];
        for (var i = 0; i < cases.length; i++) try {{ cases[i](); }} catch (e) {{ refused.push(e.name); }}
        print(refused.join(' '));"
    );
    assert_eq!(compare("radix.js", &source), None);
    // With the feature `intl`, toLocaleString groups the digits as the default locale does.
    let local = match cfg!(feature = "intl") {
        true => "18,446,744,073,709,551,616",
        false => "18446744073709551616",
    };
    assert_eq!(
        printed(
            "print((2n ** 64n).toString(16), (-255n).toString(2), (35n).toString(36), BigInt.prototype[Symbol.toStringTag], (2n ** 64n).toLocaleString());"
        ),
        format!("10000000000000000 -11111111 z BigInt {local}\n")
    );
}

#[test]
fn bigint_literals_and_string_conversion_read_every_prefix() {
    let source = "print(0x1Fn, 0o17n, 0b101n, 1_000n, 0xF_Fn, 0n, 123456789012345678901234567890n);
        print(BigInt(''), BigInt('  \\n'), BigInt(' 0x1f '), BigInt('0o17'), BigInt('0B11'), BigInt('-42'), BigInt('+7'), BigInt('  12  '));
        print(BigInt(true), BigInt(false), BigInt(42), BigInt(-0), BigInt(2 ** 64), BigInt(Number.MAX_VALUE) > 0n, BigInt({ valueOf: function () { return 3n; } }));
        var refused = [];
        var texts = ['1.5', '1n', '1_000', '-0x1', '0x', 'abc', '1e3', 'Infinity', '- 1', '0b2', '1 2'];
        for (var i = 0; i < texts.length; i++) try { BigInt(texts[i]); refused.push('none'); } catch (e) { refused.push(e.name); }
        print(refused.join(' '));
        var others = [undefined, null, Symbol()], kinds = [];
        for (var i = 0; i < others.length; i++) try { BigInt(others[i]); } catch (e) { kinds.push(e.name); }
        print(kinds.join(' '), BigInt('08'), 1n == '0x1', 15n == ' 0xf ', 1n == '1n');
        var o = {}; o[10n] = 'ten'; o[-1n] = 'minus'; print(o['10'], o['-1'], Object.keys(o).join());";
    assert_eq!(
        printed(source),
        "31 15 5 1000 255 0 123456789012345678901234567890\n\
         0 0 31 15 3 -42 7 12\n\
         1 0 42 0 18446744073709551616 true 3\n\
         SyntaxError SyntaxError SyntaxError SyntaxError SyntaxError SyntaxError SyntaxError SyntaxError SyntaxError SyntaxError SyntaxError\n\
         TypeError TypeError TypeError 8 true true false\n\
         ten minus 10,-1\n"
    );
}
