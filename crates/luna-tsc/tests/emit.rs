//! The emitted Rust: it builds without a warning, it never converts, indexes or divides the
//! way that panics or saturates, and each TypeScript line is a comment above its statements.

use luna_tsc::{Form, Module, Output};

/// A module that uses every construct T2 compiles: views of every field type, loops with
/// labels, `continue` and `break`, `Math`, helpers, the trampoline, gets, sends, commands, a
/// capability with arguments and a record result, throws, an API entry, and calls that take the
/// context whose arguments call functions that take it too.
const MAIN: &str = r#"import { api, array, bool, capability, channel, component, entity, f32, f64, i16, i64, system, u8, u32, Status } from "luna";
import type { ApiContext, CapabilityContext, Chunk, Entity } from "luna";

const Body = component("t.emit::Body", {
  pos: array(f32, 3), speed: f64, hits: u32, small: u8, tilt: i16, live: bool, owner: entity, big: i64,
}, { default: { speed: 1, pos: [0, 0, 1], big: -5 } });
const Hit = channel("t.emit::Hit", { who: entity, at: f64 });
const LIMIT = 100;

function clampSpeed(v: number, max: number): number {
  if (v > max) return max;
  return v < -max ? -max : v;
}

function clamp(x: number, lo: number, hi: number): number {
  return x < lo ? lo : x > hi ? hi : x;
}

function lerp(a: number, b: number, t: number): number {
  return a + (b - a) * t;
}

function note(x: number): void {
  console.log(x);
}

export function load(): void {
  system({
    name: "t.emit.move", query: { write: [Body] }, sends: [Hit],
    run(chunk: Chunk) {
      const b = chunk.write(Body);
      outer: for (let i = 0; i < chunk.len; i++) {
        const s = clampSpeed(b.speed(i), LIMIT);
        b.setPos(i, 0, Math.fround(b.pos(i, 0) + Math.fround(s * chunk.dt)));
        let n = 0;
        while (n < 3) {
          n++;
          if (n === 2) continue;
          if (b.hits(i) > 1000) break outer;
        }
        do {
          n -= 1;
        } while (n > 0);
        b.setHits(i, (b.hits(i) + 1) >>> 0);
        b.setSmall(i, b.small(i) + 300);
        b.setTilt(i, -b.tilt(i) * 2 | 0);
        b.setLive(i, b.speed(i) === b.speed(i) && !b.live(i));
        const owner = chunk.get(b.owner(i), Body);
        b.setSpeed(i, owner?.speed ?? Math.hypot(s, Math.sin(s)) % 7);
        const per = b.hits(i) / (b.small(i) | 1);
        if (b.live(i)) chunk.send(Hit, { who: chunk.entity(i), at: Math.max(s, per, chunk.step) / (n || 1) });
        b.setSpeed(i, lerp(s, LIMIT, clamp(per, 0, 1)));
        chunk.send(Hit, { who: chunk.entity(i), at: clamp(s, 0, 1) });
        const k = clampSpeed(chunk.get(b.owner(i), Body)?.speed ?? 0, LIMIT);
        note(chunk.get(clamp(b.owner(i), 0, b.owner(i)), Body)?.speed ?? k);
        note(s);
      }
    },
  });

  capability({ id: "t.emit.boost", summary: "Boost.", args: { e: "entity", by: "number", hard: "boolean" } },
    (cx: CapabilityContext, { e, by, hard }: { e: Entity; by: number; hard: boolean }) => {
      const body = cx.registry.get(e, Body);
      if (!body) throw new Status("NOT_FOUND", `no body on ${e}`);
      if (by < 0) throw new RangeError(`boost ${by} below 0 (${hard})`);
      cx.commands.insert(e, Body, { speed: clampSpeed(body.speed + by, LIMIT), live: hard });
      return { speed: body.speed + by, hard };
    });

  capability({ id: "t.emit.adopt", summary: "Adopt.", args: { parent: "entity" } },
    (cx: CapabilityContext, { parent }: { parent: Entity }) => {
      const e = cx.commands.spawn([[Body, { speed: 2, pos: [1, 2, 3] }]]);
      cx.commands.attach(e, parent);
      cx.commands.detach(parent);
      cx.commands.remove(parent, Body);
      cx.commands.despawn(parent);
      return { e };
    });

  api.provide("t.emit.v1", {
    speed(cx: ApiContext, { e }: { e: Entity }) {
      return { v: cx.registry.get(e, Body)?.speed ?? -1 };
    },
  });
}
"#;

