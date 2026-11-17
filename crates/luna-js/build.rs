//! Links what is built for wasm32 (the probe of the limits and the tests that run under Node)
//! with a stack of `NATIVE_STACK`, as a web module that runs `luna-js` is.

include!("src/stack.rs");

fn main() {
    println!("cargo::rerun-if-changed=src/stack.rs");
    if std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("wasm32") {
        println!("cargo::rustc-link-arg=-zstack-size={NATIVE_STACK}");
    }
}
