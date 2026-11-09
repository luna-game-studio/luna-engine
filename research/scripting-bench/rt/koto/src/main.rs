//! Koto. Chunk columns become Koto lists of numbers and the positions are read back from the
//! host's handle to the shared list. The allocation ring starts with zero records.

use bench_core::Runtime;
use koto::prelude::*;

const SCRIPT: &str = include_str!("../../../scripts/bench.koto");

struct Koto_ {
    koto: Koto,
    f: [KValue; 5],
    pos: KList,
    vel: KList,
    live: KValue,
}

fn num(v: &KValue) -> f64 {
    match v {
        KValue::Number(n) => f64::from(n),
        other => panic!("expected a number, got {}", other.type_as_string()),
    }
}

impl Koto_ {
    fn new() -> Koto_ {
        let mut koto = Koto::default();
        koto.prelude().add_fn("host_add", |ctx| match ctx.args() {
            [KValue::Number(a), KValue::Number(b)] => Ok((a + b).into()),
            unexpected => unexpected_args("|Number, Number|", unexpected),
        });
        koto.compile_and_run(SCRIPT).unwrap();
        let get = |k: &Koto, name: &str| k.exports().get(name).unwrap();
        let f = [
            get(&koto, "integrate"),
            get(&koto, "mandel"),
            get(&koto, "host_loop"),
            get(&koto, "cb"),
            get(&koto, "gc_frame"),
        ];
        let zero = || {
            let m = KMap::new();
            m.insert("x", 0.0);
            m.insert("y", 0.0);
            m.insert("z", 0.0);
            KValue::Map(m)
        };
        let live: Vec<KValue> = (0..bench_core::GC_LIVE).map(|_| zero()).collect();
        Koto_ {
            koto,
            f,
            pos: KList::with_capacity(3 * bench_core::CHUNK),
            vel: KList::with_capacity(3 * bench_core::CHUNK),
            live: KValue::List(KList::from_slice(&live)),
        }
    }

    fn call(&mut self, f: usize, args: &[KValue]) -> KValue {
        self.koto.call_function(self.f[f].clone(), args).unwrap()
    }
}

impl Runtime for Koto_ {
    fn integrate(&mut self, pos: &mut [f32], vel: &[f32], n: usize, dt: f32) {
        {
            let mut p = self.pos.data_mut();
            p.clear();
            p.extend(pos.iter().map(|&x| KValue::from(x as f64)));
            let mut v = self.vel.data_mut();
            v.clear();
            v.extend(vel.iter().map(|&x| KValue::from(x as f64)));
        }
        let args = [
            KValue::List(self.pos.clone()),
            KValue::List(self.vel.clone()),
            KValue::from(n as i64),
            KValue::from(dt as f64),
        ];
        self.call(0, &args);
        for (x, v) in pos.iter_mut().zip(self.pos.data().iter()) {
            *x = num(v) as f32;
        }
    }

    fn mandel(&mut self, w: i32, h: i32, maxit: i32) -> i64 {
        num(&self.call(1, &[w.into(), h.into(), maxit.into()])) as i64
    }

    fn host_loop(&mut self, n: i32) -> i64 {
        num(&self.call(2, &[n.into()])) as i64
    }

    fn callbacks(&mut self, n: i32) -> i64 {
        let mut sum = 0i64;
        for i in 0..n {
            sum += num(&self.call(3, &[i.into()])) as i64;
        }
        sum
    }

    fn gc_frame(&mut self, frame: i32) -> f64 {
        let live = self.live.clone();
        num(&self.call(4, &[live, frame.into()]))
    }
}

fn main() {
    let (mut rt, ms) = bench_core::timed(Koto_::new);
    bench_core::main_for("koto", ms, &mut rt);
}
