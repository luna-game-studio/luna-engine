//! luna's JavaScript engine, modeled on the official QuickJS.
//!
//! So far its memory layer: 64-bit values, a heap of reference-counted cells with a cycle pass
//! and an accounted size that is the same on every target ([`heap`]), atoms ([`atom`]) and
//! strings ([`string`]).
//!
//! `unsafe` is written in [`heap`] and nowhere else.

#![deny(unsafe_code)]

pub mod atom;
#[allow(unsafe_code)]
pub mod heap;
pub mod regexp;
pub mod string;
pub mod unicode;
