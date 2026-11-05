//! Drawing virtual characters: their shape, the contacts that constrain them and the supporting
//! volume. (A rigid `Character` is a body and is drawn with the other bodies.)

use super::{Color, DebugDrawRecorder, DebugRenderer, draw_shape};
use crate::character::{CharacterVirtual, GroundState};
use crate::math::{Affine3A, RVec3, Vec3A, to_rvec3, to_vec3a};

/// What [`CharacterVirtual::draw`] draws.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct CharacterVirtualDrawSettings {
    /// The shape as a wireframe: green on walkable ground, yellow on steep ground, orange when
    /// touching something that does not support it, red in the air.
    pub draw_shape: bool,
    /// Per active contact the contact point, an arrow to the surface, the plane the character
    /// may move in (around its position) and the surface normal.
    pub draw_constraints: bool,
    /// The plane below which contacts support the character.
    pub draw_supporting_volume: bool,
}

impl Default for CharacterVirtualDrawSettings {
    fn default() -> Self {
        Self {
            draw_shape: true,
            draw_constraints: false,
            draw_supporting_volume: false,
        }
    }
}

impl CharacterVirtual {
    /// Draws the character's state of its last update.
    pub fn draw(&self, settings: &CharacterVirtualDrawSettings, r: &mut dyn DebugRenderer) {
        let position = self.position();
        let rotation = self.rotation();
        if settings.draw_shape {
            let color = match self.ground_state() {
                GroundState::OnGround => Color::GREEN,
                GroundState::OnSteepGround => Color::YELLOW,
                GroundState::NotSupported => Color::ORANGE,
                GroundState::InAir => Color::RED,
            };
            let com = Affine3A::from_rotation_translation(
                rotation,
                to_vec3a(self.center_of_mass_position()).into(),
            );
            draw_shape(r, self.shape(), &com, Vec3A::ONE, color, false, false, true);
        }
        if settings.draw_supporting_volume {
            let (point, normal) = self.supporting_volume_plane();
            r.draw_plane(point, normal, Color::BLUE, 1.0);
        }
        if settings.draw_constraints {
            for c in self.active_contacts().iter().filter(|c| !c.was_discarded) {
                // The constraint plane of a contact has the contact normal and the distance as
                // its constant.
                let to_plane = to_rvec3(-c.distance * c.contact_normal);
                r.draw_marker(c.position, Color::YELLOW, 0.05);
                r.draw_arrow(c.position, c.position - to_plane, Color::YELLOW, 0.05);
                let at = position + to_plane;
                r.draw_plane(at, c.contact_normal, Color::CYAN, 1.0);
                r.draw_arrow(at, at + to_rvec3(c.surface_normal), Color::RED, 0.05);
            }
        }
    }

    /// A point on the supporting volume's plane and its normal, in world space.
    fn supporting_volume_plane(&self) -> (RVec3, Vec3A) {
        let (position, rotation) = (self.position(), self.rotation());
        let plane = self.supporting_volume();
        let point = position + to_rvec3(rotation * (-plane.constant() * plane.normal()));
        (point, rotation * plane.normal())
    }

    pub fn trace_settings(&self) -> CharacterVirtualTraceSettings {
        self.trace.as_ref().map(|t| t.settings).unwrap_or_default()
    }

    /// Turns drawing while the character moves on or off. What is drawn from the start of an
    /// `update` (or `extended_update`) on is kept until the next one starts;
    /// [`draw_trace`](Self::draw_trace) draws it.
    pub fn set_trace_settings(&mut self, settings: CharacterVirtualTraceSettings) {
        self.trace = (settings != CharacterVirtualTraceSettings::default()).then(|| {
            Box::new(CharacterTrace {
                settings,
                drawn: DebugDrawRecorder::default(),
            })
        });
    }

    /// Draws what the character drew while it moved (see [`CharacterVirtualTraceSettings`]).
    pub fn draw_trace(&self, r: &mut dyn DebugRenderer) {
        if let Some(t) = &self.trace {
            t.drawn.backend.draw(r);
        }
    }

