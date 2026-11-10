//! Physics debug drawing through the renderer's overlay: each frame the enabled parts of the
//! world (bodies, constraints, contacts, broadphase, what the step drew), virtual characters
//! (with their traces) and ragdoll skeletons are written into `luna_renderer::LineSet` entities,
//! shapes as `luna_renderer::DebugBatch` entities drawn by them.

use std::sync::{Arc, Mutex};

use luna_ecs::{Entity, QueryState, Registry, component};
use luna_physics::debug::{
    Batch, BodyDrawSettings, CastShadow, Color, CullMode, DebugGeometryCache, DebugRenderer,
    DebugTriangle, DebugVertex, DrawMode, GeometryRef, ShapeColor, SoftBodyConstraintColor,
    StepDrawSettings,
};
use luna_physics::debug::{
    CharacterVirtualDrawSettings, CharacterVirtualTraceSettings, SkeletonPoseDrawSettings,
};
use luna_physics::geometry::AABox;
use luna_physics::math::{Affine3A, RVec3, Vec3A, to_vec3a};
use luna_physics::skeleton::SkeletonPose;
use luna_renderer::{Camera, DebugCull, DebugDraw, DebugDrawVertex, LineSet, spawn_debug_batch};
use luna_scene::Transform;
use serde_json::{Map, Value, json};

use crate::{PHYSICS, Physics};

/// What physics debug drawing shows, in the form drawing uses
/// ([`PhysicsDebugSettings::to_draw`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct DrawSettings {
    pub enabled: bool,
    /// What each body draws (its shape by default).
    pub bodies: BodyDrawSettings,
    pub constraints: bool,
    pub constraint_limits: bool,
    pub constraint_reference_frames: bool,
    /// The contact constraints of the last step.
    pub contacts: bool,
    /// The bounds of the broadphase tree nodes.
    pub broad_phase: bool,
    /// What the step draws while it runs (contact points, supporting faces, contact point
    /// reduction, manifolds, linear cast sweeps, internal edge removal, height field walks,
    /// submerged volumes of applied buoyancy); drawn from the next update on.
    pub step: StepDrawSettings,
    /// Virtual characters' shapes, colored by ground state (rigid characters are bodies).
    pub characters: bool,
    /// The pose of every ragdoll as a skeleton.
    pub skeletons: bool,
    /// Hair (`luna.physics_hair`): the simulated rods and the render strands, from a state read
    /// back asynchronously (a frame or more late).
    pub hair: bool,
    /// The hair's velocity and density grid too.
    pub hair_grid: bool,
    /// What virtual characters draw while they move (constraints, stair walks, sticking to the
    /// floor, the supporting volume); drawn from their next update on.
    pub character_traces: CharacterVirtualTraceSettings,
    /// Hide what is behind scene geometry (text is always on top).
    pub depth_test: bool,
}

impl Default for DrawSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            bodies: BodyDrawSettings {
                draw_shape_wireframe: true,
                ..BodyDrawSettings::default()
            },
            constraints: true,
            constraint_limits: true,
            constraint_reference_frames: false,
            contacts: false,
            broad_phase: false,
            step: StepDrawSettings::default(),
            characters: true,
            skeletons: false,
            hair: true,
            hair_grid: false,
            character_traces: CharacterVirtualTraceSettings::default(),
            depth_test: true,
        }
    }
}

/// Physics debug drawing's cache: the settings it last drew with, the line sets and batches it
/// drew and the geometry it made. What it draws is the Registry's [`PhysicsDebugSettings`].
#[derive(Default)]
pub struct PhysicsDebugDraw {
    pub(crate) settings: DrawSettings,
    cache: DebugGeometryCache,
    released: Arc<Mutex<Vec<Entity>>>,
    /// The `LineSet` entities it writes each frame.
    sets: Vec<Entity>,
    /// It drew since it was last turned off.
    active: bool,
}

/// A `DebugBatch` entity; dropping the last reference queues it to be despawned.
struct OverlayBatch {
    id: Entity,
    released: Arc<Mutex<Vec<Entity>>>,
}

impl Drop for OverlayBatch {
    fn drop(&mut self) {
        self.released.lock().unwrap().push(self.id);
    }
}

/// Draws into the renderer overlay.
struct Overlay<'a> {
    registry: &'a mut Registry,
    draw: DebugDraw,
    state: &'a mut PhysicsDebugDraw,
    camera: Option<Vec3A>,
}

fn v3(p: RVec3) -> glam::Vec3 {
    to_vec3a(p).into()
}

