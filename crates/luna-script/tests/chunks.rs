//! Script systems over chunks: views over the columns, marking, sends and commands.

mod common;

use common::*;
use luna_ecs::{ChannelId, EventCursor};
use luna_script::testing::{Backend, backends, with_backend};

#[test]
fn a_chunk_callback_reads_and_writes_columns_in_place() {
    let mut app = app();
    script(
        &mut app,
        "t.move",
        "",
        r#"
        import { array, bool, component, entity, f32, system, u64 } from "luna";
        const P = component("t.move::P", { x: f32, v: array(f32, 3), big: u64, other: entity, on: bool });
        export function load() {
          system({ name: "t.move.step", query: { write: [P] }, run(chunk) {
            const p = chunk.write(P);
            for (let i = 0; i < chunk.len; i++) {
              p.setX(i, p.x(i) + p.v(i, 0) + p.v(i, 1) + p.v(i, 2));
              p.setV(i, 2, 10);
              p.setBig(i, p.big(i) + 1n);
              p.setOther(i, chunk.entity(i));
              p.setOn(i, !p.on(i));
            }
          }});
        }
        "#,
    )
    .unwrap();
    // x @0, v @4..16, big @16, other @24, on @32; 40 bytes.
    let mut bytes = vec![0u8; 40];
    bytes[0..4].copy_from_slice(&1.5f32.to_ne_bytes());
    for (k, v) in [1.0f32, 2.0, 3.0].iter().enumerate() {
        bytes[4 + 4 * k..8 + 4 * k].copy_from_slice(&v.to_ne_bytes());
    }
    bytes[16..24].copy_from_slice(&(u64::MAX - 1).to_ne_bytes());
    let e = spawn(&mut app, &[("t.move::P", &bytes)]);

    app.update();

    let got = read(&app, e, "t.move::P").unwrap();
    let f = |at: usize| f32::from_ne_bytes(got[at..at + 4].try_into().unwrap());
    assert_eq!((f(0), f(4), f(8), f(12)), (7.5, 1.0, 2.0, 10.0));
    assert_eq!(
        u64::from_ne_bytes(got[16..24].try_into().unwrap()),
        u64::MAX
    );
    assert_eq!(
        u64::from_ne_bytes(got[24..32].try_into().unwrap()),
        e.to_bits()
    );
    assert_eq!(got[32], 1);
}

#[test]
fn write_marked_marks_only_rows_that_were_set() {
    let mut app = app();
    script(
        &mut app,
        "t.mark",
        "",
        r#"
        import { component, system, u32 } from "luna";
        const A = component("t.mark::A", { value: u32 });
        const B = component("t.mark::B", { value: u32 });
        export function load() {
          system({ name: "t.mark.copy", query: { read: [A], writeMarked: [B] }, run(chunk) {
            const a = chunk.read(A), b = chunk.write(B);
            for (let i = 0; i < chunk.len; i++) if (a.value(i) % 2 === 1) b.setValue(i, a.value(i));
          }});
        }
        "#,
    )
    .unwrap();
    let rows: Vec<_> = (0u32..4)
        .map(|v| {
            spawn(
                &mut app,
                &[("t.mark::A", &v.to_ne_bytes()), ("t.mark::B", &[0; 4])],
            )
        })
        .collect();
    let b = id(&app, "t.mark::B");
    let before: Vec<_> = rows
        .iter()
        .map(|&e| app.registry.changed_tick(e, b).unwrap())
        .collect();

    app.update();

    for (v, &e) in rows.iter().enumerate() {
        let moved = app.registry.changed_tick(e, b).unwrap() != before[v];
        assert_eq!(moved, v % 2 == 1, "row {v}");
        let want = if v % 2 == 1 { v as u32 } else { 0 };
        assert_eq!(u32_of(&app, e, "t.mark::B"), Some(want));
    }
}

