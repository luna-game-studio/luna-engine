//! Global tolerances (same values as Jolt).

/// Distance below which objects are considered touching.
pub const DEFAULT_COLLISION_TOLERANCE: f32 = 1.0e-4;
/// Accuracy of penetration depth computation.
pub const DEFAULT_PENETRATION_TOLERANCE: f32 = 1.0e-4;
/// Default rounding radius of convex shapes (m).
pub const DEFAULT_CONVEX_RADIUS: f32 = 0.05;
/// A capsule axis within this of perpendicular to a direction returns a 2 point supporting face.
pub const CAPSULE_PROJECTION_SLOP: f32 = 0.02;

/// Simulation tuning shared by the whole world. Defaults match Jolt.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PhysicsSettings {
    /// Body pairs kept in flight between broadphase and narrow phase.
    pub max_in_flight_body_pairs: u32,
    pub step_listeners_batch_size: u32,
    pub step_listener_batches_per_job: u32,
    /// Fraction of position error corrected per position iteration.
    pub baumgarte: f32,
    /// Bodies closer than this get contact points ahead of touching (m).
    pub speculative_contact_distance: f32,
    /// Penetration allowed before the solver pushes back (m).
    pub penetration_slop: f32,
    /// A linear cast body moving more than this fraction of its inner radius gets cast.
    pub linear_cast_threshold: f32,
    /// Penetration a linear cast leaves, as a fraction of the inner radius.
    pub linear_cast_max_penetration: f32,
    /// Max distance for points to count as on the contact plane (m).
    pub manifold_tolerance: f32,
    /// Max distance the position solver corrects per iteration (m).
    pub max_penetration_distance: f32,
    /// Body pair cache reuse: squared relative movement below this (m^2).
    pub body_pair_cache_max_delta_position_sq: f32,
    /// Body pair cache reuse: cos of half the relative rotation above this.
    pub body_pair_cache_cos_max_delta_rotation_div2: f32,
    /// Contact normals within this cos angle keep their cached impulses.
    pub contact_normal_cos_max_delta_rotation: f32,
    /// Contact points within this squared distance keep their cached impulses (m^2).
    pub contact_point_preserve_lambda_max_dist_sq: f32,
    pub internal_edge_removal_vertex_tolerance_sq: f32,
    pub num_velocity_steps: u32,
    pub num_position_steps: u32,
    /// Below this approach speed restitution is ignored (m/s).
    pub min_velocity_for_restitution: f32,
    /// Seconds a body must be still before it sleeps.
    pub time_before_sleep: f32,
    /// Speed of the sleep test points below which a body counts as still (m/s).
    pub point_velocity_sleep_threshold: f32,
    pub constraint_warm_start: bool,
    pub use_body_pair_contact_cache: bool,
    pub use_manifold_reduction: bool,
    pub use_large_island_splitter: bool,
    pub allow_sleeping: bool,
    pub check_active_edges: bool,
}

impl Default for PhysicsSettings {
    fn default() -> Self {
        Self {
            max_in_flight_body_pairs: 16384,
            step_listeners_batch_size: 8,
            step_listener_batches_per_job: 1,
            baumgarte: 0.2,
            speculative_contact_distance: 0.02,
            penetration_slop: 0.02,
            linear_cast_threshold: 0.75,
            linear_cast_max_penetration: 0.25,
            manifold_tolerance: 1.0e-3,
            max_penetration_distance: 0.2,
            body_pair_cache_max_delta_position_sq: 0.001 * 0.001,
            // cos(1 degree)
            body_pair_cache_cos_max_delta_rotation_div2: 0.999_847_7,
            // cos(5 degrees)
            contact_normal_cos_max_delta_rotation: 0.996_194_7,
            contact_point_preserve_lambda_max_dist_sq: 0.01 * 0.01,
            internal_edge_removal_vertex_tolerance_sq: 1.0e-8,
            num_velocity_steps: 10,
            num_position_steps: 2,
            min_velocity_for_restitution: 1.0,
            time_before_sleep: 0.5,
            point_velocity_sleep_threshold: 0.03,
            constraint_warm_start: true,
            use_body_pair_contact_cache: true,
            use_manifold_reduction: true,
            use_large_island_splitter: true,
            allow_sleeping: true,
            check_active_edges: true,
        }
    }
}

/// Vertices closer than this (squared, m^2) count as shared by internal edge removal.
pub const DEFAULT_INTERNAL_EDGE_REMOVAL_VERTEX_TOLERANCE_SQ: f32 = 1.0e-8;