impl Overlay<'_> {
    fn batch(&mut self, vertices: Vec<DebugDrawVertex>, indices: &[u32]) -> Batch {
        let id = spawn_debug_batch(self.registry, &vertices, indices);
        Arc::new(OverlayBatch {
            id,
            released: self.state.released.clone(),
        })
    }
}

impl DebugRenderer for Overlay<'_> {
    fn draw_line(&mut self, from: RVec3, to: RVec3, color: Color) {
        let depth = self.state.settings.depth_test;
        self.draw.line(v3(from), v3(to), color.to_array(), depth);
    }

    fn draw_triangle(&mut self, v1: RVec3, v2: RVec3, v3_: RVec3, color: Color, s: CastShadow) {
        let depth = self.state.settings.depth_test;
        let (a, b, c, color) = (v3(v1), v3(v2), v3(v3_), color.to_array());
        match s {
            CastShadow::On => self.draw.triangle_casting_shadow(a, b, c, color, depth),
            CastShadow::Off => self.draw.triangle(a, b, c, color, depth),
        }
    }

    fn create_triangle_batch(&mut self, triangles: &[DebugTriangle]) -> Batch {
        let vertices = triangles
            .iter()
            .flat_map(|t| t.v)
            .map(|v| DebugDrawVertex {
                position: v.position,
                color: v.color.to_array(),
            })
            .collect();
        let indices: Vec<u32> = (0..3 * triangles.len() as u32).collect();
        self.batch(vertices, &indices)
    }

    fn create_triangle_batch_indexed(
        &mut self,
        vertices: &[DebugVertex],
        indices: &[u32],
    ) -> Batch {
        let vertices = vertices
            .iter()
            .map(|v| DebugDrawVertex {
                position: v.position,
                color: v.color.to_array(),
            })
            .collect();
        self.batch(vertices, indices)
    }

    fn draw_geometry(
        &mut self,
        model: &Affine3A,
        world_bounds: &AABox,
        lod_scale_sq: f32,
        color: Color,
        geometry: &GeometryRef,
        cull: CullMode,
        cast_shadow: CastShadow,
        mode: DrawMode,
    ) {
        let lod = match self.camera {
            Some(camera) => geometry.lod(camera, world_bounds, lod_scale_sq),
            None => &geometry.lods[0],
        };
        let Some(batch) = lod.batch.downcast_ref::<OverlayBatch>() else {
            return;
        };
        let cull = match cull {
            CullMode::CullBackFace => DebugCull::Back,
            CullMode::CullFrontFace => DebugCull::Front,
            CullMode::Off => DebugCull::None,
        };
        let depth = self.state.settings.depth_test;
        let wireframe = mode == DrawMode::Wireframe;
        let (m, color) = (glam::Mat4::from(*model), color.to_array());
        match cast_shadow {
            CastShadow::On => self
                .draw
                .draw_batch_casting_shadow(batch.id, m, color, cull, wireframe, depth),
            CastShadow::Off => self
                .draw
                .draw_batch(batch.id, m, color, cull, wireframe, depth),
        }
    }

    fn draw_text_3d(&mut self, position: RVec3, text: &str, color: Color, height: f32) {
        self.draw.text(v3(position), text, color.to_array(), height);
    }

    fn geometry_cache(&mut self) -> &mut DebugGeometryCache {
        &mut self.state.cache
    }
}

/// The position of the active camera, for choosing levels of detail.
fn camera_position(
    registry: &mut Registry,
    cameras: &mut QueryState<(&Transform, &Camera)>,
) -> Option<Vec3A> {
    let mut eye = None;
    cameras.for_each(registry, |(t, c)| {
        if eye.is_none() && c.active != 0 {
            eye = Some(Vec3A::from_array(t.translation));
        }
    });
    eye
}

/// Gives every virtual character `traces` (only those that differ are changed).
fn set_character_traces(physics: &mut Physics, traces: CharacterVirtualTraceSettings) {
    for c in physics.objects.characters.values_mut() {
        if let crate::character::Kind::Virtual(v) = &mut c.kind
            && v.trace_settings() != traces
        {
            v.set_trace_settings(traces);
        }
    }
}

