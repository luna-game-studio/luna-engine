fn main() {
    let (mut rt, ms) = bench_core::timed(rt_rhai::Rhai::new);
    bench_core::main_for("rhai", ms, &mut rt);
}
