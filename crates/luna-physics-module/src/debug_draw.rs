//! Physics debug drawing through the renderer's overlay: each frame the enabled parts of the
//! world (bodies, constraints, contacts, broadphase, what the step drew), virtual characters
//! (with their traces) and ragdoll skeletons are written into `luna_renderer::LineSet` entities,
//! shapes as `luna_renderer::DebugBatch` entities drawn by them.

use std::sync::{Arc, Mutex};

use luna_app::{App, CapError, CapabilityDesc, Effects, Example, ModuleContext, ModuleError};
use luna_ecs::{Entity, QueryState, World};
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

use crate::Physics;

/// What physics debug drawing shows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PhysicsDebugSettings {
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

impl Default for PhysicsDebugSettings {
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

/// Physics debug drawing: its settings and the line sets and batches it drew last. World data.
#[derive(Default)]
pub struct PhysicsDebugDraw {
    pub settings: PhysicsDebugSettings,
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
    world: &'a mut World,
    draw: DebugDraw,
    state: &'a mut PhysicsDebugDraw,
    camera: Option<Vec3A>,
}

fn v3(p: RVec3) -> glam::Vec3 {
    to_vec3a(p).into()
}

impl Overlay<'_> {
    fn batch(&mut self, vertices: Vec<DebugDrawVertex>, indices: &[u32]) -> Batch {
        let id = spawn_debug_batch(self.world, &vertices, indices);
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
    world: &mut World,
    cameras: &mut QueryState<(&Transform, &Camera)>,
) -> Option<Vec3A> {
    let mut eye = None;
    cameras.for_each(world, |(t, c)| {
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
pub(crate) fn release(world: &mut World) {
    let Some(state) = world.resource_mut::<PhysicsDebugDraw>() else {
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
    if let Some(p) = world.resource_mut::<Physics>() {
        if p.world.step_draw_settings().any() {
            p.world.set_step_draw_settings(StepDrawSettings::default());
        }
        set_character_traces(p, CharacterVirtualTraceSettings::default());
    }
    for e in gone {
        world.despawn(e);
    }
}

/// `PostUpdate`, after sync-out: writes what the settings ask for into its line sets. Without
/// the renderer's components (no `LineSet`) or while disabled it does nothing; turning it off
/// despawns its line sets and batches.
pub fn debug_draw(world: &mut World, cameras: &mut QueryState<(&Transform, &Camera)>) {
    let Some(state) = world.resource_mut::<PhysicsDebugDraw>() else {
        return;
    };
    if !state.settings.enabled {
        release(world);
        return;
    }
    if world.component_id::<LineSet>().is_none() || world.resource::<Physics>().is_none() {
        return;
    }
    let camera = camera_position(world, cameras);
    let mut state = world.remove_resource::<PhysicsDebugDraw>().unwrap();
    state.active = true;
    let mut physics = world.remove_resource::<Physics>().unwrap();
    let hairs = world.remove_resource::<crate::hair::PhysicsHairs>();
    let s = state.settings;
    if physics.world.step_draw_settings() != s.step {
        physics.world.set_step_draw_settings(s.step);
    }
    set_character_traces(&mut physics, s.character_traces);
    let w = &physics.world;
    let mut r = Overlay {
        world,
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
    draw.write(world, &mut state.sets);
    for e in state.released.lock().unwrap().drain(..) {
        world.despawn(e);
    }
    world.insert_resource(physics);
    world.insert_resource(state);
    if let Some(hairs) = hairs {
        world.insert_resource(hairs);
    }
}

/// Boolean settings by their name in `physics.debug_draw`.
type Flag = (&'static str, fn(&mut PhysicsDebugSettings) -> &mut bool);

const FLAGS: &[Flag] = &[
    ("enabled", |s| &mut s.enabled),
    ("shapes", |s| &mut s.bodies.draw_shape),
    ("wireframe", |s| &mut s.bodies.draw_shape_wireframe),
    ("bounding_boxes", |s| &mut s.bodies.draw_bounding_box),
    ("center_of_mass", |s| {
        &mut s.bodies.draw_center_of_mass_transform
    }),
    ("world_transform", |s| &mut s.bodies.draw_world_transform),
    ("velocity", |s| &mut s.bodies.draw_velocity),
    ("mass_and_inertia", |s| &mut s.bodies.draw_mass_and_inertia),
    ("sleep_stats", |s| &mut s.bodies.draw_sleep_stats),
    ("support_function", |s| {
        &mut s.bodies.draw_get_support_function
    }),
    ("support_direction", |s| {
        &mut s.bodies.draw_support_direction
    }),
    ("supporting_face", |s| {
        &mut s.bodies.draw_get_supporting_face
    }),
    ("triangle_outlines", |s| {
        &mut s.bodies.draw_triangle_outlines
    }),
    ("face_outlines", |s| &mut s.bodies.draw_face_outlines),
    ("mesh_triangle_groups", |s| {
        &mut s.bodies.draw_mesh_triangle_groups
    }),
    ("soft_body_vertices", |s| {
        &mut s.bodies.draw_soft_body_vertices
    }),
    ("soft_body_vertex_velocities", |s| {
        &mut s.bodies.draw_soft_body_vertex_velocities
    }),
    ("soft_body_edge_constraints", |s| {
        &mut s.bodies.draw_soft_body_edge_constraints
    }),
    ("soft_body_bend_constraints", |s| {
        &mut s.bodies.draw_soft_body_bend_constraints
    }),
    ("soft_body_volume_constraints", |s| {
        &mut s.bodies.draw_soft_body_volume_constraints
    }),
    ("soft_body_skin_constraints", |s| {
        &mut s.bodies.draw_soft_body_skin_constraints
    }),
    ("soft_body_lra_constraints", |s| {
        &mut s.bodies.draw_soft_body_lra_constraints
    }),
    ("soft_body_rods", |s| &mut s.bodies.draw_soft_body_rods),
    ("soft_body_rod_states", |s| {
        &mut s.bodies.draw_soft_body_rod_states
    }),
    ("soft_body_rod_bend_twist_constraints", |s| {
        &mut s.bodies.draw_soft_body_rod_bend_twist_constraints
    }),
    ("soft_body_predicted_bounds", |s| {
        &mut s.bodies.draw_soft_body_predicted_bounds
    }),
    ("constraints", |s| &mut s.constraints),
    ("constraint_limits", |s| &mut s.constraint_limits),
    ("constraint_reference_frames", |s| {
        &mut s.constraint_reference_frames
    }),
    ("contacts", |s| &mut s.contacts),
    ("broad_phase", |s| &mut s.broad_phase),
    ("hair", |s| &mut s.hair),
    ("hair_grid", |s| &mut s.hair_grid),
    ("step_contact_points", |s| &mut s.step.contact_point),
    ("step_supporting_faces", |s| &mut s.step.supporting_faces),
    ("step_contact_point_reduction", |s| {
        &mut s.step.contact_point_reduction
    }),
    ("step_contact_manifolds", |s| &mut s.step.contact_manifolds),
    ("step_linear_cast", |s| {
        &mut s.step.motion_quality_linear_cast
    }),
    ("step_internal_edge_removal", |s| {
        &mut s.step.internal_edge_removal
    }),
    ("step_height_field_walk", |s| &mut s.step.height_field_walk),
    ("step_submerged_volumes", |s| &mut s.step.submerged_volumes),
    ("characters", |s| &mut s.characters),
    ("skeletons", |s| &mut s.skeletons),
    ("character_constraints", |s| {
        &mut s.character_traces.constraints
    }),
    ("character_walk_stairs", |s| {
        &mut s.character_traces.walk_stairs
    }),
    ("character_stick_to_floor", |s| {
        &mut s.character_traces.stick_to_floor
    }),
    ("character_supporting_volume", |s| {
        &mut s.character_traces.supporting_volume
    }),
    ("depth_test", |s| &mut s.depth_test),
];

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

fn name_of<T: PartialEq + Copy>(table: &[(&'static str, T)], v: T) -> &'static str {
    table.iter().find(|e| e.1 == v).map_or("", |e| e.0)
}

fn settings_json(s: &PhysicsDebugSettings) -> Value {
    let mut copy = *s;
    let mut map = Map::new();
    for (name, flag) in FLAGS {
        map.insert((*name).into(), json!(*flag(&mut copy)));
    }
    map.insert(
        "shape_color".into(),
        json!(name_of(&SHAPE_COLORS, s.bodies.draw_shape_color)),
    );
    map.insert(
        "soft_body_constraint_color".into(),
        json!(name_of(
            &CONSTRAINT_COLORS,
            s.bodies.draw_soft_body_constraint_color
        )),
    );
    Value::Object(map)
}

fn shape_color_names() -> Vec<&'static str> {
    SHAPE_COLORS.iter().map(|c| c.0).collect()
}

fn constraint_color_names() -> Vec<&'static str> {
    CONSTRAINT_COLORS.iter().map(|c| c.0).collect()
}

impl PhysicsDebugSettings {
    /// The settings as `physics.debug_draw` reports them.
    pub fn to_json(&self) -> Value {
        settings_json(self)
    }

    /// These settings with the fields of a `physics.debug_draw` argument object applied; an
    /// unknown field or a wrong value is an error.
    pub fn with_json(&self, args: &Value) -> Result<Self, String> {
        apply_settings(self, args)
    }
}

fn apply_settings(s: &PhysicsDebugSettings, args: &Value) -> Result<PhysicsDebugSettings, String> {
    let empty = Map::new();
    let args = match args {
        Value::Null => &empty,
        Value::Object(m) => m,
        _ => return Err("the settings must be an object".into()),
    };
    let mut out = *s;
    for (key, value) in args {
        if let Some((_, flag)) = FLAGS.iter().find(|f| f.0 == key) {
            *flag(&mut out) = value
                .as_bool()
                .ok_or_else(|| format!("`{key}` must be true or false"))?;
        } else if key == "shape_color" || key == "soft_body_constraint_color" {
            let name = value.as_str().unwrap_or_default();
            let bad = |names: Vec<&str>| format!("`{key}` must be one of {}", names.join(", "));
            if key == "shape_color" {
                out.bodies.draw_shape_color = SHAPE_COLORS
                    .iter()
                    .find(|c| c.0 == name)
                    .ok_or_else(|| bad(shape_color_names()))?
                    .1;
            } else {
                out.bodies.draw_soft_body_constraint_color = CONSTRAINT_COLORS
                    .iter()
                    .find(|c| c.0 == name)
                    .ok_or_else(|| bad(constraint_color_names()))?
                    .1;
            }
        } else {
            return Err(format!("unknown debug draw setting `{key}`"));
        }
    }
    Ok(out)
}

fn set_debug_draw(app: &mut App, args: Value) -> Result<Value, CapError> {
    let state = app
        .world
        .resource_mut::<PhysicsDebugDraw>()
        .ok_or_else(|| CapError::Failed("luna.physics is not running".into()))?;
    state.settings = state
        .settings
        .with_json(&args)
        .map_err(CapError::InvalidArgs)?;
    Ok(state.settings.to_json())
}

pub(crate) fn register(ctx: &mut ModuleContext) -> Result<(), ModuleError> {
    let mut properties = Map::new();
    for (name, _) in FLAGS {
        properties.insert((*name).into(), json!({"type": "boolean"}));
    }
    properties.insert(
        "shape_color".into(),
        json!({"enum": shape_color_names(), "description": "How body shapes are colored (default motion_type)."}),
    );
    properties.insert(
        "soft_body_constraint_color".into(),
        json!({"enum": constraint_color_names(), "description": "How soft body constraints are colored (default type)."}),
    );
    ctx.capability(
        CapabilityDesc {
            title: "Physics debug drawing".into(),
            summary: "Draw bodies, constraints, contacts and the broadphase over the scene.".into(),
            description: "Turns physics debug drawing on or off and picks what it shows; \
                 fields left out keep their value and `{}` reads the settings. Shapes, \
                 bounding boxes, transforms, velocities, mass and inertia, sleep state and \
                 every soft body part, mesh triangle and hull face outlines and mesh \
                 triangles colored per tree leaf can be drawn per body; constraints with \
                 their limits and reference frames; the contacts of the last step; the \
                 broadphase tree bounds; and what the step draws while it runs (`step_*`: \
                 every contact point, supporting faces, contact point reduction, manifolds \
                 as they are made, linear cast sweeps, internal edge removal, height field \
                 walks, submerged volumes of applied buoyancy); virtual \
                 characters (`characters`), ragdoll skeletons (`skeletons`) and what \
                 characters draw while they move (`character_*`: constraints, stair walks, \
                 sticking to the floor, supporting volume). It draws into the renderer's \
                 debug overlay each frame, depth tested against the scene unless \
                 `depth_test` is false."
                .into(),
            keywords: vec![
                "physics".into(),
                "debug".into(),
                "draw".into(),
                "overlay".into(),
                "wireframe".into(),
                "visualize".into(),
            ],
            docs: vec!["doc:design/physics.md#implementation-notes-debug-rendering".into()],
            input_schema: json!({
                "type": "object",
                "additionalProperties": false,
                "properties": properties,
            }),
            idempotent: true,
            examples: vec![
                Example::new(json!({"enabled": true}), "show body wireframes and constraints"),
                Example::new(
                    json!({"enabled": true, "contacts": true, "velocity": true, "depth_test": false}),
                    "contacts and velocities, visible through walls",
                ),
                Example::new(json!({"enabled": false}), "turn it off"),
            ],
            aliases: vec!["physics.debug_draw".into()],
            ..CapabilityDesc::new("physics.debug_draw.set", Effects::Mutating)
        },
        set_debug_draw,
    )
}
