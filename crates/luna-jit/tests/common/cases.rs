// The cases both lowerings are tested with, included by the test of each with `OTHER` naming
// its form: each compares that form with the emitted Rust built as a library.

/// What a system does with `x` and `y` (the row's numbers) for each operator: its statements.
/// `r` is the written view: `v` an `f64`, `f` an `f32`, `a` `u8`, `b` `i8`, `c` `u16`, `d`
/// `i16`, `g` `u32`, `h` `i32`, `k` a boolean and `e` an entity.
fn body(op: &str) -> String {
    let math = |name: &str, args: &str| format!("r.setV(i, Math.{name}({args}));");
    match op {
        "+" | "-" | "*" | "/" | "%" | "**" | "|" | "&" | "^" | "<<" | ">>" | ">>>" => {
            format!("r.setV(i, x {op} y);")
        }
        "<" | "<=" | ">" | ">=" | "==" | "!=" | "===" | "!==" => {
            format!("r.setV(i, x {op} y ? 1 : 0); r.setK(i, x {op} y);")
        }
        "&&" | "||" => format!("r.setV(i, x {op} y); r.setK(i, x < 1 {op} y > 0);"),
        "?:" => "r.setV(i, x ? y : -y); r.setF(i, x > y ? x : y);".into(),
        "??" => {
            "r.setV(i, chunk.get(here, G)?.v ?? x); r.setF(i, chunk.get(gone, G)?.v ?? y);".into()
        }
        "unary -" => "r.setV(i, -x);".into(),
        "unary +" => "r.setV(i, +x);".into(),
        "!" => "r.setK(i, !x); r.setV(i, !(x < y) ? 1 : 0);".into(),
        "~" => "r.setV(i, ~x);".into(),
        "+=" | "-=" | "*=" | "/=" | "%=" | "**=" | "|=" | "&=" | "^=" | "<<=" | ">>=" | ">>>=" => {
            format!("let t = x; t {op} y; r.setV(i, t);")
        }
        "Math.fround" => "r.setF(i, Math.fround(x)); r.setV(i, Math.fround(x) + y);".into(),
        "Math.min" | "Math.max" | "Math.imul" | "Math.atan2" | "Math.pow" | "Math.hypot" => {
            math(&op[5..], "x, y")
        }
        "Number.isInteger" => "r.setK(i, Number.isInteger(x));".into(),
        "store u8" => "r.setA(i, x);".into(),
        "store i8" => "r.setB(i, x);".into(),
        "store u16" => "r.setC(i, x);".into(),
        "store i16" => "r.setD(i, x);".into(),
        "store u32" => "r.setG(i, x); r.setV(i, x >>> 0);".into(),
        "store i32" => "r.setH(i, x); r.setV(i, x | 0);".into(),
        "store f32" => "r.setF(i, x);".into(),
        "store f64" => "r.setV(i, x);".into(),
        "store bool" => "r.setK(i, x);".into(),
        "store entity" => "r.setE(i, x);".into(),
        "message" => {
            "if (y === -1) throw new RangeError(`row ${i} holds ${x} and ${x > 0}`);".into()
        }
        "argument" => "r.setV(i, minus(x, y)); r.setK(i, less(y, x));".into(),
        op => match op.strip_prefix("Math.") {
            Some(name) => math(name, "x"),
            None => panic!("no system for operator `{op}`"),
        },
    }
}

/// The operations on `f32` operands, which stay in `f32` where one rounding gives the bits.
const F32_OPS: [&str; 5] = ["+", "-", "*", "/", "%"];