    /// The renderer to trace into when `on` is set.
    pub(crate) fn tracer(
        &mut self,
        on: fn(&CharacterVirtualTraceSettings) -> bool,
    ) -> Option<&mut DebugDrawRecorder> {
        self.trace
            .as_deref_mut()
            .filter(|t| on(&t.settings))
            .map(|t| &mut t.drawn)
    }

    /// Forgets the last update's trace; at the start of an update, the supporting volume.
    pub(crate) fn start_trace(&mut self) {
        let Some(t) = self.trace.as_deref_mut() else {
            return;
        };
        t.drawn.backend.clear();
        t.drawn.next_frame();
        let (point, normal) = self.supporting_volume_plane();
        if let Some(r) = self.tracer(|s| s.supporting_volume) {
            r.draw_plane(point, normal, Color::BLUE, 1.0);
        }
    }

    pub(crate) fn trace_arrow(
        &mut self,
        on: fn(&CharacterVirtualTraceSettings) -> bool,
        from: RVec3,
        to: RVec3,
        color: Color,
    ) {
        if let Some(r) = self.tracer(on) {
            r.draw_arrow(from, to, color, 0.01);
        }
    }

    /// The character's shape as a wireframe as if its position were `position`.
    pub(crate) fn trace_shape_at(
        &mut self,
        on: fn(&CharacterVirtualTraceSettings) -> bool,
        position: RVec3,
        color: Color,
    ) {
        let shape = self.shape().clone();
        let com = self.center_of_mass_at(position, self.rotation(), &*shape);
        let m = Affine3A::from_rotation_translation(self.rotation(), to_vec3a(com).into());
        if let Some(r) = self.tracer(on) {
            draw_shape(r, &shape, &m, Vec3A::ONE, color, false, false, true);
        }
    }
}

/// What a virtual character draws while it moves; all off by default.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct CharacterVirtualTraceSettings {
    /// In `update`, for the first collision iteration: per constraint its contact point
    /// (yellow), an arrow to the surface, the plane the character may move in and the surface
    /// normal; per solver iteration (stacked 2.5 m apart along Z above the character) the
    /// constraint's plane (cyan), the second plane it slides along (blue), the velocity before
    /// (green) and after (red).
    pub constraints: bool,
    /// The sweeps of `walk_stairs`: up and forward (white), down with the shape where it lands
    /// (white, red when too steep) and the second forward test (cyan).
    pub walk_stairs: bool,
    /// The sweep down of `stick_to_floor` and the shape where it lands (orange).
    pub stick_to_floor: bool,
    /// The supporting volume (blue) at the start of `update`.
    pub supporting_volume: bool,
}

pub(crate) struct CharacterTrace {
    settings: CharacterVirtualTraceSettings,
    drawn: DebugDrawRecorder,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::character::{CharacterVirtualSettings, CollideWith};
    use crate::debug::DebugRendererRecorder;
    use crate::geometry::Plane;
    use crate::layers::tests::layers;
    use crate::math::{Quat, RVec3};
    use crate::shape::{CapsuleShape, RotatedTranslatedShape};
    use crate::step::tests::Ctx;
    use std::sync::Arc;

    /// A capsule character standing on the floor after a few updates.
    fn standing(ctx: &mut Ctx) -> CharacterVirtual {
        ctx.create_floor();
        let capsule = Arc::new(CapsuleShape::new(0.5, 0.3));
        let mut s = CharacterVirtualSettings::new(Arc::new(RotatedTranslatedShape::new(
            Vec3A::new(0.0, 0.8, 0.0),
            Quat::IDENTITY,
            capsule,
        )));
        s.base.supporting_volume = Plane::new(Vec3A::Y, -0.5);
        let mut ch = CharacterVirtual::new(
            &s,
            RVec3::new(0.0, 0.05, 0.0),
            Quat::IDENTITY,
            0,
            &mut ctx.w,
        );
        let with = CollideWith::layer(layers::MOVING);
        for _ in 0..10 {
            let v = ch.linear_velocity() + ctx.w.gravity() * ctx.dt;
            ch.set_linear_velocity(v);
            ch.update(ctx.dt, ctx.w.gravity(), &mut ctx.w, &with);
        }
        ch
    }

