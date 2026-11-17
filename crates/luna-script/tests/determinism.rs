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

fn mathbits_app(backend: Backend) -> App {
    with_backend(backend, || {
        let mut app = app();
        luna_script::load(&mut app, "tests/fixtures/mathbits/mathbits.luna").unwrap();
        app
    })
}

/// `[x, y, result]` of every input of the fixture's operation `op`.
fn results(app: &mut App, op: &str) -> Vec<[f64; 3]> {
    app.invoke("mathbits.run", json!({ "op": op })).unwrap();
    let e = app.registry.find_singleton("test.mathbits").unwrap();
    let b = app.registry.blob_id("test.mathbits::results").unwrap();
    let bytes = app.registry.blob(e, b).unwrap();
    let f = |c: &[u8], at: usize| f64::from_ne_bytes(c[at..at + 8].try_into().unwrap());
    let (rows, _) = bytes.as_chunks::<24>();
    rows.iter().map(|c| [f(c, 0), f(c, 8), f(c, 16)]).collect()
}

/// The same bits; NaNs are equal whatever their payload, which engines do not keep.
fn same(a: f64, b: f64) -> bool {
    a.to_bits() == b.to_bits() || (a.is_nan() && b.is_nan())
}

#[test]
fn luna_math_matches_the_rust_libm() {
    for backend in backends() {
        let mut app = mathbits_app(backend);
        for &(op, libm) in OPS {
            let rows = results(&mut app, op);
            assert!(rows.len() > 100_000, "{op}: {} rows", rows.len());
            let wrong: Vec<_> = rows
                .iter()
                .filter(|[x, y, r]| !same(*r, libm(*x, *y)))
                .collect();
            if let Some([x, y, r]) = wrong.first() {
                panic!(
                    "on {}: luna.math {op} differs from libm at {} of {} inputs; first ({x:e}, \
                     {y:e}): {r:e} ({:#018x}) where libm gives {:e} ({:#018x})",
                    backend.name(),
                    wrong.len(),
                    rows.len(),
                    r.to_bits(),
                    libm(*x, *y),
                    libm(*x, *y).to_bits(),
                );
            }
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
            ts(&mut app, "t.plat", "determinism = \"platform\"\n", PLATFORM).unwrap();
            let r = app.invoke("plat.check", json!({})).unwrap();
            let on = backend.name();
            assert_eq!(r["same"], true, "on {on}: {r}");
            assert_eq!(r["sin"].as_f64(), Some(libm::sin(1e22)), "on {on}");
            assert_eq!(r["pow"].as_f64(), Some(libm::pow(2.5, 7.3)), "on {on}");

            let mut app = common::app();
            ts(&mut app, "t.plain", "", PLATFORM).unwrap();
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
    assert_eq!(orbit_hash(None), 0xf6f07fed, "interpreted on QuickJS-NG");
    let library = build_library(orbit_app, "examples/orbit").unwrap().library;
    let calls = compiled_calls();
    assert_eq!(orbit_hash(Some(library)), 0xf6f07fed, "compiled");
    assert!(compiled_calls() > calls, "the step ran interpreted");
    // Without `platform` the two forms drift apart: QuickJS-NG's own `Math.sin` is not
    // luna.math's.
    let mut app = mathbits_app(Backend::QuickJs);
    let (luna, engine) = (results(&mut app, "sin"), results(&mut app, "engine_sin"));
    let differ = luna.iter().zip(&engine).filter(|(l, e)| !same(l[2], e[2]));
    assert!(differ.count() > 0, "QuickJS-NG's Math.sin is luna.math's");
}

#[test]
fn luna_math_on_luna_js_is_the_engines_own_math() {
    with_backend(Backend::Luna, || {
        let mut app = app();
        ts(&mut app, "t.plain", "", PLATFORM).unwrap();
        let r = app.invoke("plat.check", json!({})).unwrap();
        assert_eq!(r["same"], true, "{r}");
        assert_eq!(r["sin"].as_f64(), Some(libm::sin(1e22)));
        assert_eq!(r["pow"].as_f64(), Some(libm::pow(2.5, 7.3)));
    });
    let mut app = mathbits_app(Backend::Luna);
    let (luna, engine) = (results(&mut app, "sin"), results(&mut app, "engine_sin"));
    let differ = luna.iter().zip(&engine).filter(|(l, e)| !same(l[2], e[2]));
    assert_eq!(differ.count(), 0, "luna-js's Math.sin is luna.math's");
}

#[test]
fn the_orbit_hash_is_the_same_on_luna_js_and_on_quickjs_ng_with_luna_math() {
    for backend in [Backend::QuickJs, Backend::Luna] {
        let hash = with_backend(backend, || orbit_hash(None));
        assert_eq!(hash, 0xf6f07fed, "on {}", backend.name());
    }
}

#[test]
fn a_platform_module_may_not_use_the_power_operator() {
    let code = "export function load() {\n  let x: number = 2.5;\n  x **= 1.5;\n}\n";
    let mut app = app();
    let r = ts(&mut app, "t.pow", "determinism = \"platform\"\n", code);
    let why = r.unwrap_err().to_string();
    assert!(
        why.contains("Math.pow") && why.contains("main.ts:3:3"),
        "{why}"
    );
    // Elsewhere `**` is the engine's, as any `Math` function is.
    let mut app = common::app();
    ts(&mut app, "t.pow", "", code).unwrap();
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
    assert_eq!(luna, with_backend(Backend::QuickJs, orbit_snapshot_hash));
    assert_eq!(luna, ORBIT_SNAPSHOT);
}
