//! Hashes what sets the code the compiler emits into `LUNA_TSC_SOURCES`: a library's fingerprint
//! takes it where it would take a version (`src/compiler_hash.rs`).

include!("src/compiler_hash.rs");

fn main() {
    let crates = std::path::Path::new("..");
    for krate in HASHED {
        println!("cargo::rerun-if-changed=../{krate}/src");
    }
    println!("cargo::rerun-if-changed=../../Cargo.lock");
    let lock = std::fs::read_to_string("../../Cargo.lock").unwrap_or_default();
    println!(
        "cargo::rustc-env=LUNA_TSC_SOURCES={}",
        compiler_hash(crates, &lock)
    );
}
