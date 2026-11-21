//! The fingerprint of the counter module as this workspace's `luna-js2rs` takes it, which the
//! hand-written description holds as `luna-js2rs` would write it, and the manifest's JSON form.

fn main() {
    let files = ["counter.js", "lib/memory.js"].map(|f| {
        println!("cargo::rerun-if-changed={f}");
        (f, std::fs::read_to_string(f).unwrap())
    });
    let files = files.each_ref().map(|(f, t)| (*f, t.as_str()));
    let fingerprint = luna_js2rs::fingerprint("example.counter_js", &files, &[]);
    println!("cargo::rustc-env=COUNTER_FINGERPRINT={fingerprint:016x}");
    luna_data::build::json("luna.module");
}
