//! Prototype A's output: the systems `bc2rs` translated from their bytecode (`gen.rs`) and what
//! they run against (`rt`). A library so its build time can be measured alone.

pub mod rt;

pub mod generated {
    include!("gen.rs");
}
