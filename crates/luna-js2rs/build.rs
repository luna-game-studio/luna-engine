//! Hashes what sets the code the compiler emits into `LUNA_JS2RS_SOURCES`: a library's fingerprint
//! takes it where it would take a version (`src/compiler_hash.rs`).

include!("src/compiler_hash.rs");

fn main() {
    let crates = std::path::Path::new("..");
    for dir in HASHED {
        println!("cargo::rerun-if-changed=../{dir}");
    }
    println!("cargo::rerun-if-changed=../../Cargo.lock");
    let lock = std::fs::read_to_string("../../Cargo.lock").unwrap_or_default();
    println!(
        "cargo::rustc-env=LUNA_JS2RS_SOURCES={}",
        compiler_hash(crates, &lock)
    );
}