#[test]
fn sends_land_in_chunk_order() {
    let mut app = app();
    script(
        &mut app,
        "t.send",
        "",
        r#"
        import { channel, component, system, u32 } from "luna";
        const A = component("t.send::A", { value: u32 });
        const Seen = channel("t.send::Seen", { value: u32 }, { capacity: 10000 });
        export function load() {
          system({ name: "t.send.each", query: { read: [A] }, sends: [Seen], run(chunk) {
            const a = chunk.read(A);
            for (let i = 0; i < chunk.len; i++) chunk.send(Seen, { value: a.value(i) });
          }});
        }
        "#,
    )
    .unwrap();
    // More rows than one call takes, so the table arrives in several chunks.
    for v in 0u32..5000 {
        spawn(&mut app, &[("t.send::A", &v.to_ne_bytes())]);
    }
    let ch = app.registry.channel_id("t.send::Seen").unwrap();
    let mut cursor = EventCursor {
        channel: ch,
        next: 0,
    };

    app.update();

    let got: Vec<u32> = app
        .registry
        .read_events(&mut cursor)
        .unwrap()
        .map(|e| u32::from_ne_bytes(e.record[..4].try_into().unwrap()))
        .collect();
    assert_eq!(got, (0..5000).collect::<Vec<_>>());
    assert_ne!(ch, ChannelId(0));
}

#[test]
fn every_send_and_insert_starts_from_the_defaults() {
    let js = r#"
        import { array, channel, component, entity, system, u32 } from "luna";
        const A = component("t.fresh::A", { value: u32 });
        const C = component("t.fresh::C", { a: u32, b: array(u32, 2) }, { default: { a: 1, b: [2, 3] } });
        const Seen = channel("t.fresh::Seen", { a: u32, b: array(u32, 2), who: entity },
          { capacity: 100, default: { a: 1, b: [2, 3] } });
        export function load() {
          system({ name: "t.fresh.each", query: { read: [A] }, sends: [Seen], writes: [C],
            run(chunk) {
              const v = chunk.read(A);
              for (let i = 0; i < chunk.len; i++) {
                const e = chunk.entity(i);
                if (v.value(i) === 0) {
                  chunk.send(Seen, { a: 7, b: [8, 9], who: e });
                  chunk.commands.insert(e, C, { a: 7, b: [8, 9] });
                } else {
                  chunk.send(Seen, {});
                  chunk.commands.insert(e, C, {});
                }
              }
            }});
        }
        "#;
    for backend in backends() {
        let mut app = app();
        with_backend(backend, || script(&mut app, "t.fresh", "", js).unwrap());
        let first = spawn(&mut app, &[("t.fresh::A", &0u32.to_ne_bytes())]);
        let second = spawn(&mut app, &[("t.fresh::A", &1u32.to_ne_bytes())]);
        let ch = app.registry.channel_id("t.fresh::Seen").unwrap();
        let mut cursor = EventCursor {
            channel: ch,
            next: 0,
        };

        app.update();

        let u32s = |b: &[u8]| -> Vec<u32> {
            let words = b
                .chunks(4)
                .map(|w| u32::from_ne_bytes(w.try_into().unwrap()));
            words.collect()
        };
        let sent: Vec<Vec<u32>> = app
            .registry
            .read_events(&mut cursor)
            .unwrap()
            .map(|e| u32s(e.record))
            .collect();
        let who = first.to_bits();
        let (lo, hi) = (who as u32, (who >> 32) as u32);
        assert_eq!(
            sent,
            [vec![7, 8, 9, 0, lo, hi], vec![1, 2, 3, 0, 0, 0]],
            "{backend:?}"
        );
        assert_eq!(u32s(&read(&app, first, "t.fresh::C").unwrap()), [7, 8, 9]);
        assert_eq!(u32s(&read(&app, second, "t.fresh::C").unwrap()), [1, 2, 3]);
    }
}

