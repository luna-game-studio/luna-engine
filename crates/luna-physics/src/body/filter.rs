use crate::body::{Body, BodyId};
use crate::layers::NoFilter;

/// Filters which bodies a query considers. `should_collide` runs on the id first, then
/// `should_collide_locked` once the body itself is at hand.
pub trait BodyFilter {
    fn should_collide(&self, _id: BodyId) -> bool {
        true
    }

    fn should_collide_locked(&self, _body: &Body) -> bool {
        true
    }
}

impl BodyFilter for NoFilter {}

/// Skips one body (e.g. the one doing the query).
#[derive(Clone, Copy, Debug)]
pub struct IgnoreSingleBodyFilter(pub BodyId);

impl BodyFilter for IgnoreSingleBodyFilter {
    fn should_collide(&self, id: BodyId) -> bool {
        id != self.0
    }
}

/// Skips a set of bodies.
#[derive(Clone, Debug, Default)]
pub struct IgnoreMultipleBodiesFilter(pub Vec<BodyId>);

impl BodyFilter for IgnoreMultipleBodiesFilter {
    fn should_collide(&self, id: BodyId) -> bool {
        !self.0.contains(&id)
    }
}