fn module(name: &str) -> Module {
    let field = |name: &str, kind: &str| serde_json::json!({ "name": name, "offset": 0, "kind": kind, "count": 1 });
    let table = serde_json::json!({ "api": { "name": "t.emit.v1" }, "functions": [{
        "name": "speed", "thread": "chunk",
        "input": { "name": "t.emit.v1::In", "size": 8, "align": 8, "fields": [field("e", "entity")] },
        "output": { "name": "t.emit.v1::Out", "size": 8, "align": 8, "fields": [field("v", "f64")] },
    }] });
    Module {
        name: name.into(),
        files: vec![("main.ts".into(), MAIN.into())],
        contracts: Vec::new(),
        provides: vec![table],
    }
}

/// Every function but `load` and `note` (it logs) compiled.
fn compiles_all(out: &Output) {
    for e in &out.report.functions {
        let expected = !(e.key.ends_with("#load") || e.key.ends_with("#note"));
        assert_eq!(
            e.form == Form::Compiled,
            expected,
            "{}: {:?} {}",
            e.key,
            e.reason,
            e.detail
        );
    }
}

#[test]
fn emitted_code_compiles_without_warnings() {
    let built = luna_tsc::testing::build(
        &module("t.emit.build"),
        "[module]\nname = \"t.emit.build\"\nversion = \"0.1.0\"\n",
    )
    .unwrap_or_else(|e| panic!("{e}"));
    compiles_all(&built.output);
    assert!(!built.cargo.contains("warning"), "{}", built.cargo);
    assert!(built.library.exists(), "{}", built.library.display());
}

#[test]
fn emitted_code_has_no_unwrap_unchecked_index_saturating_cast_or_integer_division() {
    let out = luna_tsc::compile(&module("t.emit.text")).unwrap();
    compiles_all(&out);
    let rust = &out.rust;
    for banned in [
        ".unwrap(",
        ".expect(",
        "unwrap_unchecked",
        "get_unchecked",
        "unreachable_unchecked",
    ] {
        assert!(!rust.contains(banned), "`{banned}` in {rust}");
    }
    for int in [
        "u8", "u16", "u32", "u64", "u128", "usize", "i8", "i16", "i32", "i64", "i128", "isize",
    ] {
        assert!(
            !rust.contains(&format!(" as {int}")),
            "` as {int}` in {rust}"
        );
    }
    // Division and remainder of integers in TypeScript are of doubles in Rust.
    let step = out
        .function("main.ts#load/system[t.emit.move].run")
        .unwrap();
    assert!(
        step.contains("let l_per: f64 = (f64::from(t0[l_i].hits) / f64::from((rt::to_int32(f64::from(t0[l_i].small)) | (1_i32))));"),
        "{step}"
    );
    assert!(step.contains("% 7.0_f64)"), "{step}");
}

#[test]
fn each_typescript_line_is_a_comment_above_its_statements() {
    let out = luna_tsc::compile(&module("t.emit.lines")).unwrap();
    let step = out
        .function("main.ts#load/system[t.emit.move].run")
        .unwrap();
    // Every line of the body that starts a statement is a comment, in order, each above the
    // Rust it became.
    let body =
        &MAIN[MAIN.find("const b = chunk.write").unwrap()..MAIN.find("note(s);").unwrap() + 8];
    let mut from = 0;
    for line in body.lines().map(str::trim) {
        if line.is_empty() || line.starts_with('}') {
            continue;
        }
        let comment = format!("// {line}\n");
        let at = step[from..]
            .find(&comment)
            .unwrap_or_else(|| panic!("no `{comment}` after {from} in {step}"));
        from += at + comment.len();
    }
    let above = |comment: &str, rust: &str| {
        let c = step.find(comment).unwrap_or_else(|| panic!("no {comment}"));
        let r = step
            .find(rust)
            .unwrap_or_else(|| panic!("no {rust} in {step}"));
        let between = &step[c + comment.len()..r];
        assert!(
            !between.contains("// "),
            "{comment} is not above {rust}: {between}"
        );
    };
    above(
        "// const s = clampSpeed(b.speed(i), LIMIT);",
        "let l_s: f64 = f",
    );
    above("// n -= 1;", "l_n = (l_n - 1.0_f64);");
    above("// b.setHits(i, (b.hits(i) + 1) >>> 0);", "t0[l_i].hits = ");
}