/// A module with one system per operator over rows of two numbers, and one per `f32`
/// operation over rows of two `f32`s.
fn operators() -> String {
    let mut source = String::from(
        r#"import { bool, component, entity, f32, f64, i16, i32, i8, singleton, system, u16, u32, u8 } from "luna";
const A = component("t.ops::A", { x: f64, y: f64 });
const F = component("t.ops::F", { x: f32, y: f32 });
const G = component("t.ops::G", { v: f64 });
const R = component("t.ops::R", { v: f64, e: entity, f: f32, g: u32, h: i32, c: u16, d: i16, a: u8, b: i8, k: bool });
function minus(p: number, q: number): number { return p - q; }
function less(p: number, q: number): boolean { return p < q; }
export function load(): void {
  const here = singleton("t.ops.here"), gone = singleton("t.ops.gone");
"#,
    );
    for (k, op) in OPERATORS.iter().enumerate() {
        source += &format!(
            "  system({{ name: \"t.ops.s{k}\", query: {{ read: [A], write: [R] }}, reads: [G], run(chunk) {{\n    \
             const a = chunk.read(A), r = chunk.write(R);\n    \
             for (let i = 0; i < chunk.len; i++) {{ const x = a.x(i), y = a.y(i); {} }}\n  }} }});\n",
            body(op)
        );
    }
    for (k, op) in F32_OPS.iter().enumerate() {
        source += &format!(
            "  system({{ name: \"t.ops.f{k}\", query: {{ read: [F], write: [R] }}, run(chunk) {{\n    \
             const a = chunk.read(F), r = chunk.write(R);\n    \
             for (let i = 0; i < chunk.len; i++) {{ r.setF(i, Math.fround(a.x(i) {op} a.y(i))); r.setV(i, a.x(i) {op} a.y(i)); }}\n  }} }});\n"
        );
    }
    source + "}\n"
}

/// The bytes of `R`'s rows: 40 each.
const R: usize = 40;
/// The component id the systems' `G` is captured as, and the entities `here` and `gone`.
const G: u32 = 9;
const HERE: f64 = 4294967301.0;
const GONE: f64 = 4294967302.0;

/// NaNs no arithmetic gives: quiet and signalling, of both signs, with payloads.
const NANS: [u64; 4] = [
    0x7ff8_0000_0000_0001,
    0xfff8_0000_0000_0000,
    0x7ff0_0000_0000_0001,
    0xfff4_0000_dead_beef,
];

/// A host with `G` on `here` alone, and the captures of `key`.
fn world(forms: &Forms, key: &str) -> World {
    let mut world = World {
        captures: forms.captures(key, |name| match name {
            "here" => HERE,
            "gone" => GONE,
            _ => f64::from(G),
        }),
        ..World::default()
    };
    let here = (HERE as u64, G);
    world.components.insert(here, 1.5f64.to_le_bytes().to_vec());
    world
}

/// Every operator over every pair of edge values (and the `f32` operations), for the operators
/// `only` admits: the other form gives the emitted Rust's status, fault, host calls and bytes.
/// Returns, per system that ran over all rows at once, its name with its operator, its rows of
/// two numbers and the rows it wrote.
pub fn every_operation(only: &dyn Fn(&str) -> bool) -> Vec<(String, Vec<u8>, Vec<u8>)> {
    let forms = forms("t.ops", &operators());
    let mut wrote = Vec::new();
    // Every pair of edge values, and each NaN beside each edge value on either side.
    let edges: Vec<u64> = EDGES.iter().map(|e| edge_value(e).to_bits()).collect();
    let mut pairs: Vec<(u64, u64)> = Vec::new();
    for &x in &edges {
        pairs.extend(edges.iter().map(|&y| (x, y)));
        pairs.extend(NANS.iter().flat_map(|&n| [(x, n), (n, x)]));
    }
    let numbers: Vec<u8> = pairs
        .iter()
        .flat_map(|(x, y)| [x.to_le_bytes(), y.to_le_bytes()])
        .flatten()
        .collect();
    // The same numbers as `f32`s, and `f32` NaNs with payloads.
    let single = |bits: u64| match NANS.iter().position(|n| *n == bits) {
        Some(k) => [0x7fc0_0001u32, 0xffc0_0000, 0x7f80_0001, 0xffa0_beef][k],
        None => (f64::from_bits(bits) as f32).to_bits(),
    };
    let singles: Vec<u8> = pairs
        .iter()
        .flat_map(|(x, y)| [single(*x).to_le_bytes(), single(*y).to_le_bytes()])
        .flatten()
        .collect();
    let rows = pairs.len();
    let mut checked = 0;
    let systems = (0..OPERATORS.len()).map(|k| (format!("s{k}"), OPERATORS[k], &numbers));
    let f32s = (0..F32_OPS.len()).map(|k| (format!("f{k}"), F32_OPS[k], &singles));
    for (name, op, input) in systems.chain(f32s) {
        if !only(op) {
            continue;
        }
        let key = format!("main.ts#load/system[t.ops.{name}].run");
        // A thrown message ends the run: each row alone.
        let step = if op == "message" { 1 } else { rows };
        for start in (0..rows).step_by(step) {
            let size = input.len() / rows;
            let run = |form: Form| {
                let mut world = world(&forms, &key);
                let mut columns = [
                    input[start * size..(start + step) * size].to_vec(),
                    vec![0xaa; step * R],
                ];
                let status = forms.run(form, &key, &mut world, step, &mut columns);
                let [_, written] = columns;
                (status, world.failed, world.log, written)
            };
            let (rust, jit) = (run(Form::Rust), run(OTHER));
            if step == rows {
                wrote.push((format!("{name} {op}"), input.clone(), jit.3.clone()));
            }
            if rust != jit {
                let row = (0..step).find(|r| rust.3[r * R..][..R] != jit.3[r * R..][..R]);
                let (x, y) = pairs[start + row.unwrap_or(0)];
                panic!(
                    "`{op}` of {x:#018x} ({}) and {y:#018x} ({}) differs:\nRust {:?} {:?} {:?}\ntyped tier {:?} {:?} {:?}",
                    f64::from_bits(x),
                    f64::from_bits(y),
                    rust.0,
                    rust.1,
                    row.map(|r| &rust.3[r * R..][..R]),
                    jit.0,
                    jit.1,
                    row.map(|r| &jit.3[r * R..][..R]),
                );
            }
            checked += step;
        }
    }
    assert!(checked > 0 && checked % rows == 0, "{checked} rows");
    wrote
}

/// A module that uses the constructs beside the operators: loops with labels, `continue` and
/// `break`, helpers that take and return records, the trampoline, gets, sends, marks, the
/// chunk's clock, commands, capabilities with arguments and record results, throws and an API
/// entry.
const ALL: &str = r#"import { api, array, bool, capability, channel, component, entity, f32, f64, i16, system, u8, u32, Status } from "luna";
import type { ApiContext, CapabilityContext, Chunk, Entity } from "luna";

const Body = component("t.all::Body", {
  pos: array(f32, 3), speed: f64, hits: u32, small: u8, tilt: i16, live: bool, owner: entity,
}, { default: { speed: 1, pos: [0, 0, 1], live: true } });
const Hit = channel("t.all::Hit", { who: entity, at: f64 });
const LIMIT = 100;

function clampSpeed(v: number, max: number): number {
  if (v > max) return max;
  return v < -max ? -max : v;
}

function clamp(x: number, lo: number, hi: number): number {
  return x < lo ? lo : x > hi ? hi : x;
}

function checked(v: number): number {
  if (v > 5000) throw new RangeError(`speed ${v} is past ${LIMIT * 50}`);
  return v;
}

function pair(a: number, b: boolean) {
  return { sum: a + 1, flag: !b };
}

function total(p: { sum: number; flag: boolean }, k: number): number {
  return p.flag ? p.sum + k : p.sum - k;
}

function note(x: number, on: boolean): void {
  console.log(x, on);
}

export function load(): void {
  system({
    name: "t.all.move", query: { writeMarked: [Body] }, sends: [Hit],
    run(chunk: Chunk) {
      const b = chunk.write(Body);
      outer: for (let i = 0; i < chunk.len; i++) {
        const s = clampSpeed(checked(b.speed(i)), LIMIT);
        b.setPos(i, 0, Math.fround(b.pos(i, 0) + Math.fround(s * chunk.dt)));
        b.setPos(i, 2, b.pos(i, 1) + chunk.step);
        let n = 0;
        while (n < 3) {
          n++;
          if (n === 2) continue;
          if (b.hits(i) > 1000) break outer;
        }
        do {
          n -= 1;
        } while (n > 0);
        for (let k = 0; k < 4; k++) {
          if (k === 1) continue;
          if (k === 3) break;
          n += k;
        }
        b.setHits(i, (b.hits(i) + 1) >>> 0);
        b.setSmall(i, b.small(i) + 300);
        b.setTilt(i, -b.tilt(i) * 2 | 0);
        b.setLive(i, b.speed(i) === b.speed(i) && !b.live(i));
        const owner = chunk.get(b.owner(i), Body);
        b.setSpeed(i, owner?.speed ?? Math.hypot(s, Math.sin(s)) % 7);
        if (!owner) continue;
        const p = pair(owner.speed, owner.live);
        b.setSpeed(i, total(p, n) + total(pair(s, b.live(i)), owner.hits));
        if (b.live(i)) chunk.send(Hit, { who: chunk.entity(i), at: Math.max(s, n, chunk.step) / (n || 1) });
        chunk.send(Hit, { who: owner.owner, at: clamp(s, 0, 1) });
        note(s, owner.live);
      }
    },
  });

  capability({ id: "t.all.boost", summary: "Boost.", args: { e: "entity", by: "number", hard: "boolean" } },
    (cx: CapabilityContext, { e, by, hard }: { e: Entity; by: number; hard: boolean }) => {
      const body = cx.registry.get(e, Body);
      if (!body) throw new Status("NOT_FOUND", `no body on ${e}`);
      if (by < 0) throw new RangeError(`boost ${by} below 0 (${hard})`);
      cx.commands.insert(e, Body, { speed: clampSpeed(body.speed + by, LIMIT), live: hard });
      return { speed: body.speed + by, hard };
    });

  capability({ id: "t.all.adopt", summary: "Adopt.", args: { parent: "entity" } },
    (cx: CapabilityContext, { parent }: { parent: Entity }) => {
      const e = cx.commands.spawn([[Body, { speed: 2, pos: [1, 2, 3] }], [Body, { hits: parent }]]);
      cx.commands.attach(e, parent);
      cx.commands.detach(parent);
      cx.commands.remove(parent, Body);
      cx.commands.despawn(parent);
      return { e };
    });

  capability({ id: "t.all.body", summary: "A body.", args: { e: "entity" } },
    (cx: CapabilityContext, { e }: { e: Entity }) => {
      const body = cx.registry.get(e, Body);
      if (!body) throw new Status("NOT_FOUND", `no body on ${e}`);
      return { speed: body.speed, hits: body.hits, live: body.live, owner: body.owner };
    });

  api.provide("t.all.v1", {
    speed(cx: ApiContext, { e }: { e: Entity }) {
      return { v: cx.registry.get(e, Body)?.speed ?? -1 };
    },
  });
}
"#;

/// The bytes of a `Body`: 48, with its fields where a C struct has them.
fn row(
    pos: [f32; 3],
    speed: f64,
    hits: u32,
    small: u8,
    tilt: i16,
    live: u8,
    owner: u64,
) -> Vec<u8> {
    let mut b = Vec::new();
    pos.iter().for_each(|p| b.extend(p.to_le_bytes()));
    b.extend([0x55; 4]);
    b.extend(speed.to_le_bytes());
    b.extend(hits.to_le_bytes());
    b.extend([small, 0x55]);
    b.extend(tilt.to_le_bytes());
    b.extend([live, 0x55, 0x55, 0x55, 0x55, 0x55, 0x55, 0x55]);
    b.extend(owner.to_le_bytes());
    b
}

fn all() -> Forms {
    let field = |name: &str, kind: &str| serde_json::json!({ "name": name, "offset": 0, "kind": kind, "count": 1 });
    let table = serde_json::json!({ "api": { "name": "t.all.v1" }, "functions": [{
        "name": "speed", "thread": "chunk",
        "input": { "name": "t.all.v1::In", "size": 8, "align": 8, "fields": [field("e", "entity")] },
        "output": { "name": "t.all.v1::Out", "size": 8, "align": 8, "fields": [field("v", "f64")] },
    }] });
    forms_providing("t.all", ALL, vec![table])
}

/// The component id `Body` is captured as, the channel id of `Hit`, and an entity with a body.
const BODY: u32 = 48;
const HIT: u32 = 3;
const OWNER: u64 = 1 << 32 | 9;

/// A host where `OWNER` has a body, with the captures of `key`.
fn all_world(forms: &Forms, key: &str) -> World {
    let mut world = World {
        captures: forms.captures(key, |name| match name {
            "Body" => f64::from(BODY),
            "Hit" => f64::from(HIT),
            "LIMIT" => 100.0,
            other => panic!("`{key}` captures `{other}`"),
        }),
        ..World::default()
    };
    let owned = row([1.5, -2.0, 0.25], 41.5, 7, 200, -3, 2, OWNER);
    world.components.insert((OWNER, BODY), owned);
    world
}

/// The result of a call in both forms, which must be the same: its status or encoded result,
/// the fault it reported and what the host saw.
fn both(run: impl Fn(Form) -> (Result<Vec<u8>, i32>, World)) -> (Result<Vec<u8>, i32>, World) {
    let (rust, jit) = (run(Form::Rust), run(OTHER));
    assert_eq!(rust.0, jit.0);
    assert_eq!(rust.1.failed, jit.1.failed);
    assert_eq!(rust.1.log, jit.1.log);
    jit
}

/// A capability's arguments: the context's slot, then each value.
fn args(numbers: &[f64], flags: &[bool]) -> Vec<u8> {
    let mut a = 0u32.to_le_bytes().to_vec();
    numbers.iter().for_each(|n| a.extend(n.to_le_bytes()));
    a.extend(flags.iter().map(|f| u8::from(*f)));
    a
}

const MOVE: &str = "main.ts#load/system[t.all.move].run";

/// Runs `move` over `rows` in both forms: the rows after, with the status and the host.
fn moved(forms: &Forms, rows: &[Vec<u8>]) -> (Vec<u8>, i32, World) {
    let run = |form: Form| {
        let mut world = all_world(forms, MOVE);
        let mut columns = [rows.concat()];
        let status = forms.run(form, MOVE, &mut world, rows.len(), &mut columns);
        let [after] = columns;
        (after, status, world)
    };
    let (rust, jit) = (run(Form::Rust), run(OTHER));
    assert_eq!(rust.0, jit.0);
    assert_eq!(rust.1, jit.1);
    assert_eq!(rust.2.failed, jit.2.failed);
    assert_eq!(rust.2.log, jit.2.log);
    jit
}

pub fn every_construct() {
    let forms = all();
    let rows = [
        row([0.5, 1.0, 2.0], 3.25, 4, 250, -7, 0, OWNER),
        row(
            [f32::NAN, -0.0, 1e30],
            -250.0,
            5,
            0,
            i16::MIN,
            1,
            1 << 32 | 2,
        ),
        row([1.0, 2.0, 3.0], f64::NAN, 999, 77, 12, 9, OWNER),
        row([0.0; 3], 99.5, 5000, 1, 1, 1, OWNER),
        row([9.0; 3], 1.0, 0, 0, 0, 0, OWNER),
    ];
    let (after, status, world) = moved(&forms, &rows);
    assert_eq!(status, 0, "{:?}", world.failed);
    assert_ne!(after, rows.concat());
    // The second row's owner has no body and the fourth row leaves the loop: the first and
    // third send (twice when live) and call the interpreted function.
    let sends = world
        .log
        .iter()
        .filter(|l| l.starts_with("send 3 "))
        .count();
    let scripts = world
        .log
        .iter()
        .filter(|l| l.starts_with("script "))
        .count();
    assert_eq!((sends, scripts), (3, 2), "{:#?}", world.log);

    let boost = "main.ts#load/capability[t.all.boost]";
    let owner = OWNER as f64;
    let call = |key: &'static str, a: Vec<u8>| {
        both(|form| {
            let mut world = all_world(&forms, key);
            let r = forms.call(form, key, &mut world, &a);
            (r, world)
        })
    };
    let (r, world) = call(boost, args(&[owner, 2.5], &[true]));
    let mut expected = 44.0f64.to_le_bytes().to_vec();
    expected.push(1);
    assert_eq!(r, Ok(expected));
    assert_eq!(world.log.len(), 1, "{:?}", world.log);
    let (r, world) = call("main.ts#load/capability[t.all.adopt]", args(&[owner], &[]));
    assert_eq!(r.map(|b| b.len()), Ok(8));
    assert_eq!(world.log.len(), 5, "{:?}", world.log);
    let (r, _) = call("main.ts#load/capability[t.all.body]", args(&[owner], &[]));
    let mut expected = 41.5f64.to_le_bytes().to_vec();
    expected.extend(7f64.to_le_bytes());
    expected.push(1);
    expected.extend(owner.to_le_bytes());
    assert_eq!(r, Ok(expected));
    // An entry takes its input's bytes and gives its output's.
    let speed = "main.ts#load/api[t.all.v1].speed";
    let mut input = 0u32.to_le_bytes().to_vec();
    input.extend(OWNER.to_le_bytes());
    let (r, _) = call(speed, input.clone());
    assert_eq!(r, Ok(41.5f64.to_le_bytes().to_vec()));
    input[4] ^= 1;
    let (r, _) = call(speed, input);
    assert_eq!(r, Ok((-1f64).to_le_bytes().to_vec()));
    // Arguments shorter than the parameters are refused before anything runs.
    let (r, world) = call(boost, args(&[owner], &[]));
    assert_eq!((r, world.failed), (Err(luna_abi::status::INVALID), None));
}

