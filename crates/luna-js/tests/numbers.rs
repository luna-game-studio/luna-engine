//! `Number` and `Math`: Number-to-string against official QuickJS in every radix, `Math`'s
//! functions against `libm` with ECMA-262's special cases, and the receivers they take.

mod quickjs;

use luna_js::testing::Host;
use luna_js::testing::oracle::program;
use quickjs::quickjs;

/// Runs `source` and returns what it printed; fails on an exception.
fn printed(source: &str) -> String {
    let mut host = Host::new();
    if let Err(thrown) = host.run("test.js", source) {
        panic!("{}", host.describe(&thrown));
    }
    host.take_output()
}

/// The Number each of `expressions` evaluates to.
fn numbers(expressions: &[String]) -> Vec<f64> {
    let mut host = Host::new();
    let source = format!("var results = [{}];", expressions.join(", "));
    if let Err(thrown) = host.run("test.js", &source) {
        panic!("{}", host.describe(&thrown));
    }
    let (global, key) = (host.rt.global(), host.rt.name("results"));
    let results = host
        .rt
        .get(&global, key.atom(), &global.clone().into())
        .unwrap();
    let results = results.to_ref().unwrap();
    (0..expressions.len())
        .map(|index| {
            let key = host.rt.name(&index.to_string());
            let value = host.rt.get(&results, key.atom(), &results.clone().into());
            value.unwrap().as_number().unwrap()
        })
        .collect()
}

/// The text a JavaScript source reads back as exactly `x`.
fn literal(x: f64) -> String {
    match x {
        _ if x.is_nan() => "NaN".into(),
        f64::INFINITY => "Infinity".into(),
        f64::NEG_INFINITY => "-Infinity".into(),
        _ if x == 0.0 && x.is_sign_negative() => "-0".into(),
        _ => format!("{x:e}"),
    }
}

/// SplitMix64.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
}

/// The `index`th Number of the comparison: any bits, integers, short decimals, powers of
/// two and their neighbours, and the subnormals.
fn sample(rng: &mut Rng, index: usize) -> f64 {
    let bits = rng.next();
    let x = match index % 6 {
        0 => f64::from_bits(bits),
        1 => (bits >> 11) as f64 / (1u64 << (bits % 53)) as f64,
        2 => (bits % 100_000) as f64 / 10f64.powi((bits >> 32) as i32 % 12),
        3 => f64::from_bits(((bits % 2046 + 1) << 52) ^ (bits >> 63 << 63)),
        4 => f64::from_bits((((bits % 2046 + 1) << 52) | 1) ^ (bits >> 63 << 63)),
        _ => f64::from_bits(bits >> 12),
    };
    if x.is_nan() { 0.5 } else { x }
}

#[test]
fn number_to_string_matches_official_quickjs_on_600000_numbers() {
    let mut rng = Rng(474);
    let mut differences = Vec::new();
    // 30 programs of 20,000 Numbers, each in radix 10 and in one of the others.
    for chunk in 0..30 {
        let xs: Vec<f64> = (0..20_000).map(|index| sample(&mut rng, index)).collect();
        let list: Vec<String> = xs.iter().map(|x| literal(*x)).collect();
        let source = format!(
            "var xs = [{}];\nfor (var i = 0; i < xs.length; i++) print(xs[i].toString(), xs[i].toString(2 + (i + {chunk}) % 35));",
            list.join(",")
        );
        let program = program(&source);
        let (luna, oracle) = (
            luna_js::testing::oracle::run(&program).unwrap(),
            quickjs(&program).unwrap(),
        );
        assert_eq!(luna.ended, oracle.ended, "chunk {chunk}");
        let lines = luna.printed.lines().zip(oracle.printed.lines());
        for (index, (ours, theirs)) in lines.enumerate() {
            if ours == theirs {
                continue;
            }
            // The one departure: radix 10, where official QuickJS writes a digit more
            // than the fewest that read back.
            let radix = 2 + (index + chunk) % 35;
            let x = xs[index];
            let fewer = |ours: &str, theirs: &str| {
                ours.len() < theirs.len()
                    && ours.parse::<f64>() == Ok(x)
                    && theirs.parse::<f64>() == Ok(x)
            };
            let (our_ten, our_radix) = ours.split_once(' ').unwrap();
            let (their_ten, their_radix) = theirs.split_once(' ').unwrap();
            let ten = our_ten == their_ten || fewer(our_ten, their_ten);
            let other = our_radix == their_radix || (radix == 10 && fewer(our_radix, their_radix));
            if !ten || !other {
                differences.push(format!("{x:e}: {ours} | {theirs}"));
            }
        }
        assert_eq!(luna.printed.lines().count(), 20_000);
    }
    assert!(
        differences.is_empty(),
        "{} differ:\n{}",
        differences.len(),
        differences[..differences.len().min(20)].join("\n")
    );
}