/// Despawns the line sets and batches debug drawing made and turns step drawing and traces off,
/// once after it drew; the settings stay.
pub(crate) fn release(registry: &mut Registry) {
    let Some(mut state) = crate::debug_draw_of_mut(registry) else {
        return;
    };
    if !state.active {
        return;
    }
    state.active = false;
    // Dropping the cached geometry releases its batches.
    state.cache = DebugGeometryCache::new();
    let mut gone: Vec<_> = state.released.lock().unwrap().drain(..).collect();
    gone.append(&mut state.sets);
    if let Some(mut p) = crate::physics_of_mut(registry) {
        if p.world.step_draw_settings().any() {
            p.world.set_step_draw_settings(StepDrawSettings::default());
        }
        set_character_traces(&mut p, CharacterVirtualTraceSettings::default());
    }
    for e in gone {
        registry.despawn(e);
    }
}

/// `PostUpdate`, after sync-out: writes what the singleton's [`PhysicsDebugSettings`] ask for
/// into its line sets. Without the renderer's components (no `LineSet`) or while disabled it does
/// nothing; turning it off (or removing the component) despawns its line sets and batches.
pub fn debug_draw(registry: &mut Registry, cameras: &mut QueryState<(&Transform, &Camera)>) {
    if crate::debug_draw_of(registry).is_none() {
        return;
    }
    let wanted = (registry.find_singleton(PHYSICS))
        .and_then(|p| registry.get::<PhysicsDebugSettings>(p).copied())
        .filter(|s| s.enabled);
    let Some(wanted) = wanted else {
        release(registry);
        return;
    };
    if registry.component_id::<LineSet>().is_none() || crate::physics_of(registry).is_none() {
        return;
    }
    let camera = camera_position(registry, cameras);
    let mut state = crate::take_debug_draw(registry).unwrap();
    state.active = true;
    let mut physics = crate::take_physics(registry).unwrap();
    let hairs = crate::hair::take_hairs(registry);
    state.settings = wanted.to_draw();
    let s = state.settings;
    if physics.world.step_draw_settings() != s.step {
        physics.world.set_step_draw_settings(s.step);
    }
    set_character_traces(&mut physics, s.character_traces);
    let w = &physics.world;
    let mut r = Overlay {
        registry,
        draw: DebugDraw::default(),
        state: &mut state,
        camera,
    };
    w.draw_bodies(&s.bodies, &mut r, None);
    if s.constraints {
        w.draw_constraints(&mut r);
    }
    if s.constraint_limits {
        w.draw_constraint_limits(&mut r);
    }
    if s.constraint_reference_frames {
        w.draw_constraint_reference_frame(&mut r);
    }
    if s.contacts {
        w.draw_contact_manifolds(&mut r);
    }
    if s.broad_phase {
        w.draw_broad_phase(&mut r, false);
    }
    w.draw_step(&mut r);
    for c in physics.objects.characters.values() {
        if let crate::character::Kind::Virtual(v) = &c.kind {
            if s.characters {
                v.draw(&CharacterVirtualDrawSettings::default(), &mut r);
            }
            v.draw_trace(&mut r);
        }
    }
    if s.skeletons {
        for o in physics.objects.ragdolls.values() {
            let mut pose = SkeletonPose::new(o.ragdoll.settings().skeleton.clone());
            o.ragdoll.get_pose(w, &mut pose);
            pose.draw(
                &SkeletonPoseDrawSettings::default(),
                &mut r,
                &Affine3A::IDENTITY,
            );
        }
    }
    if s.hair
        && let Some(hairs) = &hairs
    {
        hairs.draw(&mut r, s.hair_grid);
    }
    r.next_frame();
    let draw = std::mem::take(&mut r.draw);
    draw.write(registry, &mut state.sets);
    for e in state.released.lock().unwrap().drain(..) {
        registry.despawn(e);
    }
    crate::put_physics(registry, physics);
    crate::put_debug_draw(registry, state);
    if let Some(hairs) = hairs {
        crate::hair::put_hairs(registry, hairs);
    }
}

/// One boolean setting: its name (a field of [`PhysicsDebugSettings`]) and where it is in the
/// component and in the settings drawing uses.
type Flag = (
    &'static str,
    fn(&mut PhysicsDebugSettings) -> &mut bool,
    fn(&mut DrawSettings) -> &mut bool,
);