    #[test]
    fn a_standing_character_draws_its_green_shape_at_its_center_of_mass() {
        let mut ctx = Ctx::default();
        let ch = standing(&mut ctx);
        assert_eq!(ch.ground_state(), GroundState::OnGround);
        let mut rec = DebugRendererRecorder::new(Vec::new());
        ch.draw(&CharacterVirtualDrawSettings::default(), &mut rec);
        let f = rec.current_frame();
        // A capsule is three geometries: two half spheres and the middle.
        assert_eq!(f.geometries.len(), 3);
        assert!(f.geometries.iter().all(|g| g.color == Color::GREEN));
        // The middle part sits at the capsule center, 0.8 above the feet.
        let mid = f.geometries[2].model.translation;
        let feet = to_vec3a(ch.position());
        assert!(
            (mid - (feet + Vec3A::new(0.0, 0.8, 0.0))).length() < 0.05,
            "{mid} {feet}"
        );
    }

    #[test]
    fn each_contact_draws_its_point_and_the_plane_it_constrains_the_character_to() {
        let mut ctx = Ctx::default();
        let ch = standing(&mut ctx);
        let contacts: Vec<_> = ch
            .active_contacts()
            .iter()
            .filter(|c| !c.was_discarded)
            .collect();
        assert!(!contacts.is_empty());
        let settings = CharacterVirtualDrawSettings {
            draw_shape: false,
            draw_constraints: true,
            draw_supporting_volume: false,
        };
        let mut rec = DebugRendererRecorder::new(Vec::new());
        ch.draw(&settings, &mut rec);
        let f = rec.current_frame();
        // Marker 3, arrow to the surface 3, plane 9 (cross, square, normal arrow), normal arrow 3.
        assert_eq!(f.lines.len(), 18 * contacts.len());
        let marker_center = 0.5 * (f.lines[0].from + f.lines[0].to);
        assert!((marker_center - contacts[0].position).length() < 1e-5);
        assert!(f.lines[..6].iter().all(|l| l.color == Color::YELLOW));
    }

    #[test]
    fn the_supporting_volume_is_a_blue_plane_at_its_height_above_the_feet() {
        let mut ctx = Ctx::default();
        let ch = standing(&mut ctx);
        let settings = CharacterVirtualDrawSettings {
            draw_shape: false,
            draw_constraints: false,
            draw_supporting_volume: true,
        };
        let mut rec = DebugRendererRecorder::new(Vec::new());
        ch.draw(&settings, &mut rec);
        let f = rec.current_frame();
        assert_eq!(f.lines.len(), 9);
        // The two diagonals cross at the plane's point, 0.5 above the character position.
        let center = 0.5 * (f.lines[0].from + f.lines[0].to);
        let expected = ch.position() + RVec3::new(0.0, 0.5, 0.0);
        assert!((center - expected).length() < 1e-5);
        assert!(f.lines.iter().all(|l| l.color == Color::BLUE));
    }

    fn traced(ch: &CharacterVirtual) -> Vec<(Vec3A, Vec3A, Color)> {
        let mut r = crate::debug::tests::simple();
        ch.draw_trace(&mut r);
        r.backend.lines
    }

    fn of(lines: &[(Vec3A, Vec3A, Color)], color: Color) -> Vec<(Vec3A, Vec3A)> {
        // Shapes drawn in a color are tinted a little by their white vertices.
        lines
            .iter()
            .filter(|l| l.2 == color || l.2 == color * Color::WHITE)
            .map(|l| (l.0, l.1))
            .collect()
    }

    fn step(ctx: &mut Ctx, ch: &mut CharacterVirtual, velocity: Vec3A) {
        let with = CollideWith::layer(layers::MOVING);
        ch.set_linear_velocity(velocity + ctx.w.gravity() * ctx.dt);
        ch.extended_update(
            ctx.dt,
            ctx.w.gravity(),
            &Default::default(),
            &mut ctx.w,
            &with,
        );
    }

    #[test]
    fn nothing_is_traced_until_turned_on() {
        let mut ctx = Ctx::default();
        let mut ch = standing(&mut ctx);
        step(&mut ctx, &mut ch, Vec3A::ZERO);
        assert!(traced(&ch).is_empty());
        assert_eq!(ch.trace_settings(), Default::default());
    }

