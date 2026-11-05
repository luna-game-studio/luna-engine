//! Drawing while the world steps: which step stages draw, and the draw list they record into.
//!
//! The step runs on many threads, so nothing draws into a renderer directly: every narrow phase
//! batch records into a [`DebugDrawList`] of its own and the lists are appended in batch order
//! after each phase. The world keeps what its last update drew until
//! [`PhysicsWorld::draw_step`] hands it to a renderer.

use std::cell::RefCell;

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
    /// Bodies with enhanced internal edge removal: faces accepted right away (green outline and
    /// penetration axis) and, deepest first, the other hits with their index and depth, outline,
    /// axis and the closest feature's vertices, red when voided (dropped) and yellow when kept.
    pub internal_edge_removal: bool,
    /// The walks through height fields of the narrow phase and linear cast sweeps: the boxes of
    /// the grid tested (green), of the quarter blocks (yellow) and every triangle visited
    /// (white).
    pub height_field_walk: bool,
    /// Buoyancy applied through [`PhysicsWorld::apply_buoyancy_impulse`]: the submerged surface
    /// of polyhedra (green with white edges), the cut of spheres (green), the center of
    /// buoyancy of every shape (red sphere) and of the body (white marker) with the submerged
    /// and total volume.
    pub submerged_volumes: bool,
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

/// Where code deep inside a query draws (collectors, shape walks, submerged volumes): the
/// drawer of the current thread, set up around one query of the step.
struct QueryDraw {
    recorder: DebugDrawRecorder,
    /// World position the query's positions are relative to.
    base_offset: RVec3,
    settings: StepDrawSettings,
}

thread_local! {
    static QUERY_DRAW: RefCell<Option<QueryDraw>> = const { RefCell::new(None) };
}

/// Runs `f`, with drawing of what it queries when `on`, and returns what was drawn. A query runs
/// on one thread, so each query's drawing is its own and comes back in a fixed order.
pub(crate) fn with_query_draw<R>(
    on: bool,
    settings: StepDrawSettings,
    base_offset: RVec3,
    f: impl FnOnce() -> R,
) -> (R, DebugDrawList) {
    if !on {
        return (f(), DebugDrawList::default());
    }
    let outer = QUERY_DRAW.replace(Some(QueryDraw {
        recorder: DebugDrawRecorder::default(),
        base_offset,
        settings,
    }));
    let result = f();
    let drawn = QUERY_DRAW.replace(outer).expect("set above");
    (result, drawn.recorder.backend)
}

/// Whether the query running on this thread draws what `on` picks.
pub(crate) fn query_draws(on: fn(&StepDrawSettings) -> bool) -> bool {
    QUERY_DRAW.with_borrow(|q| q.as_ref().is_some_and(|q| on(&q.settings)))
}

/// Draws with the query drawer of this thread, if it draws what `on` picks; `draw` gets the
/// renderer and the base offset of the query.
pub(crate) fn query_draw(
    on: fn(&StepDrawSettings) -> bool,
    draw: impl FnOnce(&mut dyn DebugRenderer, RVec3),
) {
    QUERY_DRAW.with_borrow_mut(|q| {
        if let Some(q) = q
            && on(&q.settings)
        {
            draw(&mut q.recorder, q.base_offset);
        }
    });
}

impl PhysicsWorld {
    pub fn step_draw_settings(&self) -> StepDrawSettings {
        self.contacts.step_draw
    }

    /// Turns drawing during the step on or off. What an update draws is kept until the next
    /// update starts, what is drawn between updates until the end of the next one;
    /// [`draw_step`](Self::draw_step) draws it.
    pub fn set_step_draw_settings(&mut self, settings: StepDrawSettings) {
        self.contacts.step_draw = settings;
        if !settings.any() {
            self.clear_step_drawing();
        }
    }

    /// Draws what the last update drew while it ran and what was drawn since (see
    /// [`StepDrawSettings`]).
    pub fn draw_step(&self, r: &mut dyn DebugRenderer) {
        self.buffers.drawn.backend.draw(r);
    }

    /// What the last update drew while it ran and what was drawn since.
    pub fn step_drawing(&self) -> &DebugDrawList {
        &self.buffers.drawn.backend
    }

    pub(crate) fn clear_step_drawing(&mut self) {
        self.buffers.drawn.backend.clear();
        self.buffers.drawn_until_update_end = [0; 3];
        self.begin_step_drawing();
    }

    /// Drops what the last update drew and what was drawn before it; what was drawn since it
    /// ended (buoyancy applied before this update) stays.
    pub(crate) fn begin_step_drawing(&mut self) {
        let [lines, triangles, texts] = std::mem::take(&mut self.buffers.drawn_until_update_end);
        let drawn = &mut self.buffers.drawn;
        drawn.backend.lines.drain(..lines);
        drawn.backend.triangles.drain(..triangles);
        drawn.backend.texts.drain(..texts);
        // Drops the shape geometry the last update cached.
        drawn.next_frame();
    }

    pub(crate) fn end_step_drawing(&mut self) {
        let d = &self.buffers.drawn.backend;
        self.buffers.drawn_until_update_end = [d.lines.len(), d.triangles.len(), d.texts.len()];
    }
}