#[test]
fn commands_spawn_insert_remove_despawn() {
    let mut app = app();
    script(
        &mut app,
        "t.cmd",
        "",
        r#"
        import { component, entity, system, u32 } from "luna";
        const Role = component("t.cmd::Role", { value: u32 });
        const C = component("t.cmd::C", { value: u32 }, { default: { value: 5 } });
        const D = component("t.cmd::D", { value: u32 });
        const Made = component("t.cmd::Made", { e: entity });
        export function load() {
          system({ name: "t.cmd.act", query: { read: [Role] }, writes: [C, D, Made], run(chunk) {
            const r = chunk.read(Role);
            for (let i = 0; i < chunk.len; i++) {
              const e = chunk.entity(i);
              switch (r.value(i)) {
                case 0: chunk.commands.despawn(e); break;
                case 1: chunk.commands.insert(e, C, { value: 7 }); break;
                case 2: chunk.commands.remove(e, D); break;
                case 3: {
                  const made = chunk.commands.spawn([[C, {}], [D, { value: 9 }]]);
                  chunk.commands.insert(e, Made, { e: made });
                }
              }
            }
          }});
        }
        "#,
    )
    .unwrap();
    let e: Vec<_> = (0u32..4)
        .map(|v| {
            spawn(
                &mut app,
                &[("t.cmd::Role", &v.to_ne_bytes()), ("t.cmd::D", &[0; 4])],
            )
        })
        .collect();

    app.update();

    assert!(!app.registry.contains(e[0]));
    assert_eq!(u32_of(&app, e[1], "t.cmd::C"), Some(7));
    assert_eq!(u32_of(&app, e[2], "t.cmd::D"), None);
    let made = read(&app, e[3], "t.cmd::Made").unwrap();
    let made = luna_ecs::Entity::from_bits(u64::from_ne_bytes(made[..8].try_into().unwrap()));
    let made = made.expect("the spawned entity");
    assert_eq!(u32_of(&app, made, "t.cmd::C"), Some(5));
    assert_eq!(u32_of(&app, made, "t.cmd::D"), Some(9));
}

/// `copy` stores `Src`'s fields in `Dst` (never `kept`) and in a record it sends; `mark` stores
/// them negated in `Marked`, through the accessors a marked term keeps.
const NANS: &str = r#"
import { channel, component, f32, f64, system } from "luna";
const Src = component("t.nans::Src", { x: f64, y: f32 });
const Dst = component("t.nans::Dst", { x: f64, y: f32, kept: f32 });
const Marked = component("t.nans::Marked", { x: f64, y: f32 });
const Seen = channel("t.nans::Seen", { x: f64, y: f32 }, { capacity: 10000 });
export function load() {
  system({ name: "t.nans.copy", query: { read: [Src], write: [Dst] }, sends: [Seen], run(chunk) {
    const s = chunk.read(Src), d = chunk.write(Dst);
    for (let i = 0; i < chunk.len; i++) {
      d.setX(i, s.x(i));
      d.setY(i, s.y(i));
      chunk.send(Seen, { x: s.x(i), y: s.y(i) });
    }
  }});
  system({ name: "t.nans.mark", query: { read: [Src], writeMarked: [Marked] }, run(chunk) {
    const s = chunk.read(Src), m = chunk.write(Marked);
    for (let i = 0; i < chunk.len; i++) {
      m.setX(i, -s.x(i));
      m.setY(i, -s.y(i));
    }
  }});
}
"#;

/// A manifest line: the module's bits are the same on every engine.
const PLATFORM: &str = "determinism = \"platform\"\n";

