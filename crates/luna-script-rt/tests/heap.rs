//! Arrays and maps of compiled code do what QuickJS-NG's do, on edge indices and keys: the same
//! results and the same contents after every operation of generated sequences.

use luna_script_rt::{Heap, JsArray, JsMap, num_to_string};
use rquickjs::{Context, Runtime};

/// What the script `code` evaluates to, a string.
fn js(code: &str) -> String {
    let rt = Runtime::new().unwrap();
    let ctx = Context::full(&rt).unwrap();
    ctx.with(|ctx| ctx.eval::<String, _>(code).unwrap())
}

/// The helpers a script prints with: a number with `-0` told from `0`, `undefined`, an array.
const PRELUDE: &str = "const s = (x) => x === undefined ? 'undefined' : Object.is(x, -0) ? '-0' \
                       : String(x); const all = (a) => '[' + Array.from(a, s).join(',') + ']'; \
                       const out = [];";

fn s(x: f64) -> String {
    if x == 0.0 && x.is_sign_negative() {
        "-0".into()
    } else {
        num_to_string(x)
    }
}

fn opt(x: Option<f64>) -> String {
    x.map_or("undefined".into(), s)
}

fn all(a: &JsArray<f64>) -> String {
    let items: Vec<String> = (0..a.len() as usize).map(|i| opt(a.at(i))).collect();
    format!("[{}]", items.join(","))
}

fn all_opt(a: &JsArray<Option<f64>>) -> String {
    let items: Vec<String> = (0..a.len() as usize)
        .map(|i| opt(a.at(i).flatten()))
        .collect();
    format!("[{}]", items.join(","))
}

/// A number as a script writes it.
fn lit(x: f64) -> String {
    if x.is_nan() {
        "NaN".into()
    } else if x.is_infinite() {
        if x > 0.0 { "Infinity" } else { "-Infinity" }.into()
    } else if x == 0.0 && x.is_sign_negative() {
        "-0".into()
    } else {
        format!("{x:?}")
    }
}

/// Positions and counts at and past every edge of an array of a few elements.
const EDGES: [f64; 16] = [
    0.0,
    -0.0,
    1.0,
    2.0,
    3.0,
    5.0,
    9.0,
    -1.0,
    -2.0,
    -9.0,
    0.5,
    -1.5,
    f64::NAN,
    f64::INFINITY,
    f64::NEG_INFINITY,
    4294967295.0,
];

/// Element values: zeros of both signs, NaN and numbers that repeat.
const VALUES: [f64; 6] = [0.0, -0.0, f64::NAN, 1.0, 2.0, 7.5];

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn pick(&mut self, from: &[f64]) -> f64 {
        from[(self.next() % from.len() as u64) as usize]
    }
}

#[test]
fn array_methods_give_the_interpreter_s_results_at_edge_indices() {
    for seed in 0..200 {
        let mut r = Rng(seed);
        let hp = Heap::new();
        let a = JsArray::new(&hp, vec![1.0, f64::NAN, -0.0]);
        let mut code = format!("{PRELUDE} const a = [1, NaN, -0];");
        let mut out: Vec<String> = Vec::new();
        for _ in 0..40 {
            let (x, p, q) = (r.pick(&VALUES), r.pick(&EDGES), r.pick(&EDGES));
            let (lx, lp, lq) = (lit(x), lit(p), lit(q));
            match r.next() % 12 {
                0 => {
                    code += &format!("out.push(s(a.push({lx})));");
                    out.push(s(a.push(0, x).unwrap()));
                }
                1 => {
                    code += "out.push(s(a.pop()));";
                    out.push(opt(a.pop()));
                }
                2 => {
                    code += &format!("out.push(all(a.slice({lp}, {lq})));");
                    out.push(all(a.slice(&hp, p, Some(q))));
                }
                3 => {
                    code += &format!("out.push(all(a.slice({lp})));");
                    out.push(all(a.slice(&hp, p, None)));
                }
                4 => {
                    code += &format!("out.push(all(a.splice({lp}, {lq}, {lx})));");
                    out.push(all(a.splice(&hp, 0, p, Some(q), &[x]).unwrap()));
                }
                5 => {
                    code += &format!("out.push(all(a.splice({lp})));");
                    out.push(all(a.splice(&hp, 0, p, None, &[]).unwrap()));
                }
                6 => {
                    code += &format!("out.push(s(a.indexOf({lx}, {lp})));");
                    out.push(s(a.index_of(x, p)));
                }
                7 => {
                    code += &format!("out.push(String(a.includes({lx}, {lp})));");
                    out.push(a.includes(x, p).to_string());
                }
                8 => {
                    code += &format!("a.fill({lx}, {lp}, {lq});");
                    a.fill(x, p, Some(q));
                }
                9 => {
                    code += &format!("out.push(s(a[{lp}]));");
                    out.push(opt(a.get(p)));
                }
                10 => {
                    code += &format!("if ({lp} < a.length) a[{lp}] = {lx};");
                    if p < a.len() {
                        a.set(p, x);
                    }
                }
                _ => {
                    code += &format!("a.fill({lx}, {lp});");
                    a.fill(x, p, None);
                }
            }
            code += "out.push(all(a));";
            out.push(all(a));
        }
        code += "out.join(';')";
        assert_eq!(out.join(";"), js(&code), "seed {seed}: {code}");
    }
}