pub fn fault_sites() {
    let forms = all();
    let description: serde_json::Value = serde_json::from_str(&forms.typed.description).unwrap();
    // The function a fault's site is in.
    let site = |world: &World| {
        let (_, site, _) = world.failed.clone().expect("a fault");
        description["sites"][site as usize][0]
            .as_str()
            .unwrap()
            .to_string()
    };
    let panic = luna_abi::status::PANIC;
    // A throw in a helper a system calls, at the second row: the first row is written.
    let rows = [
        row([0.5, 1.0, 2.0], 3.25, 4, 250, -7, 0, OWNER),
        row([0.5, 1.0, 2.0], 6000.0, 4, 250, -7, 0, OWNER),
        row([0.5, 1.0, 2.0], 3.25, 4, 250, -7, 0, OWNER),
    ];
    let (after, status, world) = moved(&forms, &rows);
    assert_eq!(status, panic);
    let message = "RangeError: speed 6000 is past 5000".to_string();
    assert_eq!(
        world.failed.as_ref().map(|f| (f.0, &f.2)),
        Some((panic, &message))
    );
    assert_eq!(site(&world), "main.ts#checked");
    assert_ne!(after[..48], rows[0][..]);
    assert_eq!(after[48..], rows[1..].concat()[..]);

    let boost = "main.ts#load/capability[t.all.boost]";
    let call = |a: Vec<u8>| {
        both(|form| {
            let mut world = all_world(&forms, boost);
            let r = forms.call(form, boost, &mut world, &a);
            (r, world)
        })
    };
    let owner = OWNER as f64;
    // A thrown status is the call's status, with its message.
    let (r, world) = call(args(&[5.0, 1.0], &[false]));
    let not_found = luna_abi::status::NOT_FOUND;
    assert_eq!(r, Err(not_found));
    assert_eq!(
        world.failed.as_ref().map(|f| (f.0, f.2.as_str())),
        Some((not_found, "no body on 5"))
    );
    assert_eq!(site(&world), boost);
    // Any other throw faults the module, with its message and its booleans as words.
    let (r, world) = call(args(&[owner, -0.5], &[true]));
    assert_eq!(r, Err(panic));
    let thrown = world.failed.as_ref().map(|f| f.2.as_str());
    assert_eq!(thrown, Some("RangeError: boost -0.5 below 0 (true)"));
    // A number that is no entity fails the host call it is passed to.
    let (r, world) = call(args(&[2.5, 1.0], &[false]));
    assert_eq!(r, Err(luna_abi::status::INVALID));
    assert_eq!(
        world.failed.as_ref().map(|f| f.2.as_str()),
        Some("2.5 is not an entity")
    );
    // A host call the host refuses fails with its status, and the host keeps the reason.
    let mut world = all_world(&forms, boost);
    world.components.insert((REFUSED, BODY), rows[0].clone());
    let refused = both(|form| {
        let mut world = world.clone();
        let r = forms.call(
            form,
            boost,
            &mut world,
            &args(&[REFUSED as f64, 1.0], &[false]),
        );
        (r, world)
    });
    assert_eq!(refused.0, Err(luna_abi::status::DENIED));
    let denied = refused.1.failed.as_ref().map(|f| (f.0, f.2.as_str()));
    assert_eq!(denied, Some((luna_abi::status::DENIED, "")));
    assert_eq!(site(&refused.1), boost);
}

