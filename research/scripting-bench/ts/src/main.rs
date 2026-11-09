//! `ts-strip [out-dir]`: times every compiled-in stripper on `scripts/turret.ts` (200 runs after
//! 20 warm-up runs) and prints the records; with `out-dir`, writes each output there.

const SRC: &str = include_str!("../../scripts/turret.ts");

fn now() -> f64 {
    use std::sync::OnceLock;
    static START: OnceLock<std::time::Instant> = OnceLock::new();
    START
        .get_or_init(std::time::Instant::now)
        .elapsed()
        .as_secs_f64()
        * 1e3
}

fn main() {
    let dir = std::env::args().nth(1);
    for (name, f) in bench_ts::strippers() {
        let _ = bench_ts::time(f, SRC, 20, now);
        match bench_ts::time(f, SRC, 200, now) {
            Ok((samples, out)) => {
                let ok = bench_ts::check(&out);
                let note = format!(
                    "{} bytes of TypeScript -> {} bytes; {}",
                    SRC.len(),
                    out.len(),
                    ok.as_ref().err().map_or("checked", |e| e.as_str())
                );
                println!(
                    "{}",
                    bench_ts::record(&format!("{name}-native"), &samples, ok.is_ok(), &note)
                );
                if let Some(d) = &dir {
                    std::fs::create_dir_all(d).unwrap();
                    std::fs::write(format!("{d}/{name}.js"), out).unwrap();
                }
            }
            Err(e) => println!(
                "{}",
                bench_ts::record(&format!("{name}-native"), &[], false, &e)
            ),
        }
    }
}