/// The component with one `bool` per flag, the flag table and the component with every flag off.
macro_rules! debug_settings {
    ($($name:ident => $d:ident $(. $path:ident)+),* $(,)?) => {
        component! {
            /// What physics debug drawing shows, on the `luna.physics` singleton; drawn into the
            /// renderer's debug overlay each frame. `enabled` turns it on. Per body:
            /// `shapes`, `wireframe` (the default), `bounding_boxes`, `center_of_mass`,
            /// `world_transform`, `velocity`, `mass_and_inertia`, `sleep_stats`,
            /// `support_function`, `support_direction`, `supporting_face`,
            /// `triangle_outlines`, `face_outlines`, `mesh_triangle_groups` and every soft body
            /// part (`soft_body_*`); `constraints` with their `constraint_limits` and
            /// `constraint_reference_frames`; the `contacts` of the last step; the `broad_phase`
            /// tree bounds; `hair` and its `hair_grid`; what the step draws while it runs
            /// (`step_*`: contact points, supporting faces, contact point reduction, manifolds,
            /// linear cast sweeps, internal edge removal, height field walks, submerged
            /// volumes); virtual `characters`, ragdoll `skeletons` and what characters draw while
            /// they move (`character_*`). `depth_test` hides what is behind scene geometry.
            /// `shape_color` colors shapes by 0 instance, 1 shape type, 2 motion type (the
            /// default), 3 sleep, 4 island or 5 material; `soft_body_constraint_color` colors
            /// soft body constraints by 0 type (the default), 1 group or 2 order; another value
            /// reads as the default.
            pub struct PhysicsDebugSettings {
                $(pub $name: bool,)*
                pub shape_color: u32,
                pub soft_body_constraint_color: u32,
            }
        }

        const FLAGS: &[Flag] = &[$((stringify!($name), |s| &mut s.$name, |$d| &mut $d$(.$path)+)),*];

        const OFF: PhysicsDebugSettings = PhysicsDebugSettings {
            $($name: false,)*
            shape_color: 0,
            soft_body_constraint_color: 0,
        };
    };
}

debug_settings! {
    enabled => d.enabled,
    shapes => d.bodies.draw_shape,
    wireframe => d.bodies.draw_shape_wireframe,
    bounding_boxes => d.bodies.draw_bounding_box,
    center_of_mass => d.bodies.draw_center_of_mass_transform,
    world_transform => d.bodies.draw_world_transform,
    velocity => d.bodies.draw_velocity,
    mass_and_inertia => d.bodies.draw_mass_and_inertia,
    sleep_stats => d.bodies.draw_sleep_stats,
    support_function => d.bodies.draw_get_support_function,
    support_direction => d.bodies.draw_support_direction,
    supporting_face => d.bodies.draw_get_supporting_face,
    triangle_outlines => d.bodies.draw_triangle_outlines,
    face_outlines => d.bodies.draw_face_outlines,
    mesh_triangle_groups => d.bodies.draw_mesh_triangle_groups,
    soft_body_vertices => d.bodies.draw_soft_body_vertices,
    soft_body_vertex_velocities => d.bodies.draw_soft_body_vertex_velocities,
    soft_body_edge_constraints => d.bodies.draw_soft_body_edge_constraints,
    soft_body_bend_constraints => d.bodies.draw_soft_body_bend_constraints,
    soft_body_volume_constraints => d.bodies.draw_soft_body_volume_constraints,
    soft_body_skin_constraints => d.bodies.draw_soft_body_skin_constraints,
    soft_body_lra_constraints => d.bodies.draw_soft_body_lra_constraints,
    soft_body_rods => d.bodies.draw_soft_body_rods,
    soft_body_rod_states => d.bodies.draw_soft_body_rod_states,
    soft_body_rod_bend_twist_constraints => d.bodies.draw_soft_body_rod_bend_twist_constraints,
    soft_body_predicted_bounds => d.bodies.draw_soft_body_predicted_bounds,
    constraints => d.constraints,
    constraint_limits => d.constraint_limits,
    constraint_reference_frames => d.constraint_reference_frames,
    contacts => d.contacts,
    broad_phase => d.broad_phase,
    hair => d.hair,
    hair_grid => d.hair_grid,
    step_contact_points => d.step.contact_point,
    step_supporting_faces => d.step.supporting_faces,
    step_contact_point_reduction => d.step.contact_point_reduction,
    step_contact_manifolds => d.step.contact_manifolds,
    step_linear_cast => d.step.motion_quality_linear_cast,
    step_internal_edge_removal => d.step.internal_edge_removal,
    step_height_field_walk => d.step.height_field_walk,
    step_submerged_volumes => d.step.submerged_volumes,
    characters => d.characters,
    skeletons => d.skeletons,
    character_constraints => d.character_traces.constraints,
    character_walk_stairs => d.character_traces.walk_stairs,
    character_stick_to_floor => d.character_traces.stick_to_floor,
    character_supporting_volume => d.character_traces.supporting_volume,
    depth_test => d.depth_test,
}