/// Objects of the call's heap written through another name, object spread,
/// arrays and their methods at edge indices, maps walked while they change, a record's array
/// field, a helper that takes an array, results that hold arrays, and a system that reads a
/// channel's events from a module cell and inserts what a map gathered.
const HEAP: &str = r#"import { array, bool, capability, channel, component, entity, f32, symbol, system, u32 } from "luna";
import type { CapabilityContext, Chunk, Entity } from "luna";

export const Health = component("t.heap::Health", { current: f32, max: f32 });
export const Gun = component("t.heap::Gun", {
  range: f32, cooldown: f32, target: entity, shots: u32, on: bool, ids: array(u32, 3),
}, { default: { range: 20 } });
export const Zone = component("t.heap::Zone", { count: u32, entities: array(entity, 4) });
export const Hit = channel("t.heap::Hit", { target: entity, amount: f32, parts: array(u32, 2) });

/** The elements of `a` in order, as one number: NaN counts as 77 and -0 as 0.5. */
function sum(a: number[]): number {
  let s = 0;
  for (const v of a) s = s * 31 + (v === v ? (v === 0 && 1 / v < 0 ? 0.5 : v) : 77);
  return s;
}

/** Adds `x` to `a`: its new length. */
function grow(a: number[], x: number): number {
  a.push(x);
  return a.length;
}

