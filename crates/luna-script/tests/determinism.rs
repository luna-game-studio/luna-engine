//! `platform` determinism: `luna.math` gives the same bits on every backend and as the Rust
//! libm, and a `platform` script module gets it for `Math`.

mod common;

use common::*;
use luna_app::App;
use luna_script::Library;
use luna_script::testing::{
    Backend, backends, build_library, check_script_module, compiled_calls, with_backend,
};
use serde_json::json;

type Libm = fn(f64, f64) -> f64;

/// The fixture's operations and the Rust function each one runs.
const OPS: &[(&str, Libm)] = &[
    ("sin", |x, _| libm::sin(x)),
    ("cos", |x, _| libm::cos(x)),
    ("tan", |x, _| libm::tan(x)),
    ("sin_big", |x, _| libm::sin(x)),
    ("cos_big", |x, _| libm::cos(x)),
    ("tan_big", |x, _| libm::tan(x)),
    ("asin", |x, _| libm::asin(x)),
    ("acos", |x, _| libm::acos(x)),
    ("atan", |x, _| libm::atan(x)),
    ("atan2", libm::atan2),
    ("atan2_y", libm::atan2),
    ("exp", |x, _| libm::exp(x)),
    ("exp_wide", |x, _| libm::exp(x)),
    ("expm1", |x, _| libm::expm1(x)),
    ("expm1_wide", |x, _| libm::expm1(x)),
    ("log", |x, _| libm::log(x)),
    ("log1p", |x, _| libm::log1p(x)),
    ("log2", |x, _| libm::log2(x)),
    ("log10", |x, _| libm::log10(x)),
    ("pow", libm::pow),
    ("pow_wide", libm::pow),
    ("pow_int", libm::pow),
    ("cbrt", |x, _| libm::cbrt(x)),
    ("hypot", libm::hypot),
    ("sinh", |x, _| libm::sinh(x)),
    ("cosh", |x, _| libm::cosh(x)),
    ("tanh", |x, _| libm::tanh(x)),
    ("asinh", |x, _| libm::asinh(x)),
    ("acosh", |x, _| libm::acosh(x)),
    ("atanh", |x, _| libm::atanh(x)),
];

/// The same bits; NaNs are equal whatever their payload, which engines do not keep.
fn same(a: f64, b: f64) -> bool {
    a.to_bits() == b.to_bits() || (a.is_nan() && b.is_nan())
}

/// `luna.math`'s JavaScript, which a `platform` module's `Math` is on the browser's engine.
const MATH_JS: &str = include_str!("../src/runtime/math.js");

/// The inputs of the cross-engine study of `Math` (100,000 per operation, spread as there)
/// and special values, made with arithmetic only, as JavaScript: `run(op)` runs `math`'s
/// function over them.
const INPUTS_JS: &str = r#"
const N = 100000;
const any = (i) => i * 0.0137 - 600, pos = (i) => i * 0.0137 + 0.001, unit = (i) => i / 50000 - 1;
const near = (i) => i * 0.0014 - 70, wide = (i) => i * 0.016 - 800;
const P2 = [1];
for (let k = 1; k < 1024; k++) P2.push(P2[k - 1] * 2);
const big = (i) => (1 + (i % 1000) / 1000) * P2[21 + ((i / 100) | 0) % 1002];
const SPECIAL = [
  0, -0, 1, -1, 0.5, -0.5, 2, -2, 8, 27, -27, 64, 1000, 0.125, 0.75, -0.75, 3, 10, 100,
  3.141592653589793, -3.141592653589793, 1.5707963267948966, 4.71238898038469, 6.283185307179586,
  0.7853981633974483, 2.356194490192345, 1e-300, 1e-310, 5e-324, -5e-324, 2.2250738585072014e-308,
  1e-20, -1e-20, 1e-8, 1e22, 1e300, -1e300, 1.7976931348623157e308, -1.7976931348623157e308,
  709.782712893383, 710, -745.1332191019411, -746, 700, -700, 20, -20, 22, 56, 0.25, -0.25,
  Infinity, -Infinity, NaN,
];
const OPS = {
  sin: [any, null, "sin"], cos: [any, null, "cos"], tan: [any, null, "tan"],
  sin_big: [big, null, "sin"], cos_big: [big, null, "cos"], tan_big: [big, null, "tan"],
  asin: [unit, null, "asin"], acos: [unit, null, "acos"], atan: [any, null, "atan"],
  atan2: [any, () => 0.7, "atan2"], atan2_y: [(i) => (i % 400) - 200.5, (i) => i * 0.003 - 150, "atan2"],
  exp: [near, null, "exp"], exp_wide: [wide, null, "exp"], expm1: [near, null, "expm1"],
  expm1_wide: [wide, null, "expm1"], log: [pos, null, "log"],
  log1p: [(i) => i * 0.0137 - 0.999, null, "log1p"], log2: [pos, null, "log2"],
  log10: [pos, null, "log10"], pow: [pos, () => 1.37, "pow"],
  pow_wide: [(i) => i * 0.0000137 + 0.3, (i) => i * 0.0071 - 355, "pow"],
  pow_int: [(i) => (i % 2000) * 0.37 - 370, (i) => (i % 31) - 15, "pow"], cbrt: [any, null, "cbrt"],
  hypot: [any, () => 2.5, "hypot"], sinh: [near, null, "sinh"], cosh: [near, null, "cosh"],
  tanh: [any, null, "tanh"], asinh: [any, null, "asinh"],
  acosh: [(i) => i * 0.0137 + 1, null, "acosh"], atanh: [unit, null, "atanh"],
};
// `[x, y, math[op](x, y)]` per input, as the hex of each double's two words.
function run(op) {
  const [xf, yf, name] = OPS[op];
  const out = new Float64Array(3 * (N + SPECIAL.length));
  for (let i = 0; i < N + SPECIAL.length; i++) {
    const x = i < N ? xf(i) : SPECIAL[i - N];
    const y = yf === null ? 0 : yf(i % N);
    out[3 * i] = x;
    out[3 * i + 1] = y;
    out[3 * i + 2] = math[name](x, y);
  }
  return Array.from(new Uint32Array(out.buffer), (u) => u.toString(16)).join(" ");
}
"#;

