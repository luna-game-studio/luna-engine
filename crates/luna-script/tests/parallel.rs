//! Parallel script systems: their chunks run on the pool, each thread on its own replica of the
//! module's context, and the Registry comes out the same for any thread count.

mod common;

use std::hash::{DefaultHasher, Hash, Hasher};

use common::*;
use luna_app::{App, ModuleState};
use luna_script::testing::{Backend, backends, replicas, with_backend};

/// Above the row count at which a parallel system goes to the pool.
const ROWS: u32 = 40_000;

fn on_threads<R: Send>(threads: usize, f: impl FnOnce() -> R + Send) -> R {
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(threads)
        .build()
        .unwrap();
    pool.install(f)
}

const MOVE: &str = r#"
import { channel, component, entity, f32, singleton, system, u32 } from "luna";
const P = component("t.par::P", { x: f32, y: f32 });
const V = component("t.par::V", { x: f32, y: f32 });
const M = component("t.par::M", { n: u32 });
const C = component("t.par::C", { seen: u32 });
const G = component("t.par::G", { k: f32 });
const Born = component("t.par::Born", { x: f32 });
const Wrapped = channel("t.par::Wrapped", { who: entity, x: f32 }, { capacity: 1048576 });
export function load() {
  const gain = singleton("t.par.gain");
  system({ name: "t.par.move", stage: "fixed", parallel: true,
    query: { read: [V], write: [P], writeMarked: [M] }, reads: [G], writes: [Born],
    sends: [Wrapped],
    run(chunk) {
      const p = chunk.write(P), v = chunk.read(V), m = chunk.write(M);
      const k = chunk.get(gain, G).k;
      for (let i = 0; i < chunk.len; i++) {
        const x = p.x(i) + v.x(i) * chunk.dt * k;
        p.setX(i, x);
        p.setY(i, p.y(i) + v.y(i) * chunk.dt);
        if (x > 1) {
          p.setX(i, x - 2);
          m.setN(i, m.n(i) + 1);
          chunk.send(Wrapped, { who: chunk.entity(i), x });
          if (m.n(i) % 4 === 0) chunk.commands.spawn([[Born, { x }]]);
        }
      }
    }});
  system({ name: "t.par.count", stage: "fixed", after: ["t.par.move"], parallel: true,
    query: { read: [M], write: [C], changed: [M] },
    run(chunk) {
      const c = chunk.write(C);
      for (let i = 0; i < chunk.len; i++) c.setSeen(i, c.seen(i) + 1);
    }});
}
"#;

fn f32s(values: &[f32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_ne_bytes()).collect()
}

fn hash(bytes: &[u8]) -> u64 {
    let mut h = DefaultHasher::new();
    bytes.hash(&mut h);
    h.finish()
}

/// The Registry's snapshot after 30 fixed steps of `MOVE` on `backend` with `threads` threads,
/// and how many replicas the module had then.
fn moved(backend: Backend, threads: usize) -> (u64, usize) {
    on_threads(threads, || {
        with_backend(backend, || {
            let mut app = app();
            script(&mut app, "t.par", "", MOVE).unwrap();
            let gain = app.registry.find_singleton("t.par.gain").unwrap();
            let g = id(&app, "t.par::G");
            app.registry
                .insert_raw(gain, &[(g, &f32s(&[2.0]))])
                .unwrap();
            for i in 0..ROWS {
                let v = f32s(&[(i % 97) as f32 / 10.0, (i % 13) as f32]);
                let parts: [(&str, &[u8]); 4] = [
                    ("t.par::P", &[0; 8]),
                    ("t.par::V", &v),
                    ("t.par::M", &[0; 4]),
                    ("t.par::C", &[0; 4]),
                ];
                spawn(&mut app, &parts);
            }
            app.run_fixed(30);
            assert_eq!(state(&app, "t.par"), Some(ModuleState::Enabled));
            (hash(&app.registry.snapshot(true)), replicas("t.par"))
        })
    })
}