export function load(): void {
  const tag = symbol("t.heap.tag");
  let seen = 0;
  capability({ id: "t.heap.edges", effects: "read_only", summary: "Array methods at edge `i` and `j`.",
    args: { i: "integer", j: "integer" } },
    (cx: CapabilityContext, { i: ki, j: kj }: { i: number; j: number }) => {
    const edges = [0, -0, 1, 2, 3, -1, -2, 2.5, -7.5, 99, -99, NaN, Infinity, -Infinity];
    const i = edges[ki] ?? 0, j = edges[kj] ?? 0;
    const a = [1, NaN, -0, 2, 2];
    const sliced = a.slice(i, j), tail = a.slice(i);
    const index = a.indexOf(2, i), nan = a.indexOf(NaN), has = a.includes(NaN, i) ? 1 : 0;
    const zero = a.includes(0) ? 1 : 0;
    const removed = a.splice(i, j, 9, 8);
    const b = new Array(4).fill(i);
    const length = b.push(7);
    const popped = b.pop() ?? -1;
    b.fill(5, i, j);
    const c = [1, 2, 3];
    const cut = c.splice(i);
    const empty: number[] = [];
    const none = empty.pop() ?? -5;
    empty.push(i);
    let n = 0;
    if (n < c.length) c[n++] = 6;
    return {
      sliced: sum(sliced), tail: sum(tail), index, nan, has, zero, removed: sum(removed),
      a: sum(a), b: sum(b), length, popped, c: sum(c), cut: sum(cut), none, n,
      first: a[0] ?? -1, at: a[i] ?? -1, empty: sum(empty), grown: grow(c, i),
    };
  });
  capability({ id: "t.heap.past", effects: "read_only", summary: "Writes past the end.",
    args: { i: "integer" } }, (cx: CapabilityContext, { i }: { i: number }) => {
    const known = new Map<number, number>();
    known.set(1, 5);
    const a = [known.get(1), known.get(2)];
    a[i] = 3;
    a[i + 2] = 4;
    let seen = 0, holes = 0;
    for (const v of a) {
      if (v === undefined) {
        holes++;
        continue;
      }
      seen += v;
    }
    return { length: a.length, seen, holes, last: a[a.length - 1] ?? -1, at: a.indexOf(4),
      has: a.includes(3) ? 1 : 0, popped: a.pop() ?? -1 };
  });
  capability({ id: "t.heap.length", effects: "read_only", summary: "An array of `n` zeros.",
    args: { n: "number" } }, (cx: CapabilityContext, { n }: { n: number }) => {
    return { length: new Array(n).fill(0).length };
  });
  capability({ id: "t.heap.walk", effects: "read_only", summary: "Walks a map that changes.",
    args: { gone: "integer", added: "integer" } },
    (cx: CapabilityContext, { gone, added }: { gone: number; added: number }) => {
    const m = new Map<number, number>();
    for (let k = 0; k < 5; k++) m.set(k, k * k);
    m.set(NaN, 50);
    m.set(-0, 60);
    let order = 0, steps = 0;
    for (const [k, v] of m) {
      order = order * 13 + (k === k ? k : 11) + v;
      if (steps === 1) {
        m.delete(gone);
        m.set(added, 7);
      }
      steps++;
      if (steps > 20) break;
    }
    const flags = new Map<boolean, number>();
    flags.set(true, 1);
    flags.set(false, 2);
    flags.set(true, 3);
    return {
      order, steps, size: m.size, zero: m.get(0) ?? -1, nan: m.get(NaN) ?? -1,
      has: m.has(gone) ? 1 : 0, missing: m.get(77) ?? -1, deleted: m.delete(77) ? 1 : 0,
      flag: flags.get(true) ?? -1, flags: flags.size,
    };
  });
  capability({ id: "t.heap.hit", effects: "mutating", summary: "Hits `a`, `b` and `a` again.",
    args: { a: "entity", b: "entity", amount: "number" } },
    (cx: CapabilityContext, { a, b, amount }: { a: Entity; b: Entity; amount: number }) => {
    const hurt = new Map<Entity, { current: number; max: number }>();
    let hits = 0;
    for (const target of [a, b, a]) {
      const h = hurt.get(target) ?? cx.registry.get(target, Health);
      if (!h) continue;
      hurt.set(target, h);
      h.current = Math.max(0, Math.fround(h.current - amount));
      hits++;
    }
    for (const [target, h] of hurt) cx.commands.insert(target, Health, h);
    return { hits, hurt: hurt.size };
  });
  capability({ id: "t.heap.spread", effects: "mutating", summary: "Sets the cooldown of `e`.",
    args: { e: "entity", cooldown: "number" } },
    (cx: CapabilityContext, { e, cooldown }: { e: Entity; cooldown: number }) => {
    const t = cx.registry.get(e, Gun);
    if (!t) return { shots: -1, range: 0, at: 0, ids: 0 };
    cx.commands.insert(e, Gun, { ...t, cooldown });
    const copy = { ...t, shots: t.shots + 1 };
    return { shots: copy.shots, range: copy.range, at: t.ids[1] ?? -1, ids: t.ids.length };
  });
  capability({ id: "t.heap.list", effects: "read_only", summary: "Results that hold arrays.",
    args: { n: "integer" } }, (cx: CapabilityContext, { n }: { n: number }) => {
    const xs: number[] = [];
    for (let k = 0; k < n; k++) xs.push(k * 1.5);
    const flags = [n > 2, n > 4];
    return { n, xs, flags, tag };
  });
  system({ name: "t.heap.track", query: { read: [Health] }, reads: [Zone], writes: [Zone],
    readsEvents: [Hit],
    run(chunk: Chunk) {
      const ev = chunk.events(Hit, seen);
      seen = ev.next;
      const changed = new Map<Entity, { count: number; entities: Entity[] }>();
      for (let i = 0; i < ev.len; i++) {
        if (ev.step(i) !== chunk.step) continue;
        const zone = ev.target(i), other = ev.parts(i, 0) + ev.amount(i) + ev.seq(i);
        const set = changed.get(zone) ?? chunk.get(zone, Zone)
          ?? { count: 0, entities: new Array(4).fill(0) };
        changed.set(zone, set);
        const at = set.entities.slice(0, set.count).indexOf(other);
        if (at >= 0 || ev.resimulating(i)) {
          if (at >= 0) set.entities.splice(at, 1);
          set.entities.push(0);
          set.count--;
          continue;
        }
        if (set.count < set.entities.length) set.entities[set.count++] = other;
      }
      for (const [zone, set] of changed) chunk.commands.insert(zone, Zone, set);
    },
  });
}
"#;

/// The component ids `Health`, `Gun` and `Zone` are captured as (their layouts' sizes), the
/// channel id of `Hit`, and the number `tag` is.
const HEALTH: u32 = 8;
const GUN: u32 = 48;
const ZONE: u32 = 40;
const HIT_ID: u32 = 5;
const TAG: f64 = 4242.0;

fn heap_world(forms: &Forms, key: &str) -> World {
    World {
        captures: forms.captures(key, |name| match name {
            "Health" => f64::from(HEALTH),
            "Gun" => f64::from(GUN),
            "Zone" => f64::from(ZONE),
            "Hit" => f64::from(HIT_ID),
            "tag" => TAG,
            other => panic!("`{key}` captures `{other}`"),
        }),
        cells: vec![0.0],
        ..World::default()
    }
}

