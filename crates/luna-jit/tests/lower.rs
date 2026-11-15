//! The native lowering: each operation of the typed IR, lowered through Cranelift, gives the
//! bits the Rust the emitter writes for it gives, and faults at the same sites.

mod common;

use common::*;
use luna_tsc::fuzz::{EDGES, OPERATORS, edge_value};

/// The form compared with the emitted Rust.
const OTHER: Form = Form::Jit;

include!("common/cases.rs");

#[test]
fn every_ir_operation_lowers_and_gives_the_emitted_rust_s_bits() {
    let ran = every_operation(&|_| true);
    assert_eq!(ran.len(), OPERATORS.len() + F32_OPS.len() - 1);
}

#[test]
fn every_construct_lowers_and_does_what_the_emitted_rust_does() {
    every_construct();
}

#[test]
fn a_fault_in_generated_code_names_the_site_the_emitted_rust_names() {
    fault_sites();
}
