//! Drawing soft bodies: vertices, velocities, constraints and predicted bounds.

use super::{BodyDrawSettings, CastShadow, Color, DebugRenderer, SoftBodyConstraintColor};
use crate::math::{Affine3A, RVec3, Real, Vec3A, to_rvec3};
use crate::soft_body::SoftBodyMotionProperties;

/// Draws what `settings` asks for of a soft body whose center of mass transform is `com`.
pub(crate) fn draw_soft_body(
    r: &mut dyn DebugRenderer,
    soft: &SoftBodyMotionProperties,
    com: &Affine3A,
    settings: &BodyDrawSettings,
) {
    let mode = settings.draw_soft_body_constraint_color;
    let s = &**soft.settings();
    let v = soft.vertices();
    let world = |p: Vec3A| to_rvec3(com.transform_point3a(p));
    let pos = |i: u32| world(v[i as usize].position);

    if settings.draw_soft_body_vertices {
        for vertex in v {
            let color = if vertex.inv_mass > 0.0 {
                Color::GREEN
            } else {
                Color::RED
            };
            r.draw_marker(world(vertex.position), color, 0.05);
        }
    }
    if settings.draw_soft_body_vertex_velocities {
        for vertex in v {
            let from = world(vertex.position);
            let to = world(vertex.position + vertex.velocity);
            r.draw_arrow(from, to, Color::YELLOW, 0.01);
        }
    }
    if settings.draw_soft_body_edge_constraints {
        for_each_constraint(
            soft,
            mode,
            |g| s.update_groups[g].edge_end,
            Color::WHITE,
            |i, c| {
                let e = &s.edge_constraints[i];
                r.draw_line(pos(e.vertex[0]), pos(e.vertex[1]), c);
            },
        );
    }
    if settings.draw_soft_body_rods {
        for_each_constraint(
            soft,
            mode,
            |g| s.update_groups[g].rod_stretch_shear_end,
            Color::WHITE,
            |i, c| {
                let rod = &s.rod_stretch_shear_constraints[i];
                r.draw_line(pos(rod.vertex[0]), pos(rod.vertex[1]), c);
            },
        );
    }
    if settings.draw_soft_body_rod_states {
        for_each_constraint(
            soft,
            mode,
            |g| s.update_groups[g].rod_stretch_shear_end,
            Color::ORANGE,
            |i, c| {
                let rod = &s.rod_stretch_shear_constraints[i];
                let center = 0.5 * (pos(rod.vertex[0]) + pos(rod.vertex[1]));
                let w = to_rvec3(soft.rod_angular_velocity(i));
                r.draw_arrow(center, center + w, c, 0.01 * rod.length);
                let frame = Affine3A::from_mat3_translation(
                    (com.matrix3 * crate::math::Mat3A::from_quat(soft.rod_rotation(i))).into(),
                    crate::math::to_vec3a(center).into(),
                );
                r.draw_coordinate_system(&frame, 0.3 * rod.length);
            },
        );
    }
    if settings.draw_soft_body_rod_bend_twist_constraints {
        for_each_constraint(
            soft,
            mode,
            |g| s.update_groups[g].rod_bend_twist_end,
            Color::GREEN,
            |i, c| {
                let [r1, r2] = s.rod_bend_twist_constraints[i].rod;
                let rod1 = &s.rod_stretch_shear_constraints[r1 as usize];
                let rod2 = &s.rod_stretch_shear_constraints[r2 as usize];
                let p = |k: u32| v[k as usize].position;
                let x0 = world(0.4 * p(rod1.vertex[0]) + 0.6 * p(rod1.vertex[1]));
                let x1 = world(0.6 * p(rod2.vertex[0]) + 0.4 * p(rod2.vertex[1]));
                r.draw_line(x0, x1, c);
            },
        );
    }
    if settings.draw_soft_body_bend_constraints {
        for_each_constraint(
            soft,
            mode,
            |g| s.update_groups[g].dihedral_bend_end,
            Color::GREEN,
            |i, c| {
                let [x0, x1, x2, x3] = s.dihedral_bend_constraints[i].vertex.map(pos);
                let mix = |a: RVec3, b: RVec3, t: Real| a * (1.0 - t) + b * t;
                let edge_center = 0.5 * (x0 + x1);
                let c0 = (x0 + x1 + x2) / 3.0;
                let c1 = (x0 + x1 + x3) / 3.0;
                r.draw_arrow(mix(x0, x1, 0.1), mix(x0, x1, 0.9), c, 0.01);
                r.draw_line(edge_center, mix(edge_center, c0, 0.9), c);
                r.draw_line(edge_center, mix(edge_center, c1, 0.9), c);
            },
        );
    }
    if settings.draw_soft_body_volume_constraints {
        for_each_constraint(
            soft,
            mode,
            |g| s.update_groups[g].volume_end,
            Color::YELLOW,
            |i, c| {
                let [x1, x2, x3, x4] = s.volume_constraints[i].vertex.map(pos);
                let on = CastShadow::On;
                r.draw_triangle(x1, x3, x2, c, on);
                r.draw_triangle(x2, x3, x4, c, on);
                r.draw_triangle(x1, x4, x3, c, on);
                r.draw_triangle(x1, x2, x4, c, on);
            },
        );
    }
    if settings.draw_soft_body_skin_constraints && !s.skinned_constraints.is_empty() {
        let skin_positions: Vec<Vec3A> = soft.skinned_vertex_positions().collect();
        let skin_normals: Vec<Vec3A> = soft.skinned_vertex_normals().collect();
        let (skin_position, skin_rotation) = soft.skinned_vertex_transform();
        let skin = |p: Vec3A| skin_position + to_rvec3(skin_rotation * p);
        for_each_constraint(
            soft,
            mode,
            |g| s.update_groups[g].skinned_end,
            Color::ORANGE,
            |i, c| {
                let k = s.skinned_constraints[i].vertex;
                let (p, n) = (skin_positions[k as usize], skin_normals[k as usize]);
                r.draw_arrow(skin(p), skin(p + 0.1 * n), c, 0.01);
                r.draw_line(skin(p), pos(k), Color::BLUE);
            },
        );
    }
    if settings.draw_soft_body_lra_constraints {
        for_each_constraint(
            soft,
            mode,
            |g| s.update_groups[g].lra_end,
            Color::GREY,
            |i, c| {
                let l = &s.lra_constraints[i];
                r.draw_line(pos(l.vertex[0]), pos(l.vertex[1]), c);
            },
        );
    }
    if settings.draw_soft_body_predicted_bounds {
        r.draw_wire_box_transformed(com, soft.local_predicted_bounds(), Color::RED);
    }
}