/// Each capability of `HEAP` called with `args` in both forms, and its system run over one row
/// with the events `events` from cell 0 at `seen`: everything each run gave and left.
pub fn heap_operations() {
    let forms = forms("t.heap", HEAP);
    let call = |id: &str, numbers: &[f64], world: &World| {
        let key = format!("main.ts#load/capability[t.heap.{id}]");
        both(|form| {
            let mut w = world.clone();
            w.captures = heap_world(&forms, &key).captures;
            let r = forms.call(form, &key, &mut w, &args(numbers, &[]));
            (r, w)
        })
        .0
    };
    let none = World::default();
    // Every pair of edge positions.
    for i in 0..14 {
        for j in 0..14 {
            call("edges", &[f64::from(i), f64::from(j)], &none).unwrap();
        }
    }
    // `[1, NaN, -0, 2, 2]` at 1 and 2: `indexOf(2, 1)` is 3, NaN is found by `includes` only.
    let one = call("edges", &[2.0, 3.0], &none).unwrap();
    let at = |k: usize| f64::from_le_bytes(one[8 * k..8 * k + 8].try_into().unwrap());
    assert_eq!((at(2), at(3), at(4), at(5)), (3.0, -1.0, 1.0, 1.0));
    for i in [0.0, 1.0, 2.0, 3.0, 7.0] {
        call("past", &[i], &none).unwrap();
    }
    // A length that is no array length throws, one past the limit faults, and nothing else
    // does.
    for n in [3.0, 0.0, -1.0, 1.5, 4294967296.0, 16777217.0] {
        let _ = call("length", &[n], &none);
    }
    let fault = call("length", &[-1.0], &none);
    assert_eq!(fault, Err(luna_abi::status::PANIC));
    for gone in 0..6 {
        for added in [0.0, 2.0, 4.0, 9.0] {
            call("walk", &[f64::from(gone), added], &none).unwrap();
        }
    }
    // Health is read once per entity and written to the map's one record.
    let (a, b, missing) = (1u64 << 32 | 3, 1u64 << 32 | 4, 1u64 << 32 | 5);
    let mut hosted = World::default();
    let health = |c: f32, m: f32| [c.to_le_bytes(), m.to_le_bytes()].concat();
    hosted.components.insert((a, HEALTH), health(10.0, 10.0));
    hosted.components.insert((b, HEALTH), health(2.5, 10.0));
    let hit = call("hit", &[a as f64, b as f64, 3.1], &hosted).unwrap();
    assert_eq!(hit[..8], 3f64.to_le_bytes());
    call("hit", &[missing as f64, b as f64, 3.1], &hosted).unwrap();
    let mut gun = Vec::new();
    gun.extend(7.5f32.to_le_bytes());
    gun.extend(f32::from_bits(0x7fc1_2345).to_le_bytes());
    gun.extend((1u64 << 32 | 9).to_le_bytes());
    gun.extend(41u32.to_le_bytes());
    gun.extend([7, 0, 0, 0]);
    for id in [5u32, 6, 7, 0] {
        gun.extend(id.to_le_bytes());
    }
    hosted.components.insert((a, GUN), gun);
    let spread = call("spread", &[a as f64, 0.25], &hosted).unwrap();
    assert_eq!(spread[..8], 42f64.to_le_bytes());
    call("spread", &[missing as f64, 0.25], &hosted).unwrap();
    // A result's arrays cross as their lengths and elements.
    for n in [0.0, 3.0, 5.0] {
        let list = call("list", &[n], &none).unwrap();
        let len = 8 + 4 + 8 * n as usize + 4 + 2 + 8;
        assert_eq!(list.len(), len, "{list:?}");
    }

    // The system: two zones, events of this step and an earlier one, one resimulating, and
    // the cell where the last run stopped reading.
    let track = "main.ts#load/system[t.heap.track].run";
    let (z1, z2) = (1u64 << 32 | 11, 1u64 << 32 | 12);
    let event = |zone: u64, amount: f32, first: u32| {
        let mut r = zone.to_le_bytes().to_vec();
        r.extend(amount.to_le_bytes());
        r.extend(first.to_le_bytes());
        r.extend(9u32.to_le_bytes());
        r.extend([0; 4]);
        r
    };
    let mut zone = 2u32.to_le_bytes().to_vec();
    zone.extend([0; 4]);
    for e in [100u64, 21, 0, 0] {
        zone.extend(e.to_le_bytes());
    }
    let events = vec![
        (3, 7, false, event(z1, 0.5, 1)),
        (4, 7, false, event(z2, 1.0, 2)),
        (5, 6, false, event(z1, 2.0, 3)),
        (6, 7, false, event(z1, 0.5, 1)),
        (7, 7, true, event(z2, 1.0, 5)),
        (8, 7, false, event(z2, 9.0, 12)),
        (9, 7, false, event(z1, 0.25, 4)),
        (10, 7, false, event(z1, 0.25, 5)),
        (11, 7, false, event(z1, 0.25, 6)),
    ];
    let ran = |from: f64| {
        let run = |form: Form| {
            let mut world = heap_world(&forms, track);
            world.cells = vec![from];
            world.events = events.clone();
            world.components.insert((z2, ZONE), zone.clone());
            let mut columns = [health(1.0, 1.0)];
            let status = forms.run(form, track, &mut world, 1, &mut columns);
            (status, world.failed, world.log, world.cells)
        };
        let (rust, jit) = (run(Form::Rust), run(OTHER));
        assert_eq!(rust, jit, "from {from}");
        jit
    };
    let (status, failed, log, cells) = ran(0.0);
    assert_eq!((status, failed), (0, None));
    assert_eq!(cells, [12.0]);
    assert_eq!(log.len(), 2, "{log:?}");
    assert_eq!(ran(6.0).3, [12.0]);
    // A cursor that is no whole number faults where the events are read.
    let (status, failed, ..) = ran(1.5);
    assert_eq!(status, luna_abi::status::INVALID);
    assert!(failed.is_some_and(|f| f.2.contains("1.5 is not an event cursor")));
}

/// `try` with `catch` and `finally` around throws of every kind, a `return` and a rethrow.
const TRY: &str = r#"import { capability, Status } from "luna";
import type { CapabilityContext } from "luna";

let finals = 0;

function risky(mode: number): number {
  if (mode === 1) throw new RangeError(`mode ${mode}`);
  if (mode === 2) throw new Status("NOT_FOUND", "nothing there");
  if (mode === 4) throw new Error("boom");
  if (mode === 5) throw new Error(`mode ${quiet(mode)}`);
  return mode * 2;
}

function quiet(mode: number): number {
  try {
    throw new Error("swallowed");
  } catch {
    return mode + 2;
  }
}

function last(k: number): number {
  let n = 0;
  for (let i = 0; i < 3; i++) {
    try {
      if (i === k) throw new RangeError("y");
      n += 1;
    } finally {
      n += 10;
      continue;
    }
  }
  return n;
}

