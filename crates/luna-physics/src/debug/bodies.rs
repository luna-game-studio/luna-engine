//! Drawing the bodies of a world.

use super::shapes::{draw_shape_outlines, shape_type_color};
use super::{
    Color, DebugRenderer, draw_shape, draw_shape_get_support_function,
    draw_shape_get_supporting_face,
};
use crate::body::{Body, MotionProperties, MotionType};
use crate::geometry::AABox;
use crate::math::{Affine3A, Vec3A, to_rvec3};
use crate::world::PhysicsWorld;

/// How [`PhysicsWorld::draw_bodies`] colors shapes (sensors are always yellow).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ShapeColor {
    /// A distinct color per body.
    InstanceColor,
    /// Each shape type its own color.
    ShapeTypeColor,
    /// Static grey, kinematic green, dynamic a distinct color per body.
    #[default]
    MotionTypeColor,
    /// Static grey, kinematic green, dynamic yellow; sleeping bodies red.
    SleepColor,
    /// Static grey, moving bodies a distinct color per simulation island (light grey when
    /// sleeping).
    IslandColor,
    /// The debug color of each material.
    MaterialColor,
}

/// How soft body constraints are colored.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum SoftBodyConstraintColor {
    /// A color per constraint type.
    #[default]
    ConstraintType,
    /// A color per parallel update group.
    ConstraintGroup,
    /// A color per position in the solve order.
    ConstraintOrder,
}

/// What [`PhysicsWorld::draw_bodies`] draws; every flag of Jolt's `BodyManager::DrawSettings`
/// plus the outline flags of its mesh, height field and convex hull shapes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct BodyDrawSettings {
    /// The support function convex collision runs on.
    pub draw_get_support_function: bool,
    /// With the support function, the sampled directions and the points they map to.
    pub draw_support_direction: bool,
    /// The faces collision detection finds for sampled directions.
    pub draw_get_supporting_face: bool,
    pub draw_shape: bool,
    pub draw_shape_wireframe: bool,
    pub draw_shape_color: ShapeColor,
    /// The edges of every mesh and height field triangle: active edges as green arrows, the
    /// others grey.
    pub draw_triangle_outlines: bool,
    /// The face edges of convex hulls (grey).
    pub draw_face_outlines: bool,
    /// Mesh triangles colored by the leaf of the mesh tree they are in, one color per leaf.
    pub draw_mesh_triangle_groups: bool,
    pub draw_bounding_box: bool,
    pub draw_center_of_mass_transform: bool,
    pub draw_world_transform: bool,
    /// Linear (green) and angular (red) velocity.
    pub draw_velocity: bool,
    /// A box with the same mass and inertia, and the mass.
    pub draw_mass_and_inertia: bool,
    /// The sleep timer and test spheres of awake dynamic bodies.
    pub draw_sleep_stats: bool,
    pub draw_soft_body_vertices: bool,
    pub draw_soft_body_vertex_velocities: bool,
    pub draw_soft_body_edge_constraints: bool,
    pub draw_soft_body_bend_constraints: bool,
    pub draw_soft_body_volume_constraints: bool,
    pub draw_soft_body_skin_constraints: bool,
    pub draw_soft_body_lra_constraints: bool,
    pub draw_soft_body_rods: bool,
    /// Rod orientations and angular velocities.
    pub draw_soft_body_rod_states: bool,
    pub draw_soft_body_rod_bend_twist_constraints: bool,
    pub draw_soft_body_predicted_bounds: bool,
    pub draw_soft_body_constraint_color: SoftBodyConstraintColor,
}

impl Default for BodyDrawSettings {
    fn default() -> Self {
        Self {
            draw_get_support_function: false,
            draw_support_direction: false,
            draw_get_supporting_face: false,
            draw_shape: true,
            draw_shape_wireframe: false,
            draw_shape_color: ShapeColor::MotionTypeColor,
            draw_triangle_outlines: false,
            draw_face_outlines: false,
            draw_mesh_triangle_groups: false,
            draw_bounding_box: false,
            draw_center_of_mass_transform: false,
            draw_world_transform: false,
            draw_velocity: false,
            draw_mass_and_inertia: false,
            draw_sleep_stats: false,
            draw_soft_body_vertices: false,
            draw_soft_body_vertex_velocities: false,
            draw_soft_body_edge_constraints: false,
            draw_soft_body_bend_constraints: false,
            draw_soft_body_volume_constraints: false,
            draw_soft_body_skin_constraints: false,
            draw_soft_body_lra_constraints: false,
            draw_soft_body_rods: false,
            draw_soft_body_rod_states: false,
            draw_soft_body_rod_bend_twist_constraints: false,
            draw_soft_body_predicted_bounds: false,
            draw_soft_body_constraint_color: SoftBodyConstraintColor::ConstraintType,
        }
    }
}

/// Decides which bodies [`PhysicsWorld::draw_bodies`] draws.
pub trait BodyDrawFilter {
    fn should_draw(&self, body: &Body) -> bool;
}

impl<F: Fn(&Body) -> bool> BodyDrawFilter for F {
    fn should_draw(&self, body: &Body) -> bool {
        self(body)
    }
}

