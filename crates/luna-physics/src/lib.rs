//! Rigid body physics modeled on Jolt Physics.
//!
//! Layering: [`math`] (glam aliases) → [`geometry`] (primitives, GJK/EPA, hull building) →
//! [`shape`] (collision shapes) → [`collision`] (query types) → [`layers`] / [`body`] →
//! [`broadphase`] → [`query`] → [`world`]. Contacts, constraints and the step pipeline build on
//! these.

pub mod body;
pub mod broadphase;
pub mod collision;
pub mod geometry;
pub mod layers;
pub mod material;
pub mod math;
pub mod query;
pub mod settings;
pub mod shape;
pub mod world;

#[cfg(test)]
mod test_util;
