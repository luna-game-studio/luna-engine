//! The bench script interpreted by QuickJS-NG.
fn main() {
    let js = tsjs::bench_js();
    bench::main_for("quickjs", &mut |_| {
        Some(Box::new(rt_quickjs::Qjs::new(&js)))
    });
}