/// The distinct `Dst`s, `Marked`s and sent records, in hex, after a frame of `NANS` (its
/// manifest ending in `extra`) over `rows` entities whose `Src` holds a negative NaN with a
/// payload in each field and whose `Dst` is `dst`.
fn stored_nans(extra: &str, rows: usize, dst: &[u8; 16]) -> [Vec<String>; 3] {
    let mut app = app();
    script(&mut app, "t.nans", extra, NANS).unwrap();
    let mut src = 0xfff8_0000_dead_beef_u64.to_ne_bytes().to_vec();
    src.extend(0xffc0_1234_u32.to_ne_bytes());
    src.extend([0; 4]);
    let parts: [(&str, &[u8]); 3] = [
        ("t.nans::Src", &src),
        ("t.nans::Dst", dst),
        ("t.nans::Marked", &[0; 16]),
    ];
    let entities: Vec<_> = (0..rows).map(|_| spawn(&mut app, &parts)).collect();
    let mut cursor = EventCursor {
        channel: app.registry.channel_id("t.nans::Seen").unwrap(),
        next: 0,
    };

    app.update();

    let of = |c: &str| {
        let all = entities.iter().map(|&e| hex(&read(&app, e, c).unwrap()));
        let mut all: Vec<_> = all.collect();
        all.dedup();
        all
    };
    let sent = app.registry.read_events(&mut cursor).unwrap();
    let mut sent: Vec<_> = sent.map(|e| hex(e.record)).collect();
    assert_eq!(sent.len(), rows);
    sent.dedup();
    [of("t.nans::Dst"), of("t.nans::Marked"), sent]
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|x| format!("{x:02x}")).collect()
}

// The NaN literal, little-endian: an `f64`, then an `f32` and four bytes of zeros.
const NAN_NAN: &str = "000000000000f87f0000c07f00000000";

#[test]
fn a_nan_a_platform_module_stores_is_the_nan_literal_whatever_sign_and_payload_it_had() {
    for backend in backends() {
        with_backend(backend, || {
            // One row runs in a call of rows copied together, 300 in a call over their chunk.
            for rows in [1, 300] {
                let [dst, marked, sent] = stored_nans(PLATFORM, rows, &[0; 16]);
                let on = format!("{rows} rows on {}", backend.name());
                assert_eq!(dst, [NAN_NAN], "{on}");
                assert_eq!(marked, [NAN_NAN], "{on}");
                assert_eq!(sent, [NAN_NAN], "{on}");
            }
        });
    }
}

#[test]
fn a_nan_a_platform_module_does_not_store_keeps_its_sign_and_payload() {
    // Every field holds a NaN that is not the literal before the run; `kept` is never stored.
    let mut held = 0x7ff8_0000_0000_0001_u64.to_ne_bytes().to_vec();
    held.extend(0xffc0_0001_u32.to_ne_bytes());
    held.extend(0x7fc0_1234_u32.to_ne_bytes());
    for backend in backends() {
        with_backend(backend, || {
            for rows in [1, 300] {
                let held = held[..].try_into().unwrap();
                let [dst, marked, sent] = stored_nans(PLATFORM, rows, held);
                let on = format!("{rows} rows on {}", backend.name());
                assert_eq!(dst, ["000000000000f87f0000c07f3412c07f"], "{on}");
                assert_eq!(marked, [NAN_NAN], "{on}");
                assert_eq!(sent, [NAN_NAN], "{on}");
            }
        });
    }
}

#[test]
fn a_nan_stored_in_a_column_has_the_engine_s_bits_in_a_module_neither_platform_nor_compiled() {
    with_backend(Backend::QuickJs, || {
        for rows in [1, 300] {
            let [dst, marked, sent] = stored_nans("", rows, &[0; 16]);
            // QuickJS-NG copies a NaN with its sign and payload, and negates the sign.
            assert_eq!(dst, ["efbeadde0000f8ff3412c0ff00000000"], "{rows} rows");
            assert_eq!(marked, ["efbeadde0000f87f3412c07f00000000"], "{rows} rows");
            // A record's setters store the literal in every module.
            assert_eq!(sent, [NAN_NAN], "{rows} rows");
        }
    });
}