#[test]
fn math_gives_the_bits_of_libm_with_ecma_262_special_cases() {
    let inputs = [
        0.0,
        -0.0,
        0.5,
        -0.5,
        1.0,
        -1.0,
        2.0,
        3.7,
        -3.7,
        1e-300,
        1e300,
        709.0,
        710.0,
        -745.0,
        std::f64::consts::PI,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NAN,
        5e-324,
    ];
    type Unary = (&'static str, fn(f64) -> f64);
    let unary: [Unary; 19] = [
        ("acos", libm::acos),
        ("acosh", libm::acosh),
        ("asin", libm::asin),
        ("asinh", libm::asinh),
        ("atan", libm::atan),
        ("atanh", libm::atanh),
        ("cbrt", libm::cbrt),
        ("cos", libm::cos),
        ("cosh", libm::cosh),
        ("exp", libm::exp),
        ("expm1", libm::expm1),
        ("log", libm::log),
        ("log1p", libm::log1p),
        ("log10", libm::log10),
        ("log2", libm::log2),
        ("sin", libm::sin),
        ("sinh", libm::sinh),
        ("tan", libm::tan),
        ("tanh", libm::tanh),
    ];
    let same = |a: f64, b: f64| a.to_bits() == b.to_bits() || (a.is_nan() && b.is_nan());
    for (name, f) in unary {
        let expressions: Vec<String> = inputs
            .iter()
            .map(|x| format!("Math.{name}({})", literal(*x)))
            .collect();
        for (x, got) in inputs.iter().zip(numbers(&expressions)) {
            assert!(same(got, f(*x)), "Math.{name}({x:e}) is {got:e}");
        }
    }
    let pairs: Vec<(f64, f64)> = inputs
        .iter()
        .flat_map(|x| inputs.iter().map(move |y| (*x, *y)))
        .collect();
    let binary = |name: &str| -> Vec<String> {
        let call = |(x, y): &(f64, f64)| format!("Math.{name}({}, {})", literal(*x), literal(*y));
        pairs.iter().map(call).collect()
    };
    for ((x, y), got) in pairs.iter().zip(numbers(&binary("atan2"))) {
        assert!(same(got, libm::atan2(*x, *y)), "Math.atan2({x:e}, {y:e})");
    }
    for ((x, y), got) in pairs.iter().zip(numbers(&binary("pow"))) {
        // ECMA-262 where C differs: a NaN exponent, and ±1 to ±∞, are NaN.
        let expected = if y.is_nan() || (y.is_infinite() && x.abs() == 1.0) {
            f64::NAN
        } else {
            libm::pow(*x, *y)
        };
        assert!(same(got, expected), "Math.pow({x:e}, {y:e}) is {got:e}");
    }
    let special = [
        ("Math.pow(NaN, 0)", 1.0),
        ("Math.pow(1, Infinity)", f64::NAN),
        ("Math.pow(-1, -Infinity)", f64::NAN),
        ("1 ** NaN", f64::NAN),
        ("Math.hypot()", 0.0),
        ("Math.hypot(-3)", 3.0),
        ("Math.hypot(3, 4)", 5.0),
        ("Math.hypot(1, 2, 2)", 3.0),
        ("Math.hypot(Infinity, NaN)", f64::INFINITY),
        ("Math.hypot(NaN, -Infinity)", f64::INFINITY),
        ("Math.hypot(NaN, 1, Infinity)", f64::INFINITY),
        ("Math.hypot(Infinity, -0)", f64::INFINITY),
        ("Math.hypot(NaN, 1)", f64::NAN),
        ("Math.hypot(-0, -0)", 0.0),
        ("Math.sqrt(-0)", -0.0),
        ("Math.sqrt(-1)", f64::NAN),
        ("Math.round(-2.5)", -2.0),
        ("Math.round(2.5)", 3.0),
        ("Math.round(-0.4)", -0.0),
        ("Math.round(0.49999999999999994)", 0.0),
        ("Math.max()", f64::NEG_INFINITY),
        ("Math.min()", f64::INFINITY),
        ("Math.max(-0, 0)", 0.0),
        ("Math.min(0, -0)", -0.0),
        ("Math.max(1, NaN, 3)", f64::NAN),
        ("Math.sign(-0)", -0.0),
        ("Math.sign(-7)", -1.0),
        ("Math.trunc(-0.5)", -0.0),
        ("Math.ceil(-0.5)", -0.0),
        ("Math.floor(-0)", -0.0),
        ("Math.abs(-Infinity)", f64::INFINITY),
        ("Math.clz32(0)", 32.0),
        ("Math.clz32(-1)", 0.0),
        ("Math.clz32(0.5)", 32.0),
        ("Math.clz32(2 ** 32 + 1)", 31.0),
        ("Math.imul(0xffffffff, 5)", -5.0),
        ("Math.imul(2 ** 31, 2)", 0.0),
        ("Math.atanh(1)", f64::INFINITY),
        ("Math.log(-0)", f64::NEG_INFINITY),
        ("Math.exp(-Infinity)", 0.0),
    ];
    let expressions: Vec<String> = special.iter().map(|(e, _)| e.to_string()).collect();
    for ((expression, expected), got) in special.iter().zip(numbers(&expressions)) {
        assert!(same(got, *expected), "{expression} is {got:e}");
    }
    let random = numbers(&["Math.random()".into(), "Math.random()".into()]);
    assert!(random.iter().all(|r| (0.0..1.0).contains(r)) && random[0] != random[1]);
}

#[test]
fn math_hypot_is_built_once_in_luna_js_num_and_never_inlined() {
    // Compiled code and the interpreter call the one function, built in `luna-js-num`.
    let same: fn(f64, f64) -> f64 = luna_script_rt::hypot;
    assert_eq!(
        same as usize,
        luna_js_num::hypot as fn(f64, f64) -> f64 as usize
    );
    // The case its copies once got wrong: −0 as the second argument in every call.
    for x in [f64::INFINITY, f64::NEG_INFINITY, 3.0, -0.0, f64::NAN] {
        let got = numbers(&[format!("Math.hypot({}, -0)", literal(x))])[0];
        let expected = luna_js_num::hypot(x, -0.0);
        assert!(got.to_bits() == expected.to_bits() || (got.is_nan() && expected.is_nan()));
        assert!(
            got.is_nan() || got == x.abs(),
            "Math.hypot({x:e}, -0) is {got:e}"
        );
    }
}

#[test]
fn math_f16round_and_fround_round_ties_to_even() {
    let cases: [(&str, f64); 16] = [
        ("Math.f16round(1 + 2 ** -11)", 1.0),
        ("Math.f16round(1 + 3 * 2 ** -11)", 1.0 + 2f64.powi(-9)),
        // Rounded once, from the double: through a float the 2^-40 would be lost first.
        (
            "Math.f16round(1 + 2 ** -11 + 2 ** -40)",
            1.0 + 2f64.powi(-10),
        ),
        ("Math.f16round(65504)", 65504.0),
        ("Math.f16round(65519.99)", 65504.0),
        ("Math.f16round(65520)", f64::INFINITY),
        ("Math.f16round(2 ** -24)", 2f64.powi(-24)),
        ("Math.f16round(2 ** -25)", 0.0),
        ("Math.f16round(-(2 ** -25))", -0.0),
        ("Math.f16round(3 * 2 ** -25)", 2f64.powi(-23)),
        ("Math.f16round(NaN)", f64::NAN),
        ("Math.f16round(-Infinity)", f64::NEG_INFINITY),
        ("Math.fround(1 + 2 ** -24)", 1.0),
        ("Math.fround(1 + 3 * 2 ** -24)", 1.0 + 2f64.powi(-22)),
        ("Math.fround(3.4028235677973366e38)", f64::INFINITY),
        ("Math.fround(5e-324)", 0.0),
    ];
    let expressions: Vec<String> = cases.iter().map(|(e, _)| e.to_string()).collect();
    for ((expression, expected), got) in cases.iter().zip(numbers(&expressions)) {
        let same = got.to_bits() == expected.to_bits() || (got.is_nan() && expected.is_nan());
        assert!(same, "{expression} is {got:e}");
    }
    assert_eq!(
        printed("print(Math.f16round.length, Math.fround.name, typeof Math.f16round(1.5))"),
        "1 fround number\n"
    );
}

#[test]
fn number_statics_and_prototype_reject_other_receivers_with_type_error() {
    let source = r#"
        var methods = ["toString", "toFixed", "toExponential", "toPrecision", "valueOf", "toLocaleString"];
        var others = ["1", true, null, undefined, {}, [], Symbol(), new String("1"), new Boolean(true)];
        for (var m = 0; m < methods.length; m++) {
            var refused = 0;
            for (var o = 0; o < others.length; o++) {
                try { Number.prototype[methods[m]].call(others[o]); } catch (e) { if (e instanceof TypeError) refused++; }
            }
            print(methods[m], refused);
        }
        // A Number and a Number object are taken.
        print(Number.prototype.toString.call(255, 16), Number.prototype.valueOf.call(new Number(-0)) === 0);
        print(Number.prototype.toFixed.call(new Number(1.005), 2), (25).toString(36), Number.prototype.valueOf());
        // The statics take only Numbers, never converting what they are given.
        var touched = 0, tricky = { valueOf: function () { touched++; return 1; } };
        print(Number.isInteger("1"), Number.isNaN("x"), Number.isFinite("1"), Number.isSafeInteger(tricky), touched);
        print(Number.isInteger(5.0), Number.isNaN(NaN), Number.isFinite(-0), Number.isSafeInteger(2 ** 53), Number.isSafeInteger(2 ** 53 - 1));
        print(Number.parseInt === parseInt, Number.parseFloat === parseFloat, Number(), Number("0x10"), Number(" 12 "), new Number(3) + 1);
        print(Number.MAX_SAFE_INTEGER, Number.MIN_SAFE_INTEGER, Number.EPSILON, Number.MIN_VALUE, Number.MAX_VALUE);
        // A radix or a count of digits out of range is a RangeError, after the receiver.
        var ranges = [function () { (1).toString(1); }, function () { (1).toString(37); }, function () { (1).toFixed(101); },
            function () { (1).toExponential(-1); }, function () { (1).toPrecision(0); }];
        for (var r = 0; r < ranges.length; r++) try { ranges[r](); } catch (e) { print(e.name); }
        print((NaN).toPrecision(200), (Infinity).toExponential(-5), (123.456).toExponential(), (1e21).toFixed(2));
    "#;
    assert_eq!(
        printed(source),
        "toString 9\ntoFixed 9\ntoExponential 9\ntoPrecision 9\nvalueOf 9\ntoLocaleString 9\n\
         ff true\n1.00 p 0\n\
         false false false false 0\n\
         true true true false true\n\
         true true 0 16 12 4\n\
         9007199254740991 -9007199254740991 2.220446049250313e-16 5e-324 1.7976931348623157e+308\n\
         RangeError\nRangeError\nRangeError\nRangeError\nRangeError\n\
         NaN Infinity 1.23456e+2 1e+21\n"
    );
}