    #[test]
    fn an_update_traces_the_supporting_volume_and_the_constraints_it_solves() {
        let mut ctx = Ctx::default();
        let mut ch = standing(&mut ctx);
        ch.set_trace_settings(CharacterVirtualTraceSettings {
            constraints: true,
            supporting_volume: true,
            ..Default::default()
        });
        let start = to_vec3a(ch.position());
        step(&mut ctx, &mut ch, Vec3A::ZERO);
        let lines = traced(&ch);
        // The supporting volume before the move: its plane crosses 0.5 above the feet.
        let blue = of(&lines, Color::BLUE);
        let center = 0.5 * (blue[0].0 + blue[0].1);
        assert!((center - (start + Vec3A::new(0.0, 0.5, 0.0))).length() < 1e-4);
        // The floor contact: a yellow marker on the floor, the plane around the character.
        let yellow = of(&lines, Color::YELLOW);
        assert!(!yellow.is_empty());
        assert!(yellow.iter().any(|l| (0.5 * (l.0 + l.1)).y.abs() < 0.01));
        // Gravity pushes into the floor, so the solver stacks its first iteration 2.5 m along Z.
        let cyan = of(&lines, Color::CYAN);
        assert!(cyan.iter().any(|l| (0.5 * (l.0 + l.1)).z > 2.0));
        assert!(!of(&lines, Color::GREEN).is_empty() && !of(&lines, Color::RED).is_empty());
        // The next update starts over.
        step(&mut ctx, &mut ch, Vec3A::ZERO);
        assert!(traced(&ch).len() <= lines.len());
    }

    #[test]
    fn sticking_to_the_floor_traces_the_sweep_down_and_where_it_lands() {
        let mut ctx = Ctx::default();
        let mut ch = standing(&mut ctx);
        let up = ch.position() + RVec3::new(0.0, 0.2, 0.0);
        ch.set_position(up, &mut ctx.w);
        ch.set_trace_settings(CharacterVirtualTraceSettings {
            stick_to_floor: true,
            ..Default::default()
        });
        let with = CollideWith::layer(layers::MOVING);
        assert!(ch.stick_to_floor(Vec3A::new(0.0, -0.5, 0.0), &mut ctx.w, &with));
        let orange = of(&traced(&ch), Color::ORANGE);
        // The arrow down by 0.2, then the capsule standing on the floor.
        assert!((orange[0].0 - to_vec3a(up)).length() < 1e-5);
        assert!((orange[0].1.y - to_vec3a(ch.position()).y).abs() < 1e-5);
        let lowest = orange
            .iter()
            .flat_map(|l| [l.0.y, l.1.y])
            .fold(f32::MAX, f32::min);
        assert!(lowest.abs() < 0.05, "{lowest}");
    }

    #[test]
    fn walking_up_a_step_traces_the_sweeps_of_the_stair_walk() {
        let mut ctx = Ctx::default();
        ctx.create_floor();
        // A 0.2 m step just in front of the character.
        ctx.create_box(
            Vec3A::new(0.0, 0.1, 1.5),
            Quat::IDENTITY,
            crate::body::MotionType::Static,
            layers::NON_MOVING,
            Vec3A::new(2.0, 0.1, 1.0),
        );
        let mut ch = standing(&mut ctx);
        ch.set_trace_settings(CharacterVirtualTraceSettings {
            walk_stairs: true,
            ..Default::default()
        });
        let mut white = Vec::new();
        for _ in 0..30 {
            step(&mut ctx, &mut ch, Vec3A::new(0.0, 0.0, 2.0));
            white = of(&traced(&ch), Color::WHITE);
            if white.len() > 4 * 3 {
                break;
            }
        }
        // Up, forward, down, the floor normal (arrows of 3 lines) and the shape on the step;
        // earlier tries may have stopped after the sweep forward.
        assert!(white.len() > 4 * 3, "{}", white.len());
        let (from, to) = white[0];
        assert!(to.y - from.y > 0.2 && (to.x - from.x).abs() < 1e-5);
        assert!(
            white.iter().any(|l| (l.0.y - 0.2).abs() < 0.01),
            "nothing on top of the step"
        );
    }
}
