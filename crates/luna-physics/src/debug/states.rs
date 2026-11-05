//! Drawing the intermediate states of the geometry algorithms (GJK, EPA, hull building) side
//! by side along X, for debugging the algorithms themselves.

use super::{DebugDrawList, DebugDrawRecorder, DebugRenderer};
use crate::math::{RVec3, Real, Vec3A, to_rvec3};

/// Where GJK and EPA draw their states: each state at `offset` (EPA scales it and its
/// positions by 10), after which `offset` moves right past it. Reuse one drawer over several
/// queries to keep their states apart.
pub struct StateDrawer<'a> {
    pub renderer: &'a mut dyn DebugRenderer,
    pub offset: RVec3,
}

impl<'a> StateDrawer<'a> {
    pub fn new(renderer: &'a mut dyn DebugRenderer) -> Self {
        Self {
            renderer,
            offset: RVec3::ZERO,
        }
    }
}

/// Hull builders draw everything 10 times as large, so small hulls stay readable.
pub(crate) const BUILDER_DRAW_SCALE: f32 = 10.0;

/// The states a hull builder went through, recorded while it builds: each state one hull width
/// right of the previous, the first one right of the origin (where the final hull goes).
pub(crate) struct BuilderStates {
    pub r: DebugDrawRecorder,
    offset: RVec3,
    delta: Vec3A,
    /// Number of the current step; faces remember the step that made them.
    pub iteration: u32,
}

impl BuilderStates {
    pub fn new(positions: &[Vec3A]) -> Self {
        let (mut offset, mut delta) = (RVec3::ZERO, Vec3A::ZERO);
        if !positions.is_empty() {
            let (mut min, mut max) = (Vec3A::MAX, Vec3A::MIN);
            for &p in positions {
                min = min.min(p);
                max = max.max(p);
                offset -= to_rvec3(p);
            }
            offset /= positions.len() as Real;
            delta = Vec3A::new(max.x - min.x + 0.5, 0.0, 0.0);
            offset += to_rvec3(delta);
        }
        Self {
            r: DebugDrawRecorder::default(),
            offset,
            delta,
            iteration: 0,
        }
    }

    /// Where position `p` of the current state is drawn.
    pub fn at(&self, p: Vec3A) -> RVec3 {
        BUILDER_DRAW_SCALE as Real * (self.offset + to_rvec3(p))
    }

    /// Moves on to the next state.
    pub fn advance(&mut self) {
        self.offset += to_rvec3(self.delta);
    }

    pub fn into_list(self) -> DebugDrawList {
        self.r.backend
    }
}
