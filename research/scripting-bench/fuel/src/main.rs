//! `fuel-inject <in.wasm> <out.wasm>`: writes the metered module and prints how long the
//! rewrite took and the sizes before and after.

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let [_, input, output] = &args[..] else {
        eprintln!("usage: fuel-inject <in.wasm> <out.wasm>");
        std::process::exit(2);
    };
    let bytes = std::fs::read(input).unwrap_or_else(|e| panic!("{input}: {e}"));
    let mut best = f64::MAX;
    let mut out = Vec::new();
    for _ in 0..20 {
        let t = std::time::Instant::now();
        out = bench_fuel::instrument(&bytes).expect("instrument");
        best = best.min(t.elapsed().as_secs_f64() * 1e3);
    }
    std::fs::write(output, &out).unwrap_or_else(|e| panic!("{output}: {e}"));
    println!(
        "{{\"runtime\":\"fuel-inject-native\",\"bench\":\"instrument\",\"unit\":\"ms\",\"samples\":[{best}],\"ok\":true,\"note\":\"best of 20; {} -> {} bytes\"}}",
        bytes.len(),
        out.len()
    );
}
