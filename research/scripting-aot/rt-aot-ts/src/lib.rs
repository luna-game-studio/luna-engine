//! Prototype B's output: the bench script module translated from TypeScript to Rust
//! (`gen.rs`, written by `ts2rs`). A library so its build time can be measured alone.

pub mod generated {
    include!("gen.rs");
}