#[test]
fn a_parallel_script_system_gives_the_same_snapshot_at_1_and_8_threads() {
    for backend in backends() {
        let (one, serial) = moved(backend, 1);
        let (eight, parallel) = moved(backend, 8);
        assert_eq!(
            serial,
            0,
            "on {}: one thread needs no replica",
            backend.name()
        );
        assert_eq!(parallel, 8, "on {}: a replica per thread", backend.name());
        assert_eq!(one, eight, "on {}", backend.name());
    }
}

/// Spawns `ROWS` entities with a zeroed 4-byte `component`.
fn rows(app: &mut App, component: &str) {
    for _ in 0..ROWS {
        spawn(app, &[(component, &[0; 4])]);
    }
}

#[test]
fn a_replica_that_registers_differently_faults_the_module() {
    on_threads(8, || {
        let mut app = app();
        // The load names its component after a symbol that does not exist yet; by the time
        // the replicas load, it does.
        script(
            &mut app,
            "t.diff",
            "",
            r#"
            import { component, f32, symbol, symbolName, system } from "luna";
            export function load() {
              const probe = symbol("probe");
              let tag = "none";
              try { tag = symbolName(probe + 1); } catch {}
              const C = component(`t.diff::${tag}`, { v: f32 });
              system({ name: "t.diff.add", parallel: true, query: { write: [C] }, run(chunk) {
                const c = chunk.write(C);
                for (let i = 0; i < chunk.len; i++) c.setV(i, c.v(i) + 1);
              }});
            }
            "#,
        )
        .unwrap();
        rows(&mut app, "t.diff::none");
        let probe = app.registry.intern("probe");
        assert_eq!(app.registry.intern("late").0, probe.0 + 1);

        app.update();

        assert_eq!(state(&app, "t.diff"), Some(ModuleState::Faulted));
        let error = error(&mut app, "t.diff");
        assert!(error.contains("replica"), "{error}");
        assert!(error.contains("t.diff::late"), "{error}");
    });
}

const ADD: &str = r#"
import { component, f32, system } from "luna";
const C = component("t.drop::C", { v: f32 });
export function load() {
  system({ name: "t.drop.add", parallel: true, query: { write: [C] }, run(chunk) {
    const c = chunk.write(C);
    for (let i = 0; i < chunk.len; i++) c.setV(i, c.v(i) + 1);
  }});
}
"#;

#[test]
fn replicas_are_dropped_on_unload_and_rebuilt_after_reload() {
    on_threads(8, || {
        let mut app = app();
        script(&mut app, "t.drop", "", ADD).unwrap();
        rows(&mut app, "t.drop::C");
        assert_eq!(
            replicas("t.drop"),
            0,
            "made only when a parallel run needs them"
        );
        app.update();
        assert_eq!(replicas("t.drop"), 8);

        app.disable_module("t.drop").unwrap();
        assert_eq!(replicas("t.drop"), 0);
        app.enable_module("t.drop").unwrap();
        app.update();
        assert_eq!(replicas("t.drop"), 8);

        app.reload_module("t.drop").unwrap();
        assert_eq!(replicas("t.drop"), 0);
        app.update();
        assert_eq!(replicas("t.drop"), 8);
        assert_eq!(state(&app, "t.drop"), Some(ModuleState::Enabled));
    });
}

#[test]
fn fuel_is_shared_across_replicas() {
    on_threads(8, || {
        with_backend(Backend::Luna, || {
            let mut app = sandboxed_app();
            // About 65,536 x (iterations + 2) units per frame against 2,000,000: 10 iterations fit, 75 do not, though an eighth of them would fit
            // on each replica.
            script(
                &mut app,
                "t.fuel",
                "limits.fuel_per_frame = 2_000_000\n",
                r#"
            import { component, singleton, system, u32 } from "luna";
            const C = component("t.fuel::C", { v: u32 });
            const Work = component("t.fuel::Work", { iterations: u32 });
            export function load() {
              const work = singleton("t.fuel.work");
              system({ name: "t.fuel.burn", parallel: true, query: { write: [C] }, reads: [Work],
                run(chunk) {
                  const n = chunk.get(work, Work).iterations, c = chunk.write(C);
                  for (let i = 0; i < chunk.len; i++) {
                    let s = 0;
                    for (let k = 0; k < n; k++) s += k;
                    c.setV(i, s);
                  }
                }});
            }
            "#,
            )
            .unwrap();
            for _ in 0..65_536 {
                spawn(&mut app, &[("t.fuel::C", &[0; 4])]);
            }
            let work = app.registry.find_singleton("t.fuel.work").unwrap();
            let w = id(&app, "t.fuel::Work");
            app.registry
                .insert_raw(work, &[(w, &10u32.to_ne_bytes())])
                .unwrap();

            app.update();
            assert_eq!(state(&app, "t.fuel"), Some(ModuleState::Enabled));
            assert_eq!(replicas("t.fuel"), 8);

            app.registry
                .insert_raw(work, &[(w, &75u32.to_ne_bytes())])
                .unwrap();
            app.update();
            assert_eq!(state(&app, "t.fuel"), Some(ModuleState::Faulted));
            let error = error(&mut app, "t.fuel");
            assert!(error.starts_with("LIMIT: ran out of fuel"), "{error}");
        })
    });
}

