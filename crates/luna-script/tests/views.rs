//! View accessors in a system's `run`: the transform turns the calls into typed-array indexing
//! where the view's layout is in the file, and the result is what the views' own accessors give.

mod common;

use common::*;
use luna_app::{CapError, ModuleState};
use luna_script::testing::{backends, with_backend};
use serde_json::json;

const KINDS: &str = r#"
import { array, component, f32, f64, i16, i32, i8, system, u16, u32, u8 } from "luna";
const N = component("t.kinds::N", {
  a: u8, b: i8, c: u16, d: i16, e: u32, f: i32, g: f32, h: f64, v: array(i16, 2),
});
export function load() {
  system({ name: "t.kinds.run", query: { write: [N] }, run(chunk) {
    const n = chunk.write(N);
    for (let i = 0; i < chunk.len; i++) {
      n.setA(i, n.a(i) + 300);
      n.setB(i, n.b(i) - 200);
      n.setC(i, -1);
      n.setD(i, n.d(i) * 1000);
      n.setE(i, -1);
      n.setF(i, 2.9);
      n.setG(i, n.g(i) / 3);
      n.setH(i, n.h(i) / 3);
      n.setV(i, 1, n.v(i, 0) + 70000);
    }
  }});
}
"#;

#[test]
fn every_numeric_kind_converts_as_its_typed_array_does() {
    for backend in backends() {
        let mut app = app();
        with_backend(backend, || script(&mut app, "t.kinds", "", KINDS).unwrap());
        // a @0, b @1, c @2, d @4, e @8, f @12, g @16, h @24, v @32..36; 40 bytes.
        let mut row = vec![0u8; 40];
        row[0] = 1;
        row[1] = 2;
        row[2..4].copy_from_slice(&3u16.to_ne_bytes());
        row[4..6].copy_from_slice(&4i16.to_ne_bytes());
        row[8..12].copy_from_slice(&5u32.to_ne_bytes());
        row[12..16].copy_from_slice(&6i32.to_ne_bytes());
        row[16..20].copy_from_slice(&1f32.to_ne_bytes());
        row[24..32].copy_from_slice(&1f64.to_ne_bytes());
        row[32..34].copy_from_slice(&5i16.to_ne_bytes());
        row[34..36].copy_from_slice(&6i16.to_ne_bytes());
        let e = spawn(&mut app, &[("t.kinds::N", &row)]);

        app.update();

        let got = read(&app, e, "t.kinds::N").unwrap();
        let at = |a: usize, n: usize| &got[a..a + n];
        assert_eq!(got[0], 45, "{backend:?}: 301 as u8");
        assert_eq!(got[1] as i8, 58, "{backend:?}: -198 as i8");
        assert_eq!(at(2, 2), 65535u16.to_ne_bytes(), "{backend:?}");
        assert_eq!(at(4, 2), 4000i16.to_ne_bytes(), "{backend:?}");
        assert_eq!(at(8, 4), u32::MAX.to_ne_bytes(), "{backend:?}");
        assert_eq!(at(12, 4), 2i32.to_ne_bytes(), "{backend:?}");
        assert_eq!(
            at(16, 4),
            ((1.0f64 / 3.0) as f32).to_ne_bytes(),
            "{backend:?}"
        );
        assert_eq!(at(24, 8), (1.0f64 / 3.0).to_ne_bytes(), "{backend:?}");
        assert_eq!(at(32, 2), 5i16.to_ne_bytes(), "{backend:?}");
        assert_eq!(
            at(34, 2),
            4469i16.to_ne_bytes(),
            "{backend:?}: 70005 as i16"
        );
    }
}

#[test]
fn a_read_terms_setter_is_denied() {
    for backend in backends() {
        let mut app = app();
        let js = r#"
            import { component, system, u32 } from "luna";
            const A = component("t.ro::A", { value: u32 });
            export function load() {
              system({ name: "t.ro.run", query: { read: [A] }, run(chunk) {
                const a = chunk.read(A);
                for (let i = 0; i < chunk.len; i++) a.setValue(i, 7);
              }});
            }
            "#;
        with_backend(backend, || script(&mut app, "t.ro", "", js).unwrap());
        let e = spawn(&mut app, &[("t.ro::A", &[0; 4])]);

        app.update();

        assert_eq!(
            state(&app, "t.ro"),
            Some(ModuleState::Faulted),
            "{backend:?}"
        );
        let error = error(&mut app, "t.ro");
        assert!(error.starts_with("DENIED: "), "{backend:?}: {error}");
        assert!(error.contains("t.ro::A"), "{backend:?}: {error}");
        assert_eq!(u32_of(&app, e, "t.ro::A"), Some(0), "{backend:?}");
    }
}

