//! luna's JavaScript engine, modeled on the official QuickJS.
//!
//! Its memory layer: 64-bit values, a heap of reference-counted cells with a cycle pass and an
//! accounted size that is the same on every target ([`heap`]), atoms ([`atom`]) and strings
//! ([`string`]). Its object model: shapes ([`shape`]), objects with the ordinary internal
//! methods, arrays and native functions ([`object`]), and realms ([`realm`]), all of one
//! [`Runtime`].
//!
//! `unsafe` is written in [`heap`] and nowhere else.

#![deny(unsafe_code)]
// ECMA-262's conversions keep their names (ToNumber is `to_number`), and take the runtime
// they may run code in.
#![allow(clippy::wrong_self_convention)]

pub mod atom;
#[allow(unsafe_code)]
pub mod heap;
pub mod object;
pub mod realm;
mod runtime;
pub mod shape;
pub mod string;

pub use object::Completion;
pub use runtime::{Exception, Runtime};