#[test]
fn a_throw_in_a_parallel_chunk_faults_the_module_and_applies_none_of_its_commands() {
    on_threads(8, || {
        let mut app = app();
        script(
            &mut app,
            "t.throw",
            "",
            r#"
            import { component, f32, system } from "luna";
            const C = component("t.throw::C", { v: f32 });
            const Born = component("t.throw::Born", { v: f32 });
            export function load() {
              system({ name: "t.throw.spawn", parallel: true, query: { read: [C] },
                writes: [Born], run(chunk) {
                  const c = chunk.read(C);
                  for (let i = 0; i < chunk.len; i++) {
                    chunk.commands.spawn([[Born, { v: 1 }]]);
                    if (c.v(i) === 7) throw new Error("row seven");
                  }
                }});
            }
            "#,
        )
        .unwrap();
        for i in 0..ROWS {
            let v: f32 = if i == ROWS / 2 { 7.0 } else { 0.0 };
            spawn(&mut app, &[("t.throw::C", &v.to_ne_bytes())]);
        }

        app.update();

        assert_eq!(state(&app, "t.throw"), Some(ModuleState::Faulted));
        let error = error(&mut app, "t.throw");
        assert!(error.contains("row seven"), "{error}");
        let born = id(&app, "t.throw::Born");
        let desc = luna_ecs::QueryDesc {
            with: vec![born],
            ..Default::default()
        };
        let mut q = app.registry.query_dynamic(desc).unwrap();
        let mut spawned = 0;
        q.for_each_chunk_raw(&mut app.registry, |c| spawned += c.len);
        assert_eq!(spawned, 0);
    });
}

#[test]
fn a_nan_a_platform_module_stores_in_a_parallel_chunk_is_the_nan_literal() {
    for backend in backends() {
        let stored = on_threads(8, || {
            with_backend(backend, || {
                let mut app = app();
                script(
                    &mut app,
                    "t.pnan",
                    "determinism = \"platform\"\n",
                    r#"
                    import { component, f32, f64, system } from "luna";
                    const Src = component("t.pnan::Src", { x: f64, y: f32 });
                    const Dst = component("t.pnan::Dst", { x: f64, y: f32 });
                    export function load() {
                      system({ name: "t.pnan.copy", parallel: true,
                        query: { read: [Src], write: [Dst] }, run(chunk) {
                          const s = chunk.read(Src), d = chunk.write(Dst);
                          for (let i = 0; i < chunk.len; i++) {
                            d.setX(i, s.x(i));
                            d.setY(i, s.y(i));
                          }
                        }});
                    }
                    "#,
                )
                .unwrap();
                // A negative NaN with a payload in each field.
                let mut src = 0xfff8_0000_dead_beef_u64.to_ne_bytes().to_vec();
                src.extend(0xffc0_1234_u32.to_ne_bytes());
                src.extend([0; 4]);
                let parts: [(&str, &[u8]); 2] = [("t.pnan::Src", &src), ("t.pnan::Dst", &[0; 16])];
                let entities: Vec<_> = (0..ROWS).map(|_| spawn(&mut app, &parts)).collect();

                app.update();

                assert_eq!(replicas("t.pnan"), 8, "on {}", backend.name());
                let rows = entities
                    .iter()
                    .map(|&e| read(&app, e, "t.pnan::Dst").unwrap());
                let mut rows: Vec<_> = rows.collect();
                rows.dedup();
                rows
            })
        });
        let mut literal = f64::NAN.to_ne_bytes().to_vec();
        literal.extend(f32::NAN.to_ne_bytes());
        literal.extend([0; 4]);
        assert_eq!(stored, [literal], "on {}", backend.name());
    }
}

