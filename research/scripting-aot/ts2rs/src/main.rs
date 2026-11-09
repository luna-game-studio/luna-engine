//! `ts2rs <out.rs> [in.ts]`: translates a script module (the bench's by default) to a Rust
//! source module, or prints why it is outside the subset.
fn main() {
    let mut args = std::env::args().skip(1);
    let out = args.next().expect("usage: ts2rs <out.rs> [in.ts]");
    let src = match args.next() {
        Some(path) => std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}")),
        None => tsjs::BENCH_TS.to_string(),
    };
    let t = std::time::Instant::now();
    let code = match ts2rs::translate(&src) {
        Ok(code) => code,
        Err(e) => {
            println!("ts2rs rejects it: {e}");
            std::process::exit(2);
        }
    };
    let ms = t.elapsed().as_secs_f64() * 1e3;
    std::fs::write(&out, &code).unwrap();
    println!(
        "{{\"translator\":\"ts2rs\",\"ms\":{ms:.3},\"bytes\":{},\"lines\":{}}}",
        code.len(),
        code.lines().count()
    );
}
