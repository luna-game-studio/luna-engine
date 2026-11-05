//! Rigid body physics modeled on Jolt Physics.
//!
//! Layering: [`math`] (glam aliases) → [`geometry`] (primitives, GJK/EPA, hull building) →
//! [`shape`] (collision shapes) → [`collision`] (query types). Bodies, broadphase, contacts,
//! constraints and the step pipeline build on these.

pub mod body;
pub mod collision;
pub mod geometry;
pub mod material;
pub mod math;
pub mod settings;
pub mod shape;

#[cfg(test)]
mod test_util;
