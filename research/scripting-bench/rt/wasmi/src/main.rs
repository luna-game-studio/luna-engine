//! `WASM_LIMIT=none` turns fuel metering off; `GUEST_WASM` overrides the guest's path.

fn main() {
    let path = std::env::var("GUEST_WASM").unwrap_or_else(|_| {
        concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../../target/wasm32-unknown-unknown/release/bench_guest.wasm"
        )
        .into()
    });
    let guest = std::fs::read(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
    let fuel = std::env::var("WASM_LIMIT").as_deref() != Ok("none");
    let (mut rt, ms) = bench_core::timed(|| rt_wasmi::Wasmi::new(&guest, fuel));
    let profile = std::env::var("BENCH_PROFILE").unwrap_or_else(|_| "release".into());
    let name = format!(
        "wasmi-{}-{profile}",
        if fuel { "fuel" } else { "none" }
    );
    bench_core::main_for(&name, ms, &mut rt);
}
