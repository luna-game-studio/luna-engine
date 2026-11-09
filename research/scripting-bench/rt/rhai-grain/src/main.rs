//! Rhai with its Grain bytecode compiler and VM (the `grain` feature); the same binding.

fn main() {
    let (mut rt, ms) = bench_core::timed(rt_rhai::Rhai::new);
    bench_core::main_for("rhai-grain", ms, &mut rt);
}