export function load(): void {
  capability({ id: "t.try.run", effects: "read_only", summary: "Runs a mode.",
    args: { mode: "integer" } },
    (cx: CapabilityContext, { mode }: { mode: number }) => {
    let log = 0, value = -1;
    try {
      value = risky(mode);
      log = log * 10 + 1;
      if (mode === 3) return { log, value: 100, inner: 0, last: last(mode) };
    } catch (e) {
      log = log * 10 + 2;
      if (mode !== 1) throw e;
    } finally {
      log = log * 10 + 3;
      finals++;
    }
    let inner = 0;
    for (let k = 0; k < 3; k++) {
      try {
        try {
          inner += risky(k);
        } finally {
          inner += 100;
        }
      } catch {
        inner += 1000;
      }
    }
    try {
      risky(1);
    } catch (e) {
      try {
        inner += 0.5;
        throw e;
      } catch {
        inner += 0.25;
      } finally {
        finals++;
      }
    }
    return { log, value, inner, last: last(mode) };
  });
  capability({ id: "t.try.finals", effects: "read_only", summary: "How many finally blocks ran." },
    (cx: CapabilityContext) => ({ finals }));
}
"#;

/// Each mode of `t.try.run` in both forms, with the module's cell of finished `finally`
/// blocks: what each call gave, its fault and the cell after.
/// `return`, `break` and `continue` inside a `try` in a map's walk, with a `finally` that
/// overrides them: the walks around go on.
const WALKS: &str = r#"import { capability } from "luna";
import type { CapabilityContext } from "luna";

function three(): Map<number, number> {
  const m = new Map<number, number>();
  m.set(1, 1);
  m.set(2, 2);
  m.set(3, 4);
  return m;
}

function cont(stop: number): number {
  const m = three();
  let n = 0;
  for (const [k, v] of m) {
    try {
      if (k === stop) return -1;
      n += v;
    } finally {
      continue;
    }
  }
  return n;
}

function caught(stop: number): number {
  const m = three();
  let n = 0;
  for (let j = 0; j < 2; j++) {
    for (const [k, v] of m) {
      try {
        if (k === stop) throw new RangeError("r");
        n += v;
      } catch {
        if (j === 0) return -5;
      } finally {
        continue;
      }
    }
  }
  return n;
}

function broken(stop: number): number {
  const m = three();
  let n = 0;
  for (const [k, v] of m) {
    for (let j = 0; j < 2; j++) {
      try {
        if (k === stop) return -1;
        n += v;
      } finally {
        break;
      }
    }
    n += 100;
  }
  return n;
}

function inner(stop: number): number {
  const m = three();
  let n = 0;
  for (const [k, v] of m) {
    try {
      for (const [k2, v2] of m) {
        if (k2 === stop) throw new RangeError("x");
        n += v2;
      }
    } catch {
      n += 1000;
    }
    n += k * 10;
  }
  return n;
}

export function load(): void {
  capability({ id: "t.walk.cont", effects: "read_only", summary: "Test.", args: { n: "integer" } },
    (cx: CapabilityContext, { n }: { n: number }) => ({ v: cont(n) }));
  capability({ id: "t.walk.caught", effects: "read_only", summary: "Test.", args: { n: "integer" } },
    (cx: CapabilityContext, { n }: { n: number }) => ({ v: caught(n) }));
  capability({ id: "t.walk.broken", effects: "read_only", summary: "Test.", args: { n: "integer" } },
    (cx: CapabilityContext, { n }: { n: number }) => ({ v: broken(n) }));
  capability({ id: "t.walk.inner", effects: "read_only", summary: "Test.", args: { n: "integer" } },
    (cx: CapabilityContext, { n }: { n: number }) => ({ v: inner(n) }));
}
"#;

/// What each of `WALKS`' capabilities gives in both forms for each of `stops`.
fn walked(stops: &[f64]) -> Vec<(String, f64, f64)> {
    let forms = forms("t.walk", WALKS);
    let mut out = Vec::new();
    for id in ["cont", "caught", "broken", "inner"] {
        let key = format!("main.ts#load/capability[t.walk.{id}]");
        for &stop in stops {
            let (r, _) = both(|form| {
                let mut world = World::default();
                let r = forms.call(form, &key, &mut world, &args(&[stop], &[]));
                (r, world)
            });
            let v = f64::from_le_bytes(r.unwrap()[..8].try_into().unwrap());
            out.push((id.to_string(), stop, v));
        }
    }
    out
}

pub fn try_paths() {
    let forms = forms("t.try", TRY);
    let run = "main.ts#load/capability[t.try.run]";
    let mut finals = vec![0.0];
    let mut out = Vec::new();
    for mode in [0.0, 1.0, 3.0, 2.0, 4.0, 5.0] {
        let ran = both(|form| {
            let mut world = World {
                cells: finals.clone(),
                ..World::default()
            };
            let r = forms.call(form, run, &mut world, &args(&[mode], &[]));
            (r, world)
        });
        assert_eq!(ran.1.cells.len(), 1);
        finals = ran.1.cells.clone();
        out.push((ran.0, ran.1.failed, finals[0]));
    }
    let numbers = |v: &[f64]| v.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>();
    // `finally` runs on the way out of a block that ends, throws or returns.
    assert_eq!(out[0], (Ok(numbers(&[13.0, 0.0, 2300.75, 32.0])), None, 2.0));
    assert_eq!(out[1], (Ok(numbers(&[23.0, -1.0, 2300.75, 32.0])), None, 4.0));
    assert_eq!(out[2], (Ok(numbers(&[1.0, 100.0, 0.0, 33.0])), None, 5.0));
    // A status thrown again is the call's status; any other error thrown again faults where
    // it was first thrown.
    let not_found = luna_abi::status::NOT_FOUND;
    assert_eq!(out[3].0, Err(not_found));
    assert_eq!(out[3].1.as_ref().map(|f| f.2.as_str()), Some("nothing there"));
    assert_eq!(out[3].2, 6.0);
    let panic = luna_abi::status::PANIC;
    assert_eq!(out[4].0, Err(panic));
    assert_eq!(out[4].1.as_ref().map(|f| f.2.as_str()), Some("Error: boom"));
    let description: serde_json::Value = serde_json::from_str(&forms.typed.description).unwrap();
    let site = out[4].1.as_ref().unwrap().1 as usize;
    assert_eq!(description["sites"][site][0], "main.ts#risky");
    // A `return` overridden by its `finally` leaves the walks around going on; a throw caught
    // around a walk ends that walk only.
    let row = |id: &str, stop: f64, v: f64| (id.to_string(), stop, v);
    assert_eq!(
        walked(&[1.0, 2.0, 9.0]),
        [
            row("cont", 1.0, 6.0),
            row("cont", 2.0, 5.0),
            row("cont", 9.0, 7.0),
            row("caught", 1.0, 12.0),
            row("caught", 2.0, 10.0),
            row("caught", 9.0, 14.0),
            row("broken", 1.0, 306.0),
            row("broken", 2.0, 305.0),
            row("broken", 9.0, 307.0),
            row("inner", 1.0, 3060.0),
            row("inner", 2.0, 3063.0),
            row("inner", 9.0, 81.0),
        ]
    );
    // A message's values are computed before its text is put together: a throw caught while
    // computing one leaves the text whole.
    assert_eq!(out[5].0, Err(panic));
    assert_eq!(out[5].1.as_ref().map(|f| f.2.as_str()), Some("Error: mode 7"));
    assert_eq!(out[5].2, 8.0);
}

