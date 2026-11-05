//! Rigid body physics modeled on Jolt Physics.
//!
//! Layering: [`math`] (glam aliases) → [`geometry`] (primitives, GJK/EPA, hull building) →
//! [`shape`] (collision shapes) → [`collision`] (query types) → [`layers`] / [`body`] →
//! [`broadphase`] → [`query`] → [`contact`] / [`constraints`] → [`step`] → [`world`]. [`character`],
//! [`soft_body`], [`vehicle`] and [`ragdoll`] (on [`skeleton`]) build on these.

// Tests may use the platform math library; the simulation goes through `math`.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

pub mod body;
pub mod broadphase;
pub mod character;
pub mod collision;
pub mod constraints;
pub mod contact;
pub mod debug;
mod disjoint;
pub mod geometry;
mod island;
pub mod layers;
pub mod material;
pub mod math;
pub mod object_stream;
pub mod query;
pub mod ragdoll;
pub mod scene;
pub mod serialize;
pub mod settings;
pub mod shape;
pub mod skeleton;
pub mod soft_body;
pub mod state;
pub mod step;
pub mod stream;
pub mod vehicle;
pub mod world;

#[cfg(test)]
mod test_util;

#[cfg(test)]
mod restore_fuzz;
