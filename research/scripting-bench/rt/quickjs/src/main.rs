fn main() {
    let (rt, ms) = bench_core::timed(rt_quickjs::Qjs::new);
    let mut rt = rt.unwrap();
    bench_core::main_for("quickjs-ng", ms, &mut rt);
}