/// `store` writes `Src`'s NaN in one field of each row, a different one from row to row, and
/// infinities and numbers in the others: rows of three `f32`s, rows of two `f64`s, and rows
/// of an `f32`, a `u32` it never stores and an `f64`.
const AMONG: &str = r#"
import { component, f32, f64, system, u32 } from "luna";
const Src = component("t.among::Src", { x: f64 });
const F3 = component("t.among::F3", { x: f32, y: f32, z: f32 });
const D2 = component("t.among::D2", { x: f64, y: f64 });
const Mixed = component("t.among::Mixed", { x: f32, n: u32, y: f64 });
export function load() {
  system({ name: "t.among.store", query: { read: [Src], write: [F3, D2, Mixed] }, run(chunk) {
    const s = chunk.read(Src), f = chunk.write(F3), d = chunk.write(D2), m = chunk.write(Mixed);
    for (let i = 0; i < chunk.len; i++) {
      const k = (i + 2) % 3, nan = s.x(i);
      f.setX(i, k === 0 ? nan : 1);
      f.setY(i, k === 1 ? nan : 2);
      f.setZ(i, k === 2 ? nan : 3);
      d.setX(i, k === 0 ? nan : -Infinity);
      d.setY(i, k === 1 ? nan : 1.5);
      m.setX(i, k === 2 ? nan : Infinity);
      m.setY(i, k === 0 ? nan : -Infinity);
    }
  }});
}
"#;

#[test]
fn a_nan_a_platform_module_stores_among_numbers_and_infinities_is_the_only_float_changed() {
    let f32s = |v: [f32; 3]| v.iter().flat_map(|x| x.to_ne_bytes()).collect::<Vec<u8>>();
    let f64s = |v: [f64; 2]| v.iter().flat_map(|x| x.to_ne_bytes()).collect::<Vec<u8>>();
    for backend in backends() {
        with_backend(backend, || {
            // One row runs in a call of rows copied together, 301 in a call over their chunk:
            // an odd number of `f32`s either way, the last of them the NaN.
            for rows in [1, 301] {
                let mut app = app();
                script(&mut app, "t.among", PLATFORM, AMONG).unwrap();
                let src = 0xfff8_0000_dead_beef_u64.to_ne_bytes();
                // The `u32` holds a NaN's bits.
                let mut mixed = vec![0; 4];
                mixed.extend(0xffc0_1234_u32.to_ne_bytes());
                mixed.extend([0; 8]);
                let parts: [(&str, &[u8]); 4] = [
                    ("t.among::Src", &src),
                    ("t.among::F3", &[0; 12]),
                    ("t.among::D2", &[0; 16]),
                    ("t.among::Mixed", &mixed),
                ];
                let entities: Vec<_> = (0..rows).map(|_| spawn(&mut app, &parts)).collect();

                app.update();

                for (i, &e) in entities.iter().enumerate() {
                    let on = format!("row {i} of {rows} on {}", backend.name());
                    let k = (i + 2) % 3;
                    let pick = |at: usize, other: f64| if k == at { f64::NAN } else { other };
                    let f3 = [pick(0, 1.0), pick(1, 2.0), pick(2, 3.0)].map(|x| x as f32);
                    let d2 = [pick(0, f64::NEG_INFINITY), pick(1, 1.5)];
                    let mut mixed = (pick(2, f64::INFINITY) as f32).to_ne_bytes().to_vec();
                    mixed.extend(0xffc0_1234_u32.to_ne_bytes());
                    mixed.extend(pick(0, f64::NEG_INFINITY).to_ne_bytes());
                    let read = |c: &str| hex(&read(&app, e, c).unwrap());
                    assert_eq!(read("t.among::F3"), hex(&f32s(f3)), "{on}");
                    assert_eq!(read("t.among::D2"), hex(&f64s(d2)), "{on}");
                    assert_eq!(read("t.among::Mixed"), hex(&mixed), "{on}");
                }
            }
        });
    }
}
