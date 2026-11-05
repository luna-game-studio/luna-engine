//! Drawing while the world steps: which step stages draw, and the draw list they record into.
//!
//! The step runs on many threads, so nothing draws into a renderer directly: every narrow phase
//! batch records into a [`DebugDrawList`] of its own and the lists are appended in batch order
//! after each phase. The world keeps what its last update drew until
//! [`PhysicsWorld::draw_step`] hands it to a renderer.

use super::{CastShadow, Color, DebugRenderer, DebugRendererSimple, SimpleRenderer};
use crate::math::RVec3;
use crate::world::PhysicsWorld;

/// What the step draws while it runs; everything is off by default and then the step does no
/// drawing work at all.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct StepDrawSettings {
    /// Every hit of the narrow phase: its point on body 1 (red) and body 2 (green) and the
    /// penetration axis (red).
    pub contact_point: bool,
    /// The supporting faces of every hit (body 1 red, body 2 green), face 2 clipped against
    /// face 1 (orange), the plane normal of face 1 (yellow) and the contact points that remain
    /// on both faces (yellow, orange).
    pub supporting_faces: bool,
    /// Manifolds of more than 4 points: the points (orange outline), the axis between the two
    /// first points kept (red) and the points kept (green).
    pub contact_point_reduction: bool,
    /// Every contact constraint as it is made: manifolds found by the narrow phase with an
    /// orange outline, manifolds reused from the cache with a yellow one.
    pub contact_manifolds: bool,
    /// Bodies swept by linear cast CCD: the shape at the start (green) and the end (red) of the
    /// sweep with the motion between, and for a hit the shape where it touches (yellow) and
    /// where it is allowed to go (orange), the contact normal (yellow) and the velocity after
    /// the impact (linear orange, angular purple).
    pub motion_quality_linear_cast: bool,
}

impl StepDrawSettings {
    pub fn any(&self) -> bool {
        *self != Self::default()
    }
}

/// Draw calls kept to be drawn later: lines, triangles and texts, each in the order they were
/// made. Batches drawn into it arrive as their triangles or edges (see [`DebugRendererSimple`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DebugDrawList {
    pub lines: Vec<(RVec3, RVec3, Color)>,
    pub triangles: Vec<([RVec3; 3], Color, CastShadow)>,
    pub texts: Vec<(RVec3, String, Color, f32)>,
}

/// A renderer that records into a [`DebugDrawList`].
pub type DebugDrawRecorder = DebugRendererSimple<DebugDrawList>;

impl DebugDrawList {
    pub fn is_empty(&self) -> bool {
        self.lines.is_empty() && self.triangles.is_empty() && self.texts.is_empty()
    }

    pub fn clear(&mut self) {
        self.lines.clear();
        self.triangles.clear();
        self.texts.clear();
    }

    /// Moves everything of `other` to the end of this list.
    pub fn append(&mut self, other: &mut DebugDrawList) {
        self.lines.append(&mut other.lines);
        self.triangles.append(&mut other.triangles);
        self.texts.append(&mut other.texts);
    }

    /// Draws everything into `r`.
    pub fn draw(&self, r: &mut dyn DebugRenderer) {
        for &(from, to, color) in &self.lines {
            r.draw_line(from, to, color);
        }
        for &([v1, v2, v3], color, cast_shadow) in &self.triangles {
            r.draw_triangle(v1, v2, v3, color, cast_shadow);
        }
        for (position, text, color, height) in &self.texts {
            r.draw_text_3d(*position, text, *color, *height);
        }
    }
}

impl SimpleRenderer for DebugDrawList {
    fn draw_line(&mut self, from: RVec3, to: RVec3, color: Color) {
        self.lines.push((from, to, color));
    }

    fn draw_triangle(
        &mut self,
        v1: RVec3,
        v2: RVec3,
        v3: RVec3,
        color: Color,
        cast_shadow: CastShadow,
    ) {
        self.triangles.push(([v1, v2, v3], color, cast_shadow));
    }

    fn draw_text_3d(&mut self, position: RVec3, text: &str, color: Color, height: f32) {
        self.texts.push((position, text.to_owned(), color, height));
    }
}

impl PhysicsWorld {
    pub fn step_draw_settings(&self) -> StepDrawSettings {
        self.contacts.step_draw
    }

    /// Turns drawing during the step on or off. What an update draws is kept until the next
    /// update starts; [`draw_step`](Self::draw_step) draws it.
    pub fn set_step_draw_settings(&mut self, settings: StepDrawSettings) {
        self.contacts.step_draw = settings;
        if !settings.any() {
            self.clear_step_drawing();
        }
    }

    /// Draws what the last update drew while it ran (see [`StepDrawSettings`]).
    pub fn draw_step(&self, r: &mut dyn DebugRenderer) {
        self.buffers.drawn.backend.draw(r);
    }

    /// What the last update drew while it ran.
    pub fn step_drawing(&self) -> &DebugDrawList {
        &self.buffers.drawn.backend
    }

    pub(crate) fn clear_step_drawing(&mut self) {
        let drawn = &mut self.buffers.drawn;
        drawn.backend.clear();
        // Drops the shape geometry the last update cached.
        drawn.next_frame();
    }
}
