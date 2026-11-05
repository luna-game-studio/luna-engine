//! Drawing virtual characters: their shape, the contacts that constrain them and the supporting
//! volume. (A rigid `Character` is a body and is drawn with the other bodies.)

use super::{Color, DebugRenderer, draw_shape};
use crate::character::{CharacterVirtual, GroundState};
use crate::math::{Affine3A, Vec3A, to_rvec3, to_vec3a};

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
            draw_shape(r, self.shape(), &com, Vec3A::ONE, color, false, true);
        }
        if settings.draw_supporting_volume {
            let plane = self.supporting_volume();
            let normal = rotation * plane.normal();
            let point = position + to_rvec3(rotation * (-plane.constant() * plane.normal()));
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
}