/// Calls `draw` for every constraint of one kind, group by group, with its color: `base` for
/// [`SoftBodyConstraintColor::ConstraintType`], a color per group otherwise (the last group gets
/// color 0), darkened by the position in the group for
/// [`SoftBodyConstraintColor::ConstraintOrder`].
fn for_each_constraint(
    soft: &SoftBodyMotionProperties,
    mode: SoftBodyConstraintColor,
    end: impl Fn(usize) -> u32,
    base: Color,
    mut draw: impl FnMut(usize, Color),
) {
    let groups = &soft.settings().update_groups;
    let mut start = 0;
    for i in 0..groups.len() {
        let end = end(i);
        let group_color = match mode {
            SoftBodyConstraintColor::ConstraintType => base,
            _ => Color::distinct((groups.len() - i - 1) as u32),
        };
        for idx in start..end {
            let color = match mode {
                SoftBodyConstraintColor::ConstraintOrder => {
                    group_color.scaled((idx - start) as f32 / (end - start) as f32)
                }
                _ => group_color,
            };
            draw(idx as usize, color);
        }
        start = end;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::debug::{DebugRendererRecorder, RecordedFrame};
    use crate::math::Quat;
    use crate::soft_body::{
        Edge, SoftBodyCreationSettings, SoftBodySharedSettings, Vertex, Volume,
    };
    use std::sync::Arc;

    fn two_vertex_settings() -> SoftBodySharedSettings {
        let mut s = SoftBodySharedSettings::default();
        s.vertices = vec![
            Vertex::new(Vec3A::new(0.0, 0.0, 0.0).into(), 1.0),
            Vertex::new(Vec3A::new(2.0, 0.0, 0.0).into(), 0.0),
        ];
        s.edge_constraints = vec![Edge::new(0, 1, 0.0)];
        s.optimize();
        s
    }

    fn record(
        soft: &SoftBodyMotionProperties,
        com: &Affine3A,
        s: &BodyDrawSettings,
    ) -> RecordedFrame {
        let mut rec = DebugRendererRecorder::new(Vec::new());
        draw_soft_body(&mut rec, soft, com, s);
        rec.current_frame().clone()
    }

    fn soft_body(settings: SoftBodySharedSettings) -> SoftBodyMotionProperties {
        let c = SoftBodyCreationSettings::new(
            Arc::new(settings),
            RVec3::ZERO,
            Quat::IDENTITY,
            Default::default(),
        );
        SoftBodyMotionProperties::new(&c)
    }

    fn nothing() -> BodyDrawSettings {
        BodyDrawSettings {
            draw_shape: false,
            ..Default::default()
        }
    }

    #[test]
    fn an_edge_draws_one_line_between_its_vertices_in_world_space() {
        let soft = soft_body(two_vertex_settings());
        let com = Affine3A::from_translation(glam::Vec3::new(0.0, 5.0, 0.0));
        // The vertices are stored relative to the center of mass, which sits between them.
        let world: Vec<RVec3> = soft
            .vertices()
            .iter()
            .map(|v| to_rvec3(com.transform_point3a(v.position)))
            .collect();
        let s = BodyDrawSettings {
            draw_soft_body_edge_constraints: true,
            ..nothing()
        };
        let f = record(&soft, &com, &s);
        assert_eq!(f.lines.len(), 1);
        assert_eq!((f.lines[0].from, f.lines[0].to), (world[0], world[1]));
        assert_eq!(f.lines[0].color, Color::WHITE);
        assert!(((world[1] - world[0]).length() - 2.0).abs() < 1e-6);
        assert!(world.iter().all(|p| (p.y - 5.0).abs() < 1e-6));
    }

    #[test]
    fn vertices_draw_a_green_marker_when_free_and_red_when_kinematic() {
        let soft = soft_body(two_vertex_settings());
        let s = BodyDrawSettings {
            draw_soft_body_vertices: true,
            ..nothing()
        };
        let f = record(&soft, &Affine3A::IDENTITY, &s);
        // A marker is three lines.
        assert_eq!(f.lines.len(), 6);
        assert_eq!(f.lines[0].color, Color::GREEN);
        assert_eq!(f.lines[3].color, Color::RED);
        let center = 0.5 * (f.lines[3].from + f.lines[3].to);
        let expected = to_rvec3(soft.vertices()[1].position);
        assert!((center - expected).length() < 1e-6);
    }

    #[test]
    fn a_volume_constraint_draws_the_four_faces_of_its_tetrahedron() {
        let mut s = SoftBodySharedSettings::default();
        for p in [
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, 0.0, 1.0],
        ] {
            s.vertices.push(Vertex::new(glam::Vec3::from_array(p), 1.0));
        }
        s.volume_constraints = vec![Volume::new([0, 1, 2, 3], 0.0)];
        s.optimize();
        let soft = soft_body(s);
        let d = BodyDrawSettings {
            draw_soft_body_volume_constraints: true,
            draw_soft_body_predicted_bounds: true,
            ..nothing()
        };
        let f = record(&soft, &Affine3A::IDENTITY, &d);
        assert_eq!(f.triangles.len(), 4);
        assert!(f.triangles.iter().all(|t| t.color == Color::YELLOW));
        // The predicted bounds are a wire box of 12 lines.
        assert_eq!(f.lines.len(), 12);
    }

    #[test]
    fn constraint_order_darkens_later_constraints_of_a_group() {
        let mut s = SoftBodySharedSettings::default();
        for x in 0..4 {
            s.vertices
                .push(Vertex::new(glam::Vec3::new(x as f32, 0.0, 0.0), 1.0));
        }
        s.edge_constraints = (0..3).map(|i| Edge::new(i, i + 1, 0.0)).collect();
        s.optimize();
        let soft = soft_body(s);
        let d = BodyDrawSettings {
            draw_soft_body_edge_constraints: true,
            draw_soft_body_constraint_color: SoftBodyConstraintColor::ConstraintOrder,
            ..nothing()
        };
        let f = record(&soft, &Affine3A::IDENTITY, &d);
        assert_eq!(f.lines.len(), 3);
        let brightness: Vec<u32> = f
            .lines
            .iter()
            .map(|l| l.color.r as u32 + l.color.g as u32 + l.color.b as u32)
            .collect();
        assert!(
            brightness.windows(2).all(|w| w[0] <= w[1]),
            "{brightness:?}"
        );
        // The first constraint of a group is black.
        assert_eq!(brightness[0], 0);
    }
}
