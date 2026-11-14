//! `luna-tsc`, the compiler of script modules' TypeScript to Rust. [`front`] names a module's
//! functions and fingerprints them; `luna.script` uses it at load to link the functions a
//! module library compiled.

pub mod front;
