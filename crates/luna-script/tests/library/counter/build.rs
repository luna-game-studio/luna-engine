//! The fingerprint of the counter module as this workspace's `luna-tsc` takes it, which the
//! hand-written description holds as `luna-tsc` would write it, and the manifest's JSON form,
//! which the library embeds.

fn main() {
    let files = ["counter.ts", "lib/memory.ts"].map(|f| {
        println!("cargo::rerun-if-changed={f}");
        (f, std::fs::read_to_string(f).unwrap())
    });
    let files = files.each_ref().map(|(f, t)| (*f, t.as_str()));
    let fingerprint = luna_tsc::fingerprint("example.counter_js", &files, &[]);
    println!("cargo::rustc-env=COUNTER_FINGERPRINT={fingerprint:016x}");
    luna_data::build::json("module.toml");
}