#[test]
fn a_view_kept_past_its_call_throws() {
    for backend in backends() {
        let mut app = app();
        let js = r#"
            import { capability, component, system, u32 } from "luna";
            const A = component("t.kept::A", { value: u32 });
            let kept = null;
            export function load() {
              system({ name: "t.kept.run", query: { read: [A] }, run(chunk) {
                const a = chunk.read(A);
                kept = a;
                for (let i = 0; i < chunk.len; i++) a.value(i);
              }});
              capability({ id: "kept.view.get", effects: "read_only", summary: "Reads a kept view." },
                () => kept.value(0));
            }
            "#;
        with_backend(backend, || script(&mut app, "t.kept", "", js).unwrap());
        spawn(&mut app, &[("t.kept::A", &[0; 4])]);
        app.update();

        let r = app.invoke("kept.view.get", json!({}));

        let Err(CapError::Panic(why)) = r else {
            panic!("{backend:?}: {r:?}")
        };
        assert!(why.contains("TypeError"), "{backend:?}: {why}");
    }
}

#[test]
fn views_in_nested_functions_and_objects_that_look_like_chunks_keep_their_meaning() {
    for backend in backends() {
        let mut app = app();
        let js = r#"
            import { component, system, u32 } from "luna";
            const A = component("t.nest::A", { value: u32 });
            const fake = { read: () => ({ value: () => 42 }) };
            export function load() {
              system({ name: "t.nest.run", query: { write: [A] }, run(chunk) {
                const a = chunk.write(A);
                const other = fake.read(A);
                const each = (f) => { for (let i = 0; i < chunk.len; i++) f(i); };
                each((i) => a.setValue(i, a.value(i) + other.value(i)));
                for (let i = 0; i < chunk.len; i++) a.setValue(i, a.value(i) + 1);
              }});
            }
            "#;
        with_backend(backend, || script(&mut app, "t.nest", "", js).unwrap());
        let e = spawn(&mut app, &[("t.nest::A", &5u32.to_ne_bytes())]);

        app.update();

        assert_eq!(u32_of(&app, e, "t.nest::A"), Some(48), "{backend:?}");
    }
}

#[test]
fn an_error_after_inlined_accessors_names_its_line() {
    let js = r#"
import { component, system, u32 } from "luna";
const A = component("t.at::A", { value: u32 });
export function load() {
  system({ name: "t.at.run", query: { write: [A] }, run(chunk) {
    const a = chunk.write(A);
    for (let i = 0; i < chunk.len; i++) a.setValue(i, a.value(i) + 1);
    if (chunk.len > 0) { throw new Error("after"); }
  }});
}
"#;
    for backend in backends() {
        let mut app = app();
        with_backend(backend, || script(&mut app, "t.at", "", js).unwrap());
        spawn(&mut app, &[("t.at::A", &[0; 4])]);

        app.update();

        let error = error(&mut app, "t.at");
        assert!(
            error.starts_with("PANIC: Error: after"),
            "{backend:?}: {error}"
        );
        assert!(error.contains("main.js:8:"), "{backend:?}: {error}");
    }
}

#[test]
fn typescript_views_are_inlined_too() {
    for backend in backends() {
        let mut app = app();
        let code = r#"
            import { component, f32, system } from "luna";
            export const P = component("t.tsv::P", { x: f32, y: f32 });
            export function load(): void {
              system({ name: "t.tsv.run", query: { write: [P] }, run(chunk) {
                const p = chunk.write(P);
                for (let i: number = 0; i < chunk.len; i++) {
                  const x: number = p.x(i);
                  p.setY(i, x * 2);
                }
              }});
            }
            "#;
        with_backend(backend, || ts(&mut app, "t.tsv", "", code).unwrap());
        let row: Vec<u8> = [1.5f32, 0.0].iter().flat_map(|v| v.to_ne_bytes()).collect();
        let e = spawn(&mut app, &[("t.tsv::P", &row)]);

        app.update();

        let got = read(&app, e, "t.tsv::P").unwrap();
        assert_eq!(&got[4..8], 3f32.to_ne_bytes(), "{backend:?}");
    }
}

#[test]
fn accessor_calls_of_a_view_whose_layout_is_in_the_file_become_indexing() {
    let out = luna_script::transform("main.js", KINDS).unwrap();
    for call in ["n.a(", "n.setA(", "n.g(", "n.v(", "n.setV("] {
        assert!(!out.code.contains(call), "{call} in:\n{}", out.code);
    }
}

#[test]
fn accessor_calls_of_hinted_fields_become_indexing_too() {
    let code = r#"
import { array, component, f32, hint, system } from "luna";
const B = component("t.hinted::B", { mass: hint(f32, { unit: "kg" }), v: hint(array(f32, 3), { unit: "m/s" }) });
export function load() {
  system({ name: "t.hinted.run", query: { write: [B] }, run(chunk) {
    const b = chunk.write(B);
    for (let i = 0; i < chunk.len; i++) b.setMass(i, b.v(i, 0) + b.mass(i));
  }});
}
"#;
    let out = luna_script::transform("main.js", code).unwrap();
    for call in ["b.mass(", "b.setMass(", "b.v("] {
        assert!(!out.code.contains(call), "{call} in:\n{}", out.code);
    }
}