#[test]
fn a_replica_formats_in_the_language_its_module_loaded_in() {
    // The load makes a format in the default locale; the replicas load after a language
    // switch, and their chunks must write what the module's own would.
    on_threads(8, || {
        luna_i18n::testing::set_system_languages(&["en-US"]);
        let mut app = app();
        app.add_module(luna_i18n::I18nModule::default()).unwrap();
        luna_i18n::set_languages(&mut app.registry, &["en", "zh-CN"]);
        luna_i18n::set_language(&mut app.registry, "zh-CN").unwrap();
        app.update();
        script(
            &mut app,
            "t.lang",
            "",
            r#"
            import { component, u32, system } from "luna";
            const C = component("t.lang::C", { v: u32 });
            export function load() {
              const locale = new Intl.NumberFormat().resolvedOptions().locale;
              system({ name: "t.lang.mark", parallel: true, query: { write: [C] }, run(chunk) {
                const c = chunk.write(C);
                for (let i = 0; i < chunk.len; i++) c.setV(i, locale === "zh-CN" ? 1 : 2);
              }});
            }
            "#,
        )
        .unwrap();
        let rows: Vec<_> = (0..ROWS)
            .map(|_| spawn(&mut app, &[("t.lang::C", &[0; 4])]))
            .collect();
        luna_i18n::set_language(&mut app.registry, "en").unwrap();
        app.update();
        assert_eq!(
            state(&app, "t.lang"),
            Some(ModuleState::Enabled),
            "{}",
            error(&mut app, "t.lang")
        );
        assert_eq!(replicas("t.lang"), 8);
        let marks: std::collections::BTreeSet<Vec<u8>> = rows
            .iter()
            .map(|e| read(&app, *e, "t.lang::C").unwrap())
            .collect();
        assert_eq!(marks, [1u32.to_ne_bytes().to_vec()].into());
    });
}

#[test]
fn a_system_formats_in_the_active_language_without_declaring_luna_i18n() {
    on_threads(1, || {
        luna_i18n::testing::set_system_languages(&["en-US"]);
        let mut app = app();
        app.add_module(luna_i18n::I18nModule::default()).unwrap();
        luna_i18n::set_languages(&mut app.registry, &["en", "zh-CN"]);
        app.update();
        script(
            &mut app,
            "t.now",
            "",
            r#"
            import { component, u32, system } from "luna";
            const C = component("t.now::C", { v: u32 });
            export function load() {
              system({ name: "t.now.mark", query: { write: [C] }, run(chunk) {
                const active = new Intl.NumberFormat().resolvedOptions().locale;
                const fallback = new Intl.ListFormat(["zz"]).resolvedOptions().locale;
                const explicit = new Intl.ListFormat("fr").resolvedOptions().locale;
                const localized = (1234.5).toLocaleString() === (1234.5).toLocaleString(active);
                const v = active !== fallback || explicit !== "fr" || !localized ? 0
                  : active === "zh-CN" ? 1 : 2;
                const c = chunk.write(C);
                for (let i = 0; i < chunk.len; i++) c.setV(i, v);
              }});
            }
            "#,
        )
        .unwrap();
        let e = spawn(&mut app, &[("t.now::C", &[0; 4])]);
        app.update();
        assert_eq!(read(&app, e, "t.now::C").unwrap(), 2u32.to_ne_bytes());
        luna_i18n::set_language(&mut app.registry, "zh-CN").unwrap();
        app.update();
        assert_eq!(state(&app, "t.now"), Some(ModuleState::Enabled));
        assert_eq!(read(&app, e, "t.now::C").unwrap(), 1u32.to_ne_bytes());
    });
}