/// Callbacks that capture `load`'s locals of every kind, and a helper they call with captures
/// of its own.
const CAPTURES: &str = r#"import { capability, component, f64, singleton, symbol, system } from "luna";
import type { CapabilityContext, Chunk } from "luna";

export const Spot = component("t.cap::Spot", { x: f64 });

function far(x: number): number {
  return x * 2;
}

export function load(): void {
  const tag = symbol("t.cap.tag"), scale = 2.5, on = true, here = singleton("t.cap.here");
  const neg = -0;
  system({ name: "t.cap.move", query: { write: [Spot] },
    run(chunk: Chunk) {
      const s = chunk.write(Spot);
      for (let i = 0; i < chunk.len; i++) {
        s.setX(i, far(s.x(i)) * scale + (on ? tag : 0) + 1 / neg + (chunk.get(here, Spot)?.x ?? 0.5));
      }
    },
  });
  capability({ id: "t.cap.read", effects: "read_only", summary: "The captures.",
    args: { k: "number" } },
    (cx: CapabilityContext, { k }: { k: number }) => ({
      v: far(k) * scale, tag, on, here, neg: 1 / neg,
      spot: cx.registry.get(here, Spot)?.x ?? -1,
    }));
}
"#;

/// The captures each callback reads from its capture record, in both forms.
pub fn closure_captures() {
    let forms = forms("t.cap", CAPTURES);
    let here = 1u64 << 32 | 17;
    let world = |key: &str| {
        let mut w = World {
            captures: forms.captures(key, |name| match name {
                "Spot" => 8.0,
                "tag" => 77.0,
                "scale" => 2.5,
                "on" => 1.0,
                "here" => here as f64,
                "neg" => -0.0,
                other => panic!("`{key}` captures `{other}`"),
            }),
            ..World::default()
        };
        w.components.insert((here, 8), 4.5f64.to_le_bytes().to_vec());
        w
    };
    let read = "main.ts#load/capability[t.cap.read]";
    let (r, _) = both(|form| {
        let mut w = world(read);
        (forms.call(form, read, &mut w, &args(&[3.0], &[])), w)
    });
    let mut expected = 15f64.to_le_bytes().to_vec();
    expected.extend(77f64.to_le_bytes());
    expected.push(1);
    expected.extend((here as f64).to_le_bytes());
    expected.extend(f64::NEG_INFINITY.to_le_bytes());
    expected.extend(4.5f64.to_le_bytes());
    assert_eq!(r, Ok(expected));
    let key = "main.ts#load/system[t.cap.move].run";
    let run = |form: Form| {
        let mut w = world(key);
        let mut columns = [[1.0f64, -2.0].iter().flat_map(|x| x.to_le_bytes()).collect()];
        let status = forms.run(form, key, &mut w, 2, &mut columns);
        (status, w.failed, columns)
    };
    let (rust, jit) = (run(Form::Rust), run(OTHER));
    assert_eq!(rust, jit);
    let x = f64::from_le_bytes(jit.2[0][..8].try_into().unwrap());
    assert_eq!(x, f64::NEG_INFINITY);
}

/// Captured `let`s that compiled code writes: module cells, the file's and `load`'s.
const CELLS: &str = r#"import { capability, component, f64, system } from "luna";
import type { CapabilityContext, Chunk } from "luna";

export const Seen = component("t.cell::Seen", { runs: f64, total: f64 });
let total = -0.5;

export function load(): void {
  let runs = 10;
  system({ name: "t.cell.count", query: { write: [Seen] },
    run(chunk: Chunk) {
      const s = chunk.write(Seen);
      runs++;
      total += runs;
      for (let i = 0; i < chunk.len; i++) {
        s.setRuns(i, runs);
        s.setTotal(i, total);
      }
    },
  });
  capability({ id: "t.cell.bump", effects: "mutating", summary: "Adds to the runs.",
    args: { by: "number" } },
    (cx: CapabilityContext, { by }: { by: number }) => {
    runs += by;
    return { runs, total };
  });
}
"#;

/// The cell block each run reads and writes, in both forms: the system's rows and cells, the
/// capability's result and cells.
pub fn module_cells() {
    let forms = forms("t.cell", CELLS);
    let description: serde_json::Value = serde_json::from_str(&forms.typed.description).unwrap();
    let names: Vec<&str> = (description["cells"].as_array().unwrap().iter())
        .map(|c| c["name"].as_str().unwrap())
        .collect();
    let (runs, total) = (
        names.iter().position(|n| *n == "runs").unwrap(),
        names.iter().position(|n| *n == "total").unwrap(),
    );
    let mut cells = vec![0.0; names.len()];
    (cells[runs], cells[total]) = (10.0, -0.5);
    let count = "main.ts#load/system[t.cell.count].run";
    let ran = |cells: &[f64]| {
        let run = |form: Form| {
            let mut w = World {
                cells: cells.to_vec(),
                ..World::default()
            };
            let mut columns = [vec![0u8; 32]];
            let status = forms.run(form, count, &mut w, 2, &mut columns);
            (status, w.failed, columns, w.cells)
        };
        let (rust, jit) = (run(Form::Rust), run(OTHER));
        assert_eq!(rust, jit);
        jit
    };
    let (status, _, columns, after) = ran(&cells);
    assert_eq!(status, 0);
    assert_eq!((after[runs], after[total]), (11.0, 10.5));
    assert_eq!(columns[0][16..24], 11f64.to_le_bytes());
    let bump = "main.ts#load/capability[t.cell.bump]";
    let (r, w) = both(|form| {
        let mut w = World {
            cells: after.clone(),
            ..World::default()
        };
        (forms.call(form, bump, &mut w, &args(&[2.5], &[])), w)
    });
    let numbers = |v: &[f64]| v.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>();
    assert_eq!(r, Ok(numbers(&[13.5, 10.5])));
    assert_eq!(w.cells[runs], 13.5);
    let (_, _, _, again) = ran(&w.cells);
    assert_eq!((again[runs], again[total]), (14.5, 25.0));
    // Without the block, the first use of a cell fails where it takes it.
    let (status, failed, ..) = ran(&[]);
    assert_eq!(status, luna_abi::status::NOT_FOUND);
    assert!(failed.is_some());
}