/// `luna.math`'s JavaScript, compiled on luna-js as the browser compiles it, gives the bits of
/// the Rust libm: natively a `platform` module's `Math` is luna-js's own, which no other test
/// then compares with what the browser runs.
#[test]
fn luna_math_in_javascript_matches_the_rust_libm() {
    let mut rt = luna_js::Runtime::new();
    let mut cx = rt.context();
    let script = format!("globalThis.math = (function () {{ {MATH_JS} }})();\n{INPUTS_JS}");
    cx.eval("math.js", &script).unwrap();
    for &(op, libm) in OPS {
        let out = cx.eval("run.js", &format!("run({op:?})")).unwrap();
        let words: Vec<u32> = cx
            .text(&out)
            .split(' ')
            .map(|w| u32::from_str_radix(w, 16).unwrap())
            .collect();
        let f =
            |k: usize| f64::from_bits(u64::from(words[2 * k + 1]) << 32 | u64::from(words[2 * k]));
        let rows = words.len() / 6;
        assert!(rows > 100_000, "{op}: {rows} rows");
        let wrong: Vec<usize> = (0..rows)
            .filter(|&r| !same(f(3 * r + 2), libm(f(3 * r), f(3 * r + 1))))
            .collect();
        if let Some(&r) = wrong.first() {
            let (x, y, got) = (f(3 * r), f(3 * r + 1), f(3 * r + 2));
            panic!(
                "luna.math's {op} differs from libm at {} of {rows} inputs; first ({x:e}, {y:e}): \
                 {got:e} where libm gives {:e}",
                wrong.len(),
                libm(x, y)
            );
        }
    }
}

const PLATFORM: &str = r#"
import { capability, math } from "luna";
export function load() {
  capability({ id: "plat.check", effects: "read_only", summary: "Reads Math." }, () => ({
    same: ["sin", "cos", "tan", "asin", "acos", "atan", "atan2", "exp", "expm1", "log", "log1p",
      "log2", "log10", "pow", "cbrt", "hypot", "sinh", "cosh", "tanh", "asinh", "acosh", "atanh"]
      .every((k) => Math[k] === math[k]),
    sin: Math.sin(1e22),
    pow: Math.pow(2.5, 7.3),
  }));
}
"#;

#[test]
fn a_platform_module_sees_luna_math_for_math_sin() {
    for backend in backends() {
        with_backend(backend, || {
            let mut app = app();
            script(&mut app, "t.plat", "determinism = \"platform\"\n", PLATFORM).unwrap();
            let r = app.invoke("plat.check", json!({})).unwrap();
            let on = backend.name();
            assert_eq!(r["same"], true, "on {on}: {r}");
            assert_eq!(r["sin"].as_f64(), Some(libm::sin(1e22)), "on {on}");
            assert_eq!(r["pow"].as_f64(), Some(libm::pow(2.5, 7.3)), "on {on}");

            let mut app = common::app();
            script(&mut app, "t.plain", "", PLATFORM).unwrap();
            let r = app.invoke("plat.check", json!({})).unwrap();
            // luna-js's own `Math` is luna.math.
            assert_eq!(
                r["same"],
                backend == Backend::Luna,
                "on {on}: a module without `platform` keeps Math"
            );
        });
    }
}

