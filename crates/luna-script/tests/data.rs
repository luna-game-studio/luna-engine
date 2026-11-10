//! What a chunk reads beyond its query: other entities' components, events and blobs, each
//! checked against the system's declaration.

mod common;

use common::*;
use luna_app::ModuleState;

/// A script whose system sets each looker's `Seen` to the `Hp` of the entity it targets (999
/// when that has none); `reads` is the system's extra reads.
fn looker(reads: &str) -> String {
    format!(
        r#"
        import {{ component, entity, system, u32 }} from "luna";
        const Target = component("t.get::Target", {{ of: entity }});
        const Hp = component("t.get::Hp", {{ value: u32 }});
        const Seen = component("t.get::Seen", {{ value: u32 }});
        export function load() {{
          system({{ name: "t.get.look", query: {{ read: [Target], write: [Seen] }}, reads: [{reads}],
            run(chunk) {{
              const t = chunk.read(Target), s = chunk.write(Seen);
              for (let i = 0; i < chunk.len; i++) {{
                let hp = 999;
                try {{ hp = chunk.get(t.of(i), Hp)?.value ?? 999; }} catch (e) {{ hp = 0; }}
                s.setValue(i, hp);
              }}
            }} }});
        }}
        "#
    )
}

#[test]
fn a_chunk_reads_a_declared_component_of_another_entity() {
    let mut app = app();
    script(&mut app, "t.get", "", &looker("Hp")).unwrap();
    let victim = spawn(&mut app, &[("t.get::Hp", &42u32.to_ne_bytes())]);
    let bare = spawn(&mut app, &[("t.get::Seen", &[0; 4])]);
    let at = |e: luna_ecs::Entity| e.to_bits().to_ne_bytes();
    let a = spawn(
        &mut app,
        &[("t.get::Target", &at(victim)), ("t.get::Seen", &[0; 4])],
    );
    let b = spawn(
        &mut app,
        &[("t.get::Target", &at(bare)), ("t.get::Seen", &[0; 4])],
    );

    app.update();

    assert_eq!(state(&app, "t.get"), Some(ModuleState::Enabled));
    assert_eq!(u32_of(&app, a, "t.get::Seen"), Some(42));
    assert_eq!(u32_of(&app, b, "t.get::Seen"), Some(999));
}

#[test]
fn an_undeclared_read_is_denied_and_faults() {
    let mut app = app();
    script(&mut app, "t.get", "", &looker("")).unwrap();
    let victim = spawn(&mut app, &[("t.get::Hp", &42u32.to_ne_bytes())]);
    spawn(
        &mut app,
        &[
            ("t.get::Target", &victim.to_bits().to_ne_bytes()),
            ("t.get::Seen", &[0; 4]),
        ],
    );

    app.update();

    // The script caught the thrown status; the module faults all the same.
    assert_eq!(state(&app, "t.get"), Some(ModuleState::Faulted));
    let error = error(&mut app, "t.get");
    assert!(error.starts_with("DENIED: "), "{error}");
}

