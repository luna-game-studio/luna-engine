fn main() {
    let (mut rt, ms) = bench_core::timed(rt_boa::Boa::new);
    bench_core::main_for("boa", ms, &mut rt);
}
