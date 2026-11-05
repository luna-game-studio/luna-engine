//! Geometry kernel: primitives, ray tests, closest points, GJK/EPA, hull building, clipping.

mod aabox;
pub mod clip_poly;
pub mod closest_point;
mod convex_support;
mod ellipse;
mod epa;
pub mod epa_convex_hull_builder;
mod gjk;
mod oriented_box;
mod plane;
pub mod ray;
mod sphere;

pub use aabox::AABox;
pub use oriented_box::OrientedBox;
pub use convex_support::{
    AddConvexRadius, ConvexObject, MinkowskiDifference, PointConvexSupport, PolygonConvexSupport,
    TransformedConvexObject, TriangleConvexSupport,
};
pub use ellipse::Ellipse;
pub use epa::{EpaPenetrationDepth, EpaStatus};
pub use gjk::GjkClosestPoint;
pub use plane::Plane;
pub use sphere::Sphere;