#[test]
fn a_chunk_reads_events_since_its_cursor() {
    let mut app = app();
    script(
        &mut app,
        "t.ev",
        "",
        r#"
        import { channel, component, f64, system, u32 } from "luna";
        const Ping = channel("t.ev::Ping", { value: u32 }, { payloadBytes: 16 });
        const Reader = component("t.ev::Reader", { next: f64, sum: u32, count: u32, last: f64, bytes: u32, again: u32 });
        export function load() {
          system({ name: "t.ev.read", query: { write: [Reader] }, readsEvents: [Ping], run(chunk) {
            const r = chunk.write(Reader);
            for (let i = 0; i < chunk.len; i++) {
              const ev = chunk.events(Ping, r.next(i));
              let sum = r.sum(i), bytes = r.bytes(i), again = r.again(i);
              for (let k = 0; k < ev.len; k++) {
                sum += ev.value(k);
                bytes += ev.payload(k).length;
                if (ev.resimulating(k) || ev.step(k) < 0) again++;
                r.setLast(i, ev.seq(k));
              }
              r.setSum(i, sum); r.setBytes(i, bytes); r.setAgain(i, again);
              r.setCount(i, r.count(i) + ev.len);
              r.setNext(i, ev.next);
            }
          }});
        }
        "#,
    )
    .unwrap();
    let reader = spawn(&mut app, &[("t.ev::Reader", &[0; 32])]);
    let ch = app.registry.channel_id("t.ev::Ping").unwrap();
    let mut send = |v: u32, payload: &[u8]| {
        app.registry
            .send_event(ch, &v.to_ne_bytes(), payload)
            .unwrap();
    };
    send(1, b"ab");
    send(2, b"");
    send(3, b"c");
    let fields = |app: &luna_app::App| {
        let b = read(app, reader, "t.ev::Reader").unwrap();
        let f64_at = |at: usize| f64::from_ne_bytes(b[at..at + 8].try_into().unwrap());
        let u32_at = |at: usize| u32::from_ne_bytes(b[at..at + 4].try_into().unwrap());
        // next @0, sum @8, count @12, last @16, bytes @24, again @28.
        (
            f64_at(0),
            u32_at(8),
            u32_at(12),
            f64_at(16),
            u32_at(24),
            u32_at(28),
        )
    };

    app.update();
    assert_eq!(fields(&app), (3.0, 6, 3, 2.0, 3, 0));

    app.registry
        .send_event(ch, &10u32.to_ne_bytes(), &[])
        .unwrap();
    app.registry
        .send_event(ch, &20u32.to_ne_bytes(), &[])
        .unwrap();
    app.update();
    assert_eq!(fields(&app), (5.0, 36, 5, 4.0, 3, 0));
}

#[test]
fn a_chunk_reads_a_declared_blob() {
    let mut app = app();
    script(
        &mut app,
        "t.blob",
        "",
        r#"
        import { blob, component, system, u32, u8 } from "luna";
        const Notes = blob("t.blob::notes");
        const Len = component("t.blob::Len", { value: u32, first: u8 });
        export function load() {
          system({ name: "t.blob.measure", query: { write: [Len] }, blobReads: [Notes], run(chunk) {
            const l = chunk.write(Len);
            for (let i = 0; i < chunk.len; i++) {
              const b = chunk.blob(chunk.entity(i), Notes);
              l.setValue(i, b ? b.length : 999);
              if (b) l.setFirst(i, b[0]);
            }
          }});
        }
        "#,
    )
    .unwrap();
    let noted = spawn(&mut app, &[("t.blob::Len", &[0; 8])]);
    let bare = spawn(&mut app, &[("t.blob::Len", &[0; 8])]);
    let notes = app.registry.blob_id("t.blob::notes").unwrap();
    app.registry.set_blob(noted, notes, vec![7u8, 8, 9]);

    app.update();

    assert_eq!(state(&app, "t.blob"), Some(ModuleState::Enabled));
    assert_eq!(
        read(&app, noted, "t.blob::Len").unwrap()[..5],
        [3, 0, 0, 0, 7]
    );
    assert_eq!(u32_of(&app, bare, "t.blob::Len"), Some(999));
}

#[test]
fn an_undeclared_blob_or_channel_read_faults() {
    for (name, body) in [
        ("t.noblob", "chunk.blob(chunk.entity(0), N)"),
        ("t.noev", "chunk.events(C, 0)"),
    ] {
        let mut app = app();
        let js = format!(
            r#"
            import {{ blob, channel, component, system, u32 }} from "luna";
            const N = blob("{name}::n");
            const C = channel("{name}::C", {{ value: u32 }});
            const A = component("{name}::A", {{ value: u32 }});
            export function load() {{
              system({{ name: "{name}.run", query: {{ read: [A] }}, run(chunk) {{
                try {{ {body}; }} catch (e) {{}}
              }} }});
            }}
            "#
        );
        script(&mut app, name, "", &js).unwrap();
        spawn(&mut app, &[(format!("{name}::A").as_str(), &[0; 4])]);

        app.update();

        assert_eq!(state(&app, name), Some(ModuleState::Faulted), "{name}");
        let error = error(&mut app, name);
        assert!(error.starts_with("DENIED: "), "{name}: {error}");
    }
}
