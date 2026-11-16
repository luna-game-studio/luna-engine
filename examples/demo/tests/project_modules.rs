//! The crate the web build links the project's compiled modules from, which is checked in: its
//! library of the counter script module is of the module's files as they are now.

use std::path::Path;

#[test]
fn the_web_build_s_counter_library_is_of_the_counter_module_as_it_is() {
    let demo = Path::new(env!("CARGO_MANIFEST_DIR"));
    let read = |p: &str| std::fs::read_to_string(demo.join(p)).unwrap();
    let linked = read("assets/.luna-cache/modules/linked/src/m_luna_module_example_counter_js.rs");
    let counter = read("assets/modules/counter/counter.ts");
    let fingerprint = luna_tsc::fingerprint("example.counter_js", &[("counter.ts", &counter)], &[]);
    assert!(
        linked.contains(&format!("\"fingerprint\":\"{fingerprint:016x}\"")),
        "the linked library is stale: run `luna-demo module build --web --release`"
    );
}
