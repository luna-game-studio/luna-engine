//! `platform` determinism: `luna.math` gives the same bits on every backend and as the Rust
//! libm, and a `platform` script module gets it for `Math`.

mod common;

use common::*;
use luna_app::App;
use luna_script::testing::{Backend, backends, check_script_module, with_backend};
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
        luna_script::load(&mut app, "tests/fixtures/mathbits/mathbits.toml").unwrap();
        app
    })
}

/// `[x, y, result]` of every input of the fixture's operation `op`.
fn results(app: &mut App, op: &str) -> Vec<[f64; 3]> {
    app.invoke("mathbits.run", json!({ "op": op })).unwrap();
    let e = app.world.find_singleton("test.mathbits").unwrap();
    let b = app.world.blob_id("test.mathbits::results").unwrap();
    let bytes = app.world.blob(e, b).unwrap();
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

#[test]
fn luna_math_gives_the_same_bits_on_quickjs_and_v8() {
    let mut apps: Vec<(Backend, App)> = backends()
        .into_iter()
        .map(|b| (b, mathbits_app(b)))
        .collect();
    for &(op, _) in OPS {
        let mut first: Option<(Backend, Vec<[f64; 3]>)> = None;
        for (backend, app) in &mut apps {
            let rows = results(app, op);
            let Some((b0, rows0)) = &first else {
                first = Some((*backend, rows));
                continue;
            };
            let at = rows0
                .iter()
                .zip(&rows)
                .position(|(a, b)| !a.iter().zip(b).all(|(a, b)| same(*a, *b)));
            assert!(
                at.is_none() && rows.len() == rows0.len(),
                "{op} on {} and {} differ at input {at:?}: {:?} against {:?}",
                b0.name(),
                backend.name(),
                at.map(|i| rows0[i]),
                at.map(|i| rows[i]),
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
            ts(&mut app, "t.plat", "determinism = \"platform\"\n", PLATFORM).unwrap();
            let r = app.invoke("plat.check", json!({})).unwrap();
            let on = backend.name();
            assert_eq!(r["same"], true, "on {on}: {r}");
            assert_eq!(r["sin"].as_f64(), Some(libm::sin(1e22)), "on {on}");
            assert_eq!(r["pow"].as_f64(), Some(libm::pow(2.5, 7.3)), "on {on}");

            let mut app = common::app();
            ts(&mut app, "t.plain", "", PLATFORM).unwrap();
            let r = app.invoke("plat.check", json!({})).unwrap();
            assert_eq!(
                r["same"], false,
                "on {on}: a module without `platform` keeps Math"
            );
        });
    }
}

#[test]
fn the_example_orbit_keeps_the_module_contract_and_passes_its_tests() {
    let orbit_app = || {
        let mut app = app();
        luna_script::load(&mut app, "examples/orbit/orbit.toml").unwrap();
        app
    };
    check_script_module(orbit_app, "examples/orbit").unwrap();
}

/// FNV-1a of `bytes`.
fn fnv(bytes: &[u8]) -> u64 {
    let mut h = 0xcbf29ce484222325u64;
    for b in bytes {
        h = (h ^ u64::from(*b)).wrapping_mul(0x100000001b3);
    }
    h
}

const ORBIT_TOML: &str = include_str!("../examples/orbit/orbit.toml");
const ORBIT_TS: &str = include_str!("../examples/orbit/orbit.ts");

/// The hash of the orbit singleton's tree after 200 fixed steps of 300 bodies on `backend`,
/// with the manifest's `determinism` line kept or not.
fn orbit_hash(backend: Backend, platform: bool) -> u64 {
    with_backend(backend, || {
        let mut app = app();
        let plain = ORBIT_TOML.replace("determinism = \"platform\"", "");
        let manifest = if platform { ORBIT_TOML } else { &plain };
        let files = [("orbit.ts", ORBIT_TS)];
        luna_script::load_files(&mut app, manifest, "orbit.ts", files).unwrap();
        app.invoke("orbit.spawn", json!({ "count": 300 })).unwrap();
        app.run_fixed(200);
        let root = app.world.find_singleton("example.orbit").unwrap();
        fnv(&app.world.snapshot_tree(root).unwrap())
    })
}

#[test]
fn a_platform_module_gives_the_same_snapshot_on_every_backend() {
    let all = backends();
    let hashes: Vec<u64> = all.iter().map(|b| orbit_hash(*b, true)).collect();
    for (b, h) in all.iter().zip(&hashes) {
        assert_eq!(*h, hashes[0], "{} against {}", b.name(), all[0].name());
    }
    // Without `platform` the engines' own `Math` functions make the backends drift apart.
    if all.len() > 1 {
        let plain: Vec<u64> = all.iter().map(|b| orbit_hash(*b, false)).collect();
        assert_ne!(
            plain[0],
            plain[1],
            "{} and {}",
            all[0].name(),
            all[1].name()
        );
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
