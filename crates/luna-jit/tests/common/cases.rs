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
