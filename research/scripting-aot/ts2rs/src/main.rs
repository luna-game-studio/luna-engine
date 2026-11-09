//! `ts2rs <out.rs>`: translates the bench script module to a Rust source module.
fn main() {
    let out = std::env::args().nth(1).expect("usage: ts2rs <out.rs>");
    let t = std::time::Instant::now();
    let code = ts2rs::translate(tsjs::BENCH_TS).unwrap_or_else(|e| panic!("{e}"));
    let ms = t.elapsed().as_secs_f64() * 1e3;
    std::fs::write(&out, &code).unwrap();
    println!(
        "{{\"translator\":\"ts2rs\",\"ms\":{ms:.3},\"bytes\":{},\"lines\":{}}}",
        code.len(),
        code.lines().count()
    );
}