/// The color a body's shape is drawn with.
fn body_color(body: &Body, mode: ShapeColor) -> Color {
    if body.is_sensor() {
        return Color::YELLOW;
    }
    let index = body.id().index();
    let active = body.is_active();
    match (mode, body.motion_type()) {
        (ShapeColor::InstanceColor, _) => Color::distinct(index),
        (ShapeColor::ShapeTypeColor, _) => shape_type_color(body.shape().sub_type()),
        (ShapeColor::MaterialColor, _) => Color::WHITE,
        (_, MotionType::Static) => Color::GREY,
        (ShapeColor::MotionTypeColor, MotionType::Kinematic) => Color::GREEN,
        (ShapeColor::MotionTypeColor, MotionType::Dynamic) => Color::distinct(index),
        (ShapeColor::SleepColor, MotionType::Kinematic) if active => Color::GREEN,
        (ShapeColor::SleepColor, MotionType::Dynamic) if active => Color::YELLOW,
        (ShapeColor::SleepColor, _) => Color::RED,
        (ShapeColor::IslandColor, _) => match body.motion_properties().map(|m| m.island_index()) {
            Some(i) if i != MotionProperties::INACTIVE => Color::distinct(i),
            _ => Color::LIGHT_GREY,
        },
    }
}

/// Edge lengths of the solid box with `mass` and principal moments of inertia `diagonal`.
fn equivalent_solid_box_size(mass: f32, diagonal: Vec3A) -> Vec3A {
    // A box's inertia diagonal is mass / 12 * (y^2 + z^2, x^2 + z^2, x^2 + y^2).
    let d = diagonal * (12.0 / mass);
    Vec3A::new(
        (0.5 * (-d.x + d.y + d.z)).sqrt(),
        (0.5 * (d.x - d.y + d.z)).sqrt(),
        (0.5 * (d.x + d.y - d.z)).sqrt(),
    )
}

impl PhysicsWorld {
    /// Draws the bodies in the broadphase that `filter` accepts, as `settings` asks.
    pub fn draw_bodies(
        &self,
        settings: &BodyDrawSettings,
        r: &mut dyn DebugRenderer,
        filter: Option<&dyn BodyDrawFilter>,
    ) {
        for body in self.bodies().iter() {
            if !body.is_in_broad_phase() || filter.is_some_and(|f| !f.should_draw(body)) {
                continue;
            }
            self.draw_body(settings, r, body);
        }
    }

    fn draw_body(&self, s: &BodyDrawSettings, r: &mut dyn DebugRenderer, body: &Body) {
        let color = body_color(body, s.draw_shape_color);
        let com = body.center_of_mass_transform();
        let shape = body.shape();
        if s.draw_get_support_function {
            draw_shape_get_support_function(
                r,
                &**shape,
                &com,
                Vec3A::ONE,
                color,
                s.draw_support_direction,
            );
        }
        if s.draw_get_supporting_face {
            draw_shape_get_supporting_face(r, &**shape, &com, Vec3A::ONE);
        }
        if s.draw_shape {
            let wireframe = s.draw_shape_wireframe || body.is_sensor();
            let materials = s.draw_shape_color == ShapeColor::MaterialColor;
            let groups = s.draw_mesh_triangle_groups;
            draw_shape(
                r,
                shape,
                &com,
                Vec3A::ONE,
                color,
                materials,
                groups,
                wireframe,
            );
        }
        if s.draw_triangle_outlines || s.draw_face_outlines {
            let (triangles, faces) = (s.draw_triangle_outlines, s.draw_face_outlines);
            draw_shape_outlines(r, &**shape, &com, Vec3A::ONE, triangles, faces);
        }
        if s.draw_bounding_box {
            r.draw_wire_box(body.world_space_bounds(), color);
        }
        if s.draw_center_of_mass_transform {
            r.draw_coordinate_system(&com, 0.2);
        }
        if s.draw_world_transform {
            r.draw_coordinate_system(&body.world_transform(), 0.2);
        }
        let pos = body.center_of_mass_position();
        if s.draw_velocity {
            r.draw_arrow(
                pos,
                pos + to_rvec3(body.linear_velocity()),
                Color::GREEN,
                0.1,
            );
            r.draw_arrow(
                pos,
                pos + to_rvec3(body.angular_velocity()),
                Color::RED,
                0.1,
            );
        }
        let mp = body.motion_properties();
        if s.draw_mass_and_inertia && body.is_dynamic() {
            let mp = mp.unwrap();
            let inv_inertia = mp.local_space_inverse_inertia();
            let diagonal = Vec3A::new(
                inv_inertia.x_axis.x,
                inv_inertia.y_axis.y,
                inv_inertia.z_axis.z,
            );
            if mp.inverse_mass() > 0.0 && diagonal.cmpne(Vec3A::ZERO).all() {
                let mass = 1.0 / mp.inverse_mass();
                let inertia = crate::shape::MassProperties {
                    mass,
                    inertia: inv_inertia.inverse(),
                };
                if let Some((rotation, moments)) = inertia.decompose_principal_moments_of_inertia()
                {
                    let size = equivalent_solid_box_size(mass, moments);
                    let m = com * Affine3A::from_mat3(rotation.into());
                    r.draw_wire_box_transformed(
                        &m,
                        &AABox::new(-0.5 * size, 0.5 * size),
                        Color::ORANGE,
                    );
                    r.draw_text_3d(pos, &format!("{mass:.2}"), Color::ORANGE, 0.2);
                }
            }
        }
        if s.draw_sleep_stats && body.is_dynamic() && body.is_active() {
            let mp = mp.unwrap();
            let timer = mp.sleep_test_timer();
            let g = (255.0 * timer / self.settings().time_before_sleep).clamp(0.0, 255.0) as u8;
            let sleep_color = Color::new(0, 255 - g, g);
            r.draw_text_3d(pos, &format!("t: {timer:.1}"), sleep_color, 0.2);
            let (offset, spheres) = mp.sleep_test_spheres();
            for sphere in spheres {
                r.draw_marker(offset + to_rvec3(sphere.center), sleep_color, sphere.radius);
            }
        }
        if let Some(soft) = body.soft_body() {
            super::soft_body::draw_soft_body(r, soft, &com, s);
        }
    }
}