const SHAPE_COLORS: [(&str, ShapeColor); 6] = [
    ("instance", ShapeColor::InstanceColor),
    ("shape_type", ShapeColor::ShapeTypeColor),
    ("motion_type", ShapeColor::MotionTypeColor),
    ("sleep", ShapeColor::SleepColor),
    ("island", ShapeColor::IslandColor),
    ("material", ShapeColor::MaterialColor),
];

const CONSTRAINT_COLORS: [(&str, SoftBodyConstraintColor); 3] = [
    ("type", SoftBodyConstraintColor::ConstraintType),
    ("group", SoftBodyConstraintColor::ConstraintGroup),
    ("order", SoftBodyConstraintColor::ConstraintOrder),
];

/// The index of `v` in `table`.
fn index_of<T: PartialEq>(table: &[(&'static str, T)], v: &T) -> u32 {
    table.iter().position(|e| e.1 == *v).unwrap_or(0) as u32
}

fn names<T>(table: &[(&'static str, T)]) -> String {
    let names: Vec<&str> = table.iter().map(|c| c.0).collect();
    names.join(", ")
}

impl Default for PhysicsDebugSettings {
    /// Off; once enabled, body wireframes, constraints and their limits, characters and hair,
    /// depth tested.
    fn default() -> Self {
        let (mut s, mut d) = (OFF, DrawSettings::default());
        for (_, flag, draw) in FLAGS {
            *flag(&mut s) = *draw(&mut d);
        }
        s.shape_color = index_of(&SHAPE_COLORS, &d.bodies.draw_shape_color);
        s.soft_body_constraint_color = index_of(
            &CONSTRAINT_COLORS,
            &d.bodies.draw_soft_body_constraint_color,
        );
        s
    }
}

impl PhysicsDebugSettings {
    /// The settings drawing uses.
    pub(crate) fn to_draw(self) -> DrawSettings {
        let (mut s, mut d) = (self, DrawSettings::default());
        for (_, flag, draw) in FLAGS {
            *draw(&mut d) = *flag(&mut s);
        }
        if let Some(c) = SHAPE_COLORS.get(self.shape_color as usize) {
            d.bodies.draw_shape_color = c.1;
        }
        if let Some(c) = CONSTRAINT_COLORS.get(self.soft_body_constraint_color as usize) {
            d.bodies.draw_soft_body_constraint_color = c.1;
        }
        d
    }

    /// The settings as JSON: each flag by name, and the colors by name (`motion_type`, `type`).
    pub fn to_json(&self) -> Value {
        let mut s = *self;
        let mut map = Map::new();
        for (name, flag, _) in FLAGS {
            map.insert((*name).into(), json!(*flag(&mut s)));
        }
        let d = self.to_draw();
        let shape = SHAPE_COLORS[index_of(&SHAPE_COLORS, &d.bodies.draw_shape_color) as usize];
        let i = index_of(
            &CONSTRAINT_COLORS,
            &d.bodies.draw_soft_body_constraint_color,
        );
        map.insert("shape_color".into(), json!(shape.0));
        map.insert(
            "soft_body_constraint_color".into(),
            json!(CONSTRAINT_COLORS[i as usize].0),
        );
        Value::Object(map)
    }

    /// These settings with the fields of a JSON object applied: flags by name as booleans,
    /// `shape_color` and `soft_body_constraint_color` by name. An unknown field or a wrong value
    /// is an error.
    pub fn with_json(&self, args: &Value) -> Result<Self, String> {
        let empty = Map::new();
        let args = match args {
            Value::Null => &empty,
            Value::Object(m) => m,
            _ => return Err("the settings must be an object".into()),
        };
        let mut out = *self;
        for (key, value) in args {
            let name = value.as_str().unwrap_or_default();
            if let Some((_, flag, _)) = FLAGS.iter().find(|f| f.0 == key) {
                *flag(&mut out) = value
                    .as_bool()
                    .ok_or_else(|| format!("`{key}` must be true or false"))?;
            } else if key == "shape_color" {
                let i = SHAPE_COLORS.iter().position(|c| c.0 == name);
                out.shape_color = i
                    .ok_or_else(|| format!("`{key}` must be one of {}", names(&SHAPE_COLORS)))?
                    as u32;
            } else if key == "soft_body_constraint_color" {
                let i = CONSTRAINT_COLORS.iter().position(|c| c.0 == name);
                out.soft_body_constraint_color = i.ok_or_else(|| {
                    format!("`{key}` must be one of {}", names(&CONSTRAINT_COLORS))
                })? as u32;
            } else {
                return Err(format!("unknown debug draw setting `{key}`"));
            }
        }
        Ok(out)
    }
}
