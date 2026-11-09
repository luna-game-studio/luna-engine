//! The baseline: the suite as compiled Rust in the host. Host calls and callbacks go through
//! function pointers the optimizer cannot see through, like a call into an API table.

use std::hint::black_box;

use bench_core::{Runtime, reference};

struct Native {
    gc: reference::Gc,
    host_add: extern "C" fn(i32, i32) -> i32,
    cb: extern "C" fn(i32) -> i32,
}

extern "C" fn host_add(a: i32, b: i32) -> i32 {
    reference::host_add(a, b)
}

extern "C" fn cb(x: i32) -> i32 {
    x + 1
}

impl Runtime for Native {
    fn integrate(&mut self, pos: &mut [f32], vel: &[f32], n: usize, dt: f32) {
        reference::integrate(pos, vel, n, dt);
    }

    fn mandel(&mut self, w: i32, h: i32, maxit: i32) -> i64 {
        reference::mandel(black_box(w), h, maxit)
    }

    fn host_loop(&mut self, n: i32) -> i64 {
        let f = black_box(self.host_add);
        let mut s = 0;
        for _ in 0..n {
            s = f(s, 1);
        }
        s as i64
    }

    fn callbacks(&mut self, n: i32) -> i64 {
        let f = black_box(self.cb);
        (0..n).map(|i| f(i) as i64).sum()
    }

    fn gc_frame(&mut self, frame: i32) -> f64 {
        self.gc.frame(frame)
    }
}

fn main() {
    let (mut rt, ms) = bench_core::timed(|| Native {
        gc: Default::default(),
        host_add,
        cb,
    });
    bench_core::main_for("native-rust", ms, &mut rt);
}