#[test]
fn a_write_past_the_end_of_an_array_of_optional_elements_leaves_undefined_between() {
    for seed in 0..100 {
        let mut r = Rng(seed);
        let hp = Heap::new();
        let a = JsArray::new(&hp, vec![Some(1.0), None]);
        let mut code = format!("{PRELUDE} const a = [1, undefined];");
        let mut out: Vec<String> = Vec::new();
        for _ in 0..20 {
            let (x, p) = (r.pick(&VALUES), r.pick(&EDGES[..15]));
            let (lx, lp) = (lit(x), lit(p));
            match r.next() % 4 {
                0 => {
                    code += &format!("a[{lp}] = {lx};");
                    a.set_grow(0, p, Some(x)).unwrap();
                }
                1 => {
                    code += &format!("out.push(s(a[{lp}]));");
                    out.push(opt(a.get(p).flatten()));
                }
                2 => {
                    code += &format!("out.push(s(a.indexOf({lx})), String(a.includes({lx})));");
                    out.push(s(a.index_of(Some(x), 0.0)));
                    out.push(a.includes(Some(x), 0.0).to_string());
                }
                _ => {
                    code += "out.push(s(a.pop()));";
                    out.push(opt(a.pop().flatten()));
                }
            }
            code += "out.push(all(a));";
            out.push(all_opt(a));
        }
        code += "out.join(';')";
        assert_eq!(out.join(";"), js(&code), "seed {seed}: {code}");
    }
}

#[test]
fn an_array_s_length_is_checked_as_the_interpreter_checks_it() {
    let hp = Heap::new();
    for n in [-1.0, 1.5, f64::NAN, 4294967296.0, f64::INFINITY] {
        let e = JsArray::<f64>::length(3, n).expect_err("no such length");
        let thrown = js(&format!(
            "let m; try {{ new Array({}).fill(0); }} catch (e) {{ m = e.name + ': ' + e.message \
             + '\\n' + e.stack.split('\\n')[0]; }} m",
            lit(n)
        ));
        assert_eq!((e.site, e.message), (3, thrown), "{n}");
    }
    let filled = |n: f64| JsArray::filled(&hp, JsArray::<f64>::length(0, n).unwrap(), 2.5);
    assert_eq!(all(filled(3.0)), "[2.5,2.5,2.5]");
    assert_eq!(all(filled(-0.0)), "[]");
}