fn orbit_app() -> App {
    let mut app = app();
    luna_script::load(&mut app, "examples/orbit/orbit.luna").unwrap();
    app
}

#[test]
fn the_example_orbit_keeps_the_module_contract_and_passes_its_tests() {
    check_script_module(orbit_app, "examples/orbit").unwrap();
}

/// The hash the example's own test takes of 64 bodies after 240 fixed steps: FNV-1a over the
/// 32-bit halves of every body's fields. The module runs from `library` when given.
fn orbit_hash(library: Option<std::path::PathBuf>) -> u32 {
    let mut app = app();
    if let Some(library) = library {
        luna_script::add_library(&mut app, "example.orbit", Library::File(library));
    }
    luna_script::load(&mut app, "examples/orbit/orbit.luna").unwrap();
    let spawned = app.invoke("orbit.spawn", json!({ "count": 64 })).unwrap();
    app.run_fixed(240);
    let mut h = 0x811c9dc5u32;
    for e in spawned["entities"].as_array().unwrap() {
        let e = luna_ecs::Entity::from_bits(e.as_u64().unwrap()).unwrap();
        let body = read(&app, e, "example.orbit::Body").unwrap();
        for half in body.as_chunks::<4>().0 {
            h = (h ^ u32::from_ne_bytes(*half)).wrapping_mul(16777619);
        }
    }
    h
}

#[test]
fn orbit_is_platform_deterministic_interpreted_and_compiled() {
    assert_eq!(orbit_hash(None), 0xf6f07fed, "interpreted on luna-js");
    let library = build_library(orbit_app, "examples/orbit").unwrap().library;
    let calls = compiled_calls();
    assert_eq!(orbit_hash(Some(library)), 0xf6f07fed, "compiled");
    assert!(compiled_calls() > calls, "the step ran interpreted");
}

#[test]
fn luna_math_on_luna_js_is_the_engines_own_math() {
    with_backend(Backend::Luna, || {
        let mut app = app();
        script(&mut app, "t.plain", "", PLATFORM).unwrap();
        let r = app.invoke("plat.check", json!({})).unwrap();
        assert_eq!(r["same"], true, "{r}");
        assert_eq!(r["sin"].as_f64(), Some(libm::sin(1e22)));
        assert_eq!(r["pow"].as_f64(), Some(libm::pow(2.5, 7.3)));
    });
    // That they are the bits of luna.math's JavaScript is
    // `luna_math_in_javascript_matches_the_rust_libm`.
}

#[test]
fn a_platform_module_may_not_use_the_power_operator() {
    let code = "export function load() {\n  let x = 2.5;\n  x **= 1.5;\n}\n";
    let mut app = app();
    let r = script(&mut app, "t.pow", "determinism = \"platform\"\n", code);
    let why = r.unwrap_err().to_string();
    assert!(
        why.contains("Math.pow") && why.contains("main.js:3:3"),
        "{why}"
    );
    // Elsewhere `**` is the engine's, as any `Math` function is.
    let mut app = common::app();
    script(&mut app, "t.pow", "", code).unwrap();
}

/// The FNV-1a hash of the snapshot the orbit example's tree leaves after 300 bodies took 200
/// fixed steps, as the web demo's `script_tests` takes it.
fn orbit_snapshot_hash() -> String {
    let mut app = orbit_app();
    app.invoke("orbit.spawn", json!({ "count": 300 })).unwrap();
    app.run_fixed(200);
    let root = app.registry.find_singleton("example.orbit").unwrap();
    let tree = app.registry.snapshot_tree(root).unwrap();
    let fnv = |h: u64, b: &u8| (h ^ u64::from(*b)).wrapping_mul(0x100000001b3);
    format!("{:016x}", tree.iter().fold(0xcbf29ce484222325, fnv))
}

/// The hash `examples/demo/scripts/browser_smoke.py` requires of the web module's `luna-js`.
const ORBIT_SNAPSHOT: &str = "a3a1ebf4e222f6d8";

#[test]
fn a_platform_module_gives_the_same_snapshot_on_luna_js_natively_and_on_the_web() {
    let luna = with_backend(Backend::Luna, orbit_snapshot_hash);
    println!("the orbit's snapshot hash on luna-js natively: {luna}");
    assert_eq!(luna, ORBIT_SNAPSHOT);
}
