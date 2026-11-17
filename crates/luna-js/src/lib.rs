//! luna's JavaScript engine, modeled on the official QuickJS.
//!
//! Its memory layer: 64-bit values, a heap of reference-counted cells with a cycle pass and an
//! accounted size that is the same on every target ([`heap`]), atoms ([`atom`]) and strings
//! ([`string`]). Its object model: shapes ([`shape`]), objects with the ordinary internal
//! methods, arrays and native functions ([`object`]), and realms ([`realm`]), all of one
//! [`Runtime`]. And what runs a script: luna's parser ([`syntax`], read through [`front`]), a compiler to
//! register bytecode ([`bytecode`]) and its interpreter ([`interp`]). And the built-in objects a
//! realm starts with.
//!
//! `unsafe` is written in [`heap`] and nowhere else.

#![deny(unsafe_code)]
// ECMA-262's conversions keep their names (ToNumber is `to_number`), and take the runtime
// they may run code in.
#![allow(clippy::wrong_self_convention)]

// The paths ICU4X's compiled data names, which the exporter of Intl's blobs includes.
#[cfg(all(feature = "intl-export", not(target_arch = "wasm32")))]
extern crate alloc;

pub mod atom;
pub mod bigint;
mod builtins;
pub mod bytecode;
mod compile;
pub mod embed;
mod eval;
pub mod front;
pub mod fuzz;
#[allow(unsafe_code)]
pub mod heap;
mod ic;
pub mod interp;
#[cfg(feature = "intl")]
pub mod intl;
mod job;
pub mod limits;
pub mod module;
pub mod object;
pub mod realm;
pub mod regexp;
mod runtime;
pub mod shape;
pub mod string;
pub mod syntax;
pub mod testing;
pub mod unicode;

pub use builtins::promise::PromiseState;
pub use job::Rejection;
pub use object::Completion;
pub use runtime::{Exception, Position, Runtime};