#[test]
fn a_map_iterates_in_insertion_order_and_skips_entries_deleted_during_iteration() {
    const KEYS: [f64; 7] = [0.0, -0.0, f64::NAN, 1.0, 2.0, 3.0, -1.5];
    for seed in 0..200 {
        let mut r = Rng(seed);
        let hp = Heap::new();
        let m: &JsMap<f64, f64> = JsMap::new(&hp);
        let mut code = format!("{PRELUDE} const m = new Map();");
        let mut out: Vec<String> = Vec::new();
        for step in 0..30 {
            let (k, v) = (r.pick(&KEYS), step as f64);
            let lk = lit(k);
            match r.next() % 5 {
                0 | 1 => {
                    code += &format!("m.set({lk}, {v});");
                    m.set(0, k, v).unwrap();
                }
                2 => {
                    code += &format!("out.push(s(m.get({lk})), String(m.has({lk})));");
                    out.push(opt(m.get(k)));
                    out.push(m.has(k).to_string());
                }
                3 => {
                    code += &format!("out.push(String(m.delete({lk})));");
                    out.push(m.delete(k).to_string());
                }
                _ => {
                    // An iteration that deletes one key and sets another as it goes.
                    let (gone, new) = (r.pick(&KEYS), r.pick(&KEYS));
                    code += &format!(
                        "{{ let n = 0; for (const [k, v] of m) {{ out.push(s(k), s(v)); \
                         if (n++ === 1) {{ m.delete({}); m.set({}, 100 + v); }} if (n > 20) break; }} }}",
                        lit(gone),
                        lit(new)
                    );
                    let (walk, mut n) = (m.walk(), 0);
                    while let Some((k, v)) = walk.next() {
                        out.push(s(k));
                        out.push(s(v));
                        if n == 1 {
                            m.delete(gone);
                            m.set(0, new, 100.0 + v).unwrap();
                        }
                        n += 1;
                        if n > 20 {
                            break;
                        }
                    }
                }
            }
            code += "out.push(s(m.size));";
            out.push(s(m.size()));
        }
        code += "out.join(';')";
        assert_eq!(out.join(";"), js(&code), "seed {seed}: {code}");
    }
}

#[test]
fn a_map_s_limit_counts_the_entries_it_holds_and_deleted_ones_are_reclaimed() {
    let hp = Heap::new();
    let m: &JsMap<f64, f64> = JsMap::new(&hp);
    m.set(0, 7.0, 7.0).unwrap();
    for i in 0..=luna_script_rt::MAX_LEN {
        m.set(0, 1.0, i as f64).unwrap();
        assert!(m.delete(1.0));
    }
    assert_eq!((m.size(), m.get(7.0), m.get(1.0)), (1.0, Some(7.0), None));
}

#[test]
fn an_iteration_keeps_its_place_while_deleted_entries_are_reclaimed() {
    // Each entry is deleted and set again as it is reached, forty times, inside a second
    // iteration that does the same: the places before both are reclaimed on the way.
    let code = format!(
        "{PRELUDE} const m = new Map(); for (let k = 0; k < 5; k++) m.set(k, k); let n = 0; \
         for (const [a, b] of m) {{ out.push(s(a), s(b)); \
         if (n++ < 40) {{ m.delete(a); m.set(a, b + 10); }} \
         if (n === 3) for (const [k, v] of m) {{ out.push(s(k), s(v)); \
         if (n++ < 30) {{ m.delete(k); m.set(k, v + 100); }} }} }} \
         out.push(s(m.size)); out.join(';')"
    );
    let hp = Heap::new();
    let m: &JsMap<f64, f64> = JsMap::new(&hp);
    for k in 0..5 {
        m.set(0, f64::from(k), f64::from(k)).unwrap();
    }
    let mut out = Vec::new();
    let (outer, mut n) = (m.walk(), 0);
    while let Some((a, b)) = outer.next() {
        out.extend([s(a), s(b)]);
        n += 1;
        if n <= 40 {
            m.delete(a);
            m.set(0, a, b + 10.0).unwrap();
        }
        if n == 3 {
            let inner = m.walk();
            while let Some((k, v)) = inner.next() {
                out.extend([s(k), s(v)]);
                n += 1;
                if n <= 30 {
                    m.delete(k);
                    m.set(0, k, v + 100.0).unwrap();
                }
            }
        }
    }
    out.push(s(m.size()));
    assert_eq!(out.join(";"), js(&code));
}

#[test]
fn two_objects_without_fields_are_two_objects() {
    // `[{}, a, b].indexOf(b)` is 2: an object is itself only, with or without fields.
    struct Empty;
    // SAFETY: nothing to drop.
    unsafe impl luna_script_rt::Held for Empty {}
    let heap = Heap::new();
    let (first, a, b) = (heap.alloc(Empty), heap.alloc(Empty), heap.alloc(Empty));
    let list = JsArray::new(&heap, vec![first, a, b]);
    assert_eq!(list.index_of(b, 0.0), 2.0);
    assert_eq!(list.index_of(a, 0.0), 1.0);
    assert!(list.includes(first, 0.0) && !list.includes(heap.alloc(Empty), 0.0));
}
