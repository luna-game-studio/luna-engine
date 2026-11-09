//! A hair instance: its state, the buffers and compute dispatches of each update, and running
//! them on a device.

use std::collections::HashMap;
use std::sync::Arc;

use glam::{Affine3A, Mat3, Mat4, Quat, Vec3, Vec4};
use luna_physics::body::BodyId;
use luna_physics::collision::AllHitCollector;
use luna_physics::geometry::{AABox, Plane};
use luna_physics::layers::{DefaultBroadPhaseLayerFilter, DefaultObjectLayerFilter, ObjectLayer};
use luna_physics::math::{RVec3, Vec3A, to_vec3a};
use luna_physics::shape::scale_helpers::is_inside_out;
use luna_physics::shape::{
    ConvexHullShape, ConvexHullShapeSettings, OffsetCenterOfMassShape, PlaneShape,
    RotatedTranslatedShape, ScaledShape, Shape, ShapeRef, ShapeSettings,
};
use luna_physics::world::PhysicsWorld;
use luna_rhi::{
    BindGroupDesc, BindGroupEntry, BindGroupHandle, BindingResource, BufferBarrier, BufferHandle,
    BufferUsage, Command, CommandList, ComputePassDesc, Device, PendingRead, ResourceState,
    RhiError, ShaderStages,
};

use crate::gpu::*;
use crate::math::quat_from_columns;
use crate::settings::{
    DEFAULT_ITERATIONS_PER_SECOND, GradientSampler, GridSampler, HairSettings,
    NUM_SVERTEX_INFLUENCES,
};
use crate::shaders::*;

use HairBuffer as B;

/// Points and faces (point index loops) of a convex polyhedron the hair collides with, in its
/// own space.
struct Polyhedron {
    points: Vec<Vec3A>,
    faces: Vec<Vec<u32>>,
}

impl Polyhedron {
    fn of_hull(hull: &ConvexHullShape) -> Self {
        Polyhedron {
            points: (0..hull.num_points()).map(|p| hull.point(p)).collect(),
            faces: (0..hull.num_faces())
                .map(|f| hull.face_vertices(f).map(|v| v as u32).collect())
                .collect(),
        }
    }
}

/// A polyhedron colliding with the hair, in hair space. Bodies are expanded to these.
struct LeafShape {
    rotation: Quat,
    position: Vec3A,
    scale: Vec3A,
    linear_velocity: Vec3A,
    angular_velocity: Vec3A,
    polyhedron: Arc<Polyhedron>,
}

/// Values of one update.
struct UpdateContext {
    /// Takes positions from the previous hair space to the current one.
    delta_transform: Affine3A,
    delta_transform_quat: Quat,
    num_iterations: u32,
    needs_collision: bool,
    needs_grid: bool,
    global_pose_only: bool,
    has_transform_changed: bool,
    /// Sub step.
    delta_time: f32,
    half_delta_time: f32,
    inv_delta_time_sq: f32,
    two_div_delta_time: f32,
    /// Sub step relative to the default sub step.
    time_ratio: f32,
    sub_step_gravity: Vec3,
    shapes: Vec<LeafShape>,
}

/// What `read_back_gpu_state` copied from the GPU, in the settings' vertex order.
#[derive(Default)]
struct ReadBack {
    scalp_vertices: Vec<Vec3>,
    positions: Vec<Vec3>,
    rotations: Vec<Quat>,
    velocities: Vec<Vec3>,
    angular_velocities: Vec<Vec3>,
    velocity_and_density: Vec<Vec4>,
    render_positions: Vec<Vec3>,
}

/// The first bytes of a saved hair state.
const STATE_MAGIC: &[u8; 4] = b"LHS1";

/// A saved state split into its transforms and the raw contents of the buffers it holds:
/// positions, velocities, global pose transforms, render positions, scalp vertices (or none) and
/// the grid (or none).
struct ParsedState<'a> {
    prev_position: RVec3,
    position: RVec3,
    prev_rotation: Quat,
    rotation: Quat,
    teleported: bool,
    parts: [&'a [u8]; 6],
}

/// The simulation state of a hair on its way back from the GPU (see `Hair::read_state_async`).
pub struct HairStateRead {
    header: Vec<u8>,
    parts: Vec<(PendingRead, Option<Vec<u8>>)>,
}

impl HairStateRead {
    /// Once every buffer arrived (natively during `Device::poll`, on wasm32 in a browser task),
    /// the state as bytes for `Hair::restore_state`, or why a copy failed. `None` before, and
    /// after it returned the result once.
    pub fn poll(&mut self) -> Option<Result<Vec<u8>, RhiError>> {
        if self.header.is_empty() {
            return None;
        }
        for (read, part) in &mut self.parts {
            if part.is_none() {
                match read.take()? {
                    Ok(bytes) => *part = Some(bytes),
                    Err(e) => {
                        self.header.clear();
                        return Some(Err(e));
                    }
                }
            }
        }
        let header = std::mem::take(&mut self.header);
        let parts: Vec<Vec<u8>> = self.parts.drain(..).map(|(_, p)| p.unwrap()).collect();
        Some(Ok(Hair::state_bytes(
            header,
            parts.iter().map(Vec::as_slice),
        )))
    }
}

/// A simulated hair groom. Its settings are shared; positions are in hair space (the space of the
/// settings' vertices), placed in the world by `position` and `rotation`.
///
/// The simulation runs on the GPU in two ways: `update` records and submits each update on a
/// `luna-rhi` device, or `step` describes an update as buffer contents and dispatches for the
/// caller to run elsewhere (as render passes, say).
pub struct Hair {
    settings: Arc<HairSettings>,
    prev_position: RVec3,
    position: RVec3,
    prev_rotation: Quat,
    rotation: Quat,
    teleported: bool,
    layer: ObjectLayer,
    scalp_to_head: Mat4,
    /// Skinned roots are moved towards targets over the iterations (once needed, always).
    targets: bool,
    /// Buffers of the application: skinned scalp vertices, scalp triangles, render positions.
    external: HashMap<HairBuffer, BufferHandle>,
    /// The hair's own buffers on its device, with their sizes, once `init` ran.
    buffers: Option<HashMap<HairBuffer, (BufferHandle, u64)>>,
    bind_groups: HashMap<(Kernel, Vec<BufferHandle>), BindGroupHandle>,
    /// Convex shapes as polyhedra, by the shape's address (the entry keeps the shape alive);
    /// `None` for shapes that have no hull.
    // shortcut: entries are never dropped; evict when many shapes come and go.
    polyhedra: HashMap<usize, (ShapeRef, Option<Arc<Polyhedron>>)>,
    read_back: ReadBack,
}

impl Hair {
    /// A hair at `position`/`rotation` colliding with the bodies `layer` collides with. Call
    /// `init` before the first update; the first update puts the hair in its modeled pose.
    pub fn new(
        settings: Arc<HairSettings>,
        position: RVec3,
        rotation: Quat,
        layer: ObjectLayer,
    ) -> Self {
        Self {
            settings,
            prev_position: position,
            position,
            prev_rotation: rotation,
            rotation,
            teleported: true,
            layer,
            scalp_to_head: Mat4::IDENTITY,
            targets: false,
            external: HashMap::new(),
            buffers: None,
            bind_groups: HashMap::new(),
            polyhedra: HashMap::new(),
            read_back: ReadBack::default(),
        }
    }

    pub fn settings(&self) -> &Arc<HairSettings> {
        &self.settings
    }

    pub fn set_position(&mut self, position: RVec3) {
        self.position = position;
    }

    pub fn set_rotation(&mut self, rotation: Quat) {
        self.rotation = rotation;
    }

    pub fn position(&self) -> RVec3 {
        self.position
    }

    pub fn rotation(&self) -> Quat {
        self.rotation
    }

    /// Hair space to world space.
    pub fn world_transform(&self) -> Affine3A {
        Affine3A::from_rotation_translation(self.rotation, to_vec3a(self.position).into())
    }

    /// The next update puts the hair in its modeled pose at rest at the current transform.
    pub fn on_teleported(&mut self) {
        self.teleported = true;
    }

    /// Skinned scalp vertices provided by the application (packed `f32` xyz, hair space before
    /// `set_scalp_to_head`), so the hair skips skinning the scalp.
    pub fn set_scalp_vertices_buffer(&mut self, buffer: BufferHandle) {
        self.external.insert(B::ScalpVertices, buffer);
    }

    /// Scalp triangle indices provided by the application (3 `u32` per triangle).
    pub fn set_scalp_triangles_buffer(&mut self, buffer: BufferHandle) {
        self.external.insert(B::ScalpTriangles, buffer);
    }

    /// With externally provided scalp vertices: the transform from scalp space to hair space.
    pub fn set_scalp_to_head(&mut self, m: Mat4) {
        self.scalp_to_head = m;
    }

    /// Writes the render positions (packed `f32` xyz, `STORAGE` usage) into `buffer` instead of a
    /// buffer of the hair's own. Call before `init`.
    pub fn set_render_positions_buffer(&mut self, buffer: BufferHandle) {
        assert!(self.buffers.is_none(), "must be called before init");
        self.external.insert(B::RenderPositions, buffer);
    }

    /// The hair skins its scalp itself: its own skinned scalp vertices and joint matrices.
    fn own_scalp(&self) -> bool {
        let s = &*self.settings;
        !s.scalp_inverse_bind_pose.is_empty() && !s.scalp_vertices.is_empty()
    }

    fn has_scalp_vertices(&self) -> bool {
        self.own_scalp() || self.external.contains_key(&B::ScalpVertices)
    }

    fn has_scalp_triangles(&self) -> bool {
        if self.own_scalp() {
            has_scalp(&self.settings)
        } else {
            self.external.contains_key(&B::ScalpTriangles)
        }
    }

    /// The size in bytes of buffer `b` (at least 16 bytes, whole words). The collision buffers
    /// start this small and take the size of what an update writes into them.
    pub fn buffer_size(&self, b: HairBuffer) -> u64 {
        let s = &*self.settings;
        let num_vertices = s.num_vertices_padded() as usize;
        let num_strands = s.sim_strands.len();
        let pos = size_of::<GpuPosition>();
        let len = match b {
            B::StaticData => 4 * (static_offsets(s)[2][0] as usize + s.neutral_density.len()),
            B::SVertexInfluences => {
                s.render_vertices.len() * NUM_SVERTEX_INFLUENCES * size_of::<GpuSVertexInfluence>()
            }
            B::SkinPoints => size_of_val(&s.skin_points[..]),
            B::ScalpTriangles => size_of_val(&s.scalp_triangles[..]),
            B::BindScalpVertices | B::ScalpVertices => s.scalp_vertices.len() * 12,
            B::ScalpSkinWeights => size_of_val(&s.scalp_skin_weights[..]),
            B::Context => size_of::<GpuContext>(),
            B::Iteration(_) => size_of::<GpuIterationContext>(),
            B::Materials => s.materials.len() * size_of::<GpuMaterial>(),
            B::ScalpJointMatrices => s.scalp_inverse_bind_pose.len() * 64,
            B::CollisionShapes => size_of::<GpuCollisionShape>(),
            B::ShapePlanes => 16,
            B::ShapeVertices => 12,
            B::ShapeIndices => 4,
            B::TargetPositions | B::TargetGlobalPoseTransforms | B::GlobalPoseTransforms => {
                num_strands * pos
            }
            B::CollisionPlanes => num_vertices * size_of::<GpuCollisionPlane>(),
            B::PreviousPositions | B::Positions => num_vertices * pos,
            B::Velocities => num_vertices * size_of::<GpuVelocity>(),
            B::VelocityAndDensity => s.neutral_density.len() * 16,
            B::RenderPositions => s.render_vertices.len() * 12,
        };
        buffer_size(len as u64)
    }

    /// What the buffers that do not start zeroed hold before the first update: the settings'
    /// read-only data and, without a skinned scalp, identity global pose transforms.
    pub fn initial_data(&self) -> Vec<(HairBuffer, Vec<u8>)> {
        let mut out = settings_data(&self.settings);
        if let Some(identity) = self.identity_global_pose() {
            out.push((B::GlobalPoseTransforms, identity));
        }
        out
    }

    /// Identity transforms for the roots when nothing skins them.
    fn identity_global_pose(&self) -> Option<Vec<u8>> {
        if self.has_scalp_vertices() {
            return None;
        }
        let identity = GpuPosition {
            rotation: [0.0, 0.0, 0.0, 1.0],
            ..GpuPosition::default()
        };
        let data = vec![identity; self.settings.sim_strands.len()];
        Some(bytemuck::cast_slice(&data).to_vec())
    }

    /// Creates the GPU buffers. The settings need `init_compute` first.
    pub fn init(&mut self, device: &mut Device) -> Result<(), RhiError> {
        assert!(
            self.settings.compute.is_some(),
            "HairSettings::init_compute must run before Hair::init"
        );
        assert!(
            !self.settings.sim_strands.is_empty(),
            "hair needs at least one strand"
        );
        self.buffers = Some(HashMap::new());
        let mut eager = vec![
            B::Context,
            B::GlobalPoseTransforms,
            B::CollisionPlanes,
            B::CollisionShapes,
            B::ShapePlanes,
            B::ShapeVertices,
            B::ShapeIndices,
            B::Materials,
            B::PreviousPositions,
            B::Positions,
            B::Velocities,
            B::VelocityAndDensity,
            B::RenderPositions,
        ];
        if self.own_scalp() {
            eager.extend([B::ScalpJointMatrices, B::ScalpVertices]);
        }
        for b in eager {
            self.device_buffer(b, 0, device)?;
        }
        Ok(())
    }

    /// The device buffer of `b`; one of the hair's own is created on first use, holding at least
    /// `min_len` bytes (zeroed, or its initial data).
    fn device_buffer(
        &mut self,
        b: HairBuffer,
        min_len: u64,
        device: &mut Device,
    ) -> Result<BufferHandle, RhiError> {
        let own_scalp = self.own_scalp();
        let external = match b {
            B::ScalpVertices | B::ScalpTriangles if !own_scalp => self.external.get(&b),
            B::RenderPositions => self.external.get(&b),
            _ => None,
        };
        if let Some(&e) = external {
            return Ok(e);
        }
        if b.is_settings() {
            let sb = self
                .settings
                .compute
                .expect("settings lost their GPU buffers");
            return Ok(sb.get(b).expect("the settings have no such buffer"));
        }
        let buffers = self.buffers.as_ref().expect("Hair::init must run first");
        if let Some(&(handle, _)) = buffers.get(&b) {
            return Ok(handle);
        }
        let usage = if b.is_uniform() {
            BufferUsage::UNIFORM | BufferUsage::COPY_DST
        } else {
            STORAGE
        };
        let size = self.buffer_size(b).max(buffer_size(min_len));
        let initial = match b {
            B::GlobalPoseTransforms => self.identity_global_pose(),
            _ => None,
        };
        let handle = create_buffer(device, initial.as_deref().unwrap_or(&[]), size, usage)?;
        self.buffers.as_mut().unwrap().insert(b, (handle, size));
        Ok(handle)
    }

    /// Writes `data` into the device buffer of `b`; a buffer of the hair's own that is too small
    /// is replaced by a bigger one.
    fn upload(&mut self, b: HairBuffer, data: &[u8], device: &mut Device) -> Result<(), RhiError> {
        let len = data.len() as u64;
        let held = self.buffers.as_ref().and_then(|m| m.get(&b)).copied();
        if let Some((handle, size)) = held
            && size < len
        {
            device.destroy(handle)?;
            self.buffers.as_mut().unwrap().remove(&b);
            // Bind groups may hold the destroyed buffer
            for (_, group) in self.bind_groups.drain() {
                device.destroy(group)?;
            }
        }
        let handle = self.device_buffer(b, len, device)?;
        if !data.is_empty() {
            device.write_buffer(handle, 0, data)?;
        }
        Ok(())
    }

    fn initialize_context(&mut self, delta_time: f32, world: &PhysicsWorld) -> UpdateContext {
        let s = self.settings.clone();
        let clamped = delta_time.min(s.max_delta_time);
        let num_iterations = (clamped * s.num_iterations_per_second as f32).round() as u32;
        let dt = if num_iterations > 0 {
            clamped / num_iterations as f32
        } else {
            0.0
        };

        // From the previous hair space to the current one
        let has_transform_changed =
            self.position != self.prev_position || self.rotation != self.prev_rotation;
        let inv_rotation = self.rotation.conjugate();
        let delta_rotation = inv_rotation * self.prev_rotation;
        let delta_translation = inv_rotation * to_vec3a(self.prev_position - self.position);
        let delta_transform =
            Affine3A::from_rotation_translation(delta_rotation, delta_translation.into());
        let m = Mat3::from(delta_transform.matrix3);
        let delta_transform_quat = quat_from_columns(m.x_axis, m.y_axis, m.z_axis);
        self.prev_position = self.position;
        self.prev_rotation = self.rotation;

        let mut ctx = UpdateContext {
            delta_transform,
            delta_transform_quat,
            num_iterations,
            needs_collision: s.materials.iter().any(|m| m.enable_collision),
            needs_grid: s.materials.iter().any(|m| m.needs_grid()),
            global_pose_only: s.materials.iter().all(|m| m.global_pose_only()),
            has_transform_changed,
            delta_time: dt,
            half_delta_time: 0.5 * dt,
            inv_delta_time_sq: if dt > 0.0 { 1.0 / (dt * dt) } else { 1.0e12 },
            two_div_delta_time: if dt > 0.0 { 2.0 / dt } else { 1.0e12 },
            time_ratio: dt * DEFAULT_ITERATIONS_PER_SECOND as f32,
            sub_step_gravity: Vec3::from(inv_rotation * world.gravity()) * dt,
            shapes: Vec::new(),
        };

        if ctx.needs_collision {
            ctx.shapes = self.collect_shapes(world);
            if ctx.shapes.is_empty() {
                ctx.needs_collision = false;
            }
        }
        ctx
    }

    /// The shapes of rigid, non sensor bodies overlapping the simulation bounds, in hair space.
    fn collect_shapes(&mut self, world: &PhysicsWorld) -> Vec<LeafShape> {
        let bounds = self.settings.simulation_bounds;
        let world_bounds = bounds.transformed(&self.world_transform());
        let mut bodies = AllHitCollector::<BodyId>::default();
        world.broad_phase_query().collide_aabox(
            &world_bounds,
            &mut bodies,
            &DefaultBroadPhaseLayerFilter::new(
                world.object_vs_broad_phase_layer_filter(),
                self.layer,
            ),
            &DefaultObjectLayerFilter::new(world.object_layer_pair_filter(), self.layer),
        );

        let inv_rotation = self.rotation.conjugate();
        let mut shapes = Vec::new();
        for id in bodies.hits {
            let Some(body) = world.body(id) else { continue };
            if body.is_soft_body() || body.is_sensor() {
                continue;
            }
            // The body relative to the hair
            let rotation = inv_rotation * body.rotation();
            let position = inv_rotation * to_vec3a(body.center_of_mass_position() - self.position);
            let mut leaves = Vec::new();
            collect_leaves(
                &mut self.polyhedra,
                body.shape(),
                &bounds,
                position,
                rotation,
                Vec3A::ONE,
                &mut leaves,
            );
            for (polyhedron, position, rotation, scale) in leaves {
                // Velocity of the shape at its center of mass
                let world_point =
                    self.position + luna_physics::math::to_rvec3(self.rotation * position);
                shapes.push(LeafShape {
                    rotation,
                    position,
                    scale,
                    linear_velocity: inv_rotation * body.point_velocity(world_point),
                    angular_velocity: inv_rotation * body.angular_velocity(),
                    polyhedron,
                });
            }
        }
        shapes
    }

    /// Describes one update by `delta_time` (clamped to the settings' `max_delta_time`) without
    /// touching a device: the buffer contents to write, then the dispatches to run. Advances the
    /// hair's transforms as `update` does. `joint_to_hair` takes the model space `joint_matrices`
    /// (one per inverse bind pose of the settings) to hair space; without joint matrices the
    /// scalp keeps its last skinned pose. Bodies of `world` that the hair's layer collides with
    /// are collision shapes.
    pub fn step(
        &mut self,
        delta_time: f32,
        joint_to_hair: &Mat4,
        joint_matrices: Option<&[Mat4]>,
        world: &PhysicsWorld,
    ) -> HairStep {
        let ctx = self.initialize_context(delta_time, world);
        let settings = self.settings.clone();
        let s = &*settings;
        let mut step = HairStep::default();

        if let Some(joints) = joint_matrices
            && self.own_scalp()
        {
            let m = s.prepare_for_scalp_skinning(joint_to_hair, joints);
            step.uploads
                .push((B::ScalpJointMatrices, bytemuck::cast_slice(&m).to_vec()));
        }
        if ctx.needs_collision {
            step.uploads.extend(collision_shape_data(&ctx.shapes));
        }
        step.uploads.push((B::Materials, self.material_data(&ctx)));
        step.uploads.push((B::Context, self.context_data(&ctx)));
        for i in 0..ctx.num_iterations {
            let it = GpuIterationContext {
                accumulated_delta_time: ctx.delta_time * (i + 1) as f32,
                iteration_fraction: 1.0 / (ctx.num_iterations - i) as f32,
                pad: [0.0; 2],
            };
            step.uploads
                .push((B::Iteration(i), bytemuck::bytes_of(&it).to_vec()));
        }

        let num_strands = s.sim_strands.len() as u32;
        let num_vertices = s.num_vertices_padded();
        let per_vertex = num_vertices.div_ceil(PER_VERTEX_BATCH);
        let per_vertex_skip_root = (num_vertices - num_strands).div_ceil(PER_VERTEX_BATCH);
        let per_grid_cell = (s.neutral_density.len() as u32).div_ceil(PER_GRID_CELL_BATCH);
        let per_strand = num_strands.div_ceil(PER_STRAND_BATCH);
        let per_render_vertex = (s.render_vertices.len() as u32).div_ceil(PER_RENDER_VERTEX_BATCH);
        let mut run = |kernel: Kernel, storage: &[HairBuffer], groups: u32, it: Option<u32>| {
            if groups == 0 {
                return;
            }
            let mut bindings = vec![B::Context];
            bindings.extend(it.map(B::Iteration));
            bindings.extend_from_slice(storage);
            step.dispatches.push(HairDispatch {
                kernel,
                bindings,
                groups,
            });
        };

        let was_teleported = self.teleported;
        self.teleported = false;
        if was_teleported {
            // Modeled pose, zero velocity
            run(
                Kernel::Teleport,
                &[B::StaticData, B::Positions, B::Velocities],
                per_vertex,
                None,
            );
        } else if !ctx.global_pose_only && ctx.has_transform_changed {
            run(
                Kernel::ApplyDeltaTransform,
                &[B::StaticData, B::Materials, B::Positions, B::Velocities],
                per_vertex_skip_root,
                None,
            );
        }

        if self.own_scalp() && skins_scalp(s) {
            run(
                Kernel::SkinVertices,
                &[
                    B::BindScalpVertices,
                    B::ScalpSkinWeights,
                    B::ScalpJointMatrices,
                    B::ScalpVertices,
                ],
                (s.scalp_vertices.len() as u32).div_ceil(PER_VERTEX_BATCH),
                None,
            );
        }

        if self.has_scalp_vertices() && self.has_scalp_triangles() && has_scalp(s) {
            // Skinned roots go straight to the positions, or are interpolated towards over the
            // iterations
            let needs_interpolate = !ctx.global_pose_only && !was_teleported;
            self.targets |= needs_interpolate;
            let (positions, transforms) = if needs_interpolate {
                (B::TargetPositions, B::TargetGlobalPoseTransforms)
            } else {
                (B::Positions, B::GlobalPoseTransforms)
            };
            run(
                Kernel::SkinRoots,
                &[
                    B::SkinPoints,
                    B::ScalpVertices,
                    B::ScalpTriangles,
                    B::StaticData,
                    positions,
                    transforms,
                ],
                per_strand,
                None,
            );
        }

        if ctx.global_pose_only {
            run(
                Kernel::ApplyGlobalPose,
                &[
                    B::StaticData,
                    B::Materials,
                    B::GlobalPoseTransforms,
                    B::Positions,
                ],
                per_vertex_skip_root,
                None,
            );
        } else if ctx.num_iterations > 0 {
            if ctx.needs_collision {
                run(
                    Kernel::CalculateCollisionPlanes,
                    &[
                        B::Positions,
                        B::ShapePlanes,
                        B::ShapeVertices,
                        B::ShapeIndices,
                        B::CollisionPlanes,
                    ],
                    per_vertex_skip_root,
                    None,
                );
            }

            if ctx.needs_grid {
                run(
                    Kernel::GridClear,
                    &[B::VelocityAndDensity],
                    per_grid_cell,
                    None,
                );
                run(
                    Kernel::GridAccumulate,
                    &[
                        B::StaticData,
                        B::Positions,
                        B::Velocities,
                        B::VelocityAndDensity,
                    ],
                    per_vertex_skip_root,
                    None,
                );
                run(
                    Kernel::GridNormalize,
                    &[B::VelocityAndDensity],
                    per_grid_cell,
                    None,
                );
            }

            run(
                Kernel::Integrate,
                &[
                    B::StaticData,
                    B::VelocityAndDensity,
                    B::Materials,
                    B::Velocities,
                    B::Positions,
                    B::PreviousPositions,
                ],
                per_vertex_skip_root,
                None,
            );

            for it in 0..ctx.num_iterations {
                if self.targets && !was_teleported {
                    // Skinned roots move part of the way to their targets
                    run(
                        Kernel::UpdateRoots,
                        &[
                            B::TargetPositions,
                            B::TargetGlobalPoseTransforms,
                            B::Positions,
                            B::GlobalPoseTransforms,
                        ],
                        per_strand,
                        Some(it),
                    );
                }

                run(
                    Kernel::UpdateStrands,
                    &[B::StaticData, B::Materials, B::Positions],
                    per_strand,
                    None,
                );

                if it == ctx.num_iterations - 1 {
                    run(
                        Kernel::UpdateVelocity,
                        &[
                            B::StaticData,
                            B::Materials,
                            B::PreviousPositions,
                            B::GlobalPoseTransforms,
                            B::CollisionShapes,
                            B::CollisionPlanes,
                            B::Positions,
                            B::Velocities,
                        ],
                        per_vertex_skip_root,
                        Some(it),
                    );
                } else {
                    run(
                        Kernel::UpdateVelocityIntegrate,
                        &[
                            B::StaticData,
                            B::VelocityAndDensity,
                            B::Materials,
                            B::GlobalPoseTransforms,
                            B::CollisionShapes,
                            B::CollisionPlanes,
                            B::PreviousPositions,
                            B::Positions,
                        ],
                        per_vertex_skip_root,
                        Some(it),
                    );
                }
            }
        }

        // Simulated positions to render positions
        run(
            Kernel::CalculateRenderPositions,
            &[B::SVertexInfluences, B::Positions, B::RenderPositions],
            per_render_vertex,
            None,
        );
        step
    }

    /// Steps the simulation by `delta_time` (see `step`) on `device` and submits the work.
    pub fn update(
        &mut self,
        delta_time: f32,
        joint_to_hair: &Mat4,
        joint_matrices: Option<&[Mat4]>,
        world: &PhysicsWorld,
        shaders: &HairShaders,
        device: &mut Device,
    ) -> Result<(), RhiError> {
        assert!(self.buffers.is_some(), "Hair::init must run before update");
        let step = self.step(delta_time, joint_to_hair, joint_matrices, world);
        for (b, data) in &step.uploads {
            self.upload(*b, data, device)?;
        }
        let mut list = CommandList::new();
        for d in &step.dispatches {
            let handles = d
                .bindings
                .iter()
                .map(|&b| self.device_buffer(b, 0, device))
                .collect::<Result<Vec<_>, _>>()?;
            record(
                &mut list,
                &mut self.bind_groups,
                shaders,
                device,
                d,
                &handles,
            )?;
        }
        device.submit(&list)
    }

    fn material_data(&self, ctx: &UpdateContext) -> Vec<u8> {
        let materials: Vec<GpuMaterial> = self
            .settings
            .materials
            .iter()
            .map(|m| {
                let sampler = |g| GradientSampler::new(g).to_vec4().to_array();
                let global_pose = if ctx.global_pose_only {
                    m.global_pose
                } else {
                    m.global_pose.make_step_dependent(ctx.time_ratio)
                };
                GpuMaterial {
                    world_transform_influence: sampler(&m.world_transform_influence),
                    global_pose: sampler(&global_pose),
                    skin_global_pose: sampler(&m.skin_global_pose),
                    gravity_factor: sampler(&m.gravity_factor),
                    hair_radius: sampler(&m.hair_radius),
                    bend_compliance_multiplier: m.bend_compliance_multiplier.to_array(),
                    grid_velocity_factor: sampler(
                        &m.grid_velocity_factor.make_step_dependent(ctx.time_ratio),
                    ),
                    enable_collision: (ctx.needs_collision && m.enable_collision) as u32,
                    enable_lra: m.enable_lra as u32,
                    enable_grid: m.needs_grid() as u32,
                    friction: m.friction,
                    exp_linear_damping_delta_time: (-m.linear_damping * ctx.delta_time).exp(),
                    exp_angular_damping_delta_time: (-m.angular_damping * ctx.delta_time).exp(),
                    bend_compliance_inv_delta_time_sq: m.bend_compliance * ctx.inv_delta_time_sq,
                    stretch_compliance_inv_delta_time_sq: m.stretch_compliance
                        * ctx.inv_delta_time_sq,
                    grid_density_force_factor: m.grid_density_force_factor,
                    inertia_multiplier: m.inertia_multiplier,
                    max_linear_velocity_sq: m.max_linear_velocity * m.max_linear_velocity,
                    max_angular_velocity_sq: m.max_angular_velocity * m.max_angular_velocity,
                }
            })
            .collect();
        bytemuck::cast_slice(&materials).to_vec()
    }

    fn context_data(&self, ctx: &UpdateContext) -> Vec<u8> {
        let s = &*self.settings;
        let grid = GridSampler::new(s);
        let data = GpuContext {
            num_strands: s.sim_strands.len() as u32,
            num_vertices: s.num_vertices_padded(),
            num_grid_points: s.neutral_density.len() as u32,
            num_render_vertices: s.render_vertices.len() as u32,
            grid_size_min2: grid.grid_size_min2,
            two_div_delta_time: ctx.two_div_delta_time,
            grid_size_min1: grid.grid_size_min1.to_array(),
            delta_time: ctx.delta_time,
            grid_offset: grid.offset.to_array(),
            half_delta_time: ctx.half_delta_time,
            grid_scale: grid.scale.to_array(),
            inv_delta_time_sq: ctx.inv_delta_time_sq,
            sub_step_gravity: ctx.sub_step_gravity.to_array(),
            num_skin_vertices: s.scalp_vertices.len() as u32,
            grid_stride: grid.grid_stride,
            num_skin_weights_per_vertex: s.scalp_num_skin_weights_per_vertex,
            delta_transform: Mat4::from(ctx.delta_transform).to_cols_array(),
            scalp_to_head: self.scalp_to_head.to_cols_array(),
            delta_transform_quat: ctx.delta_transform_quat.to_array(),
            static_offsets: static_offsets(s),
        };
        bytemuck::bytes_of(&data).to_vec()
    }

    /// The buffers a saved state holds, with their sizes: positions, velocities, global pose
    /// transforms, render positions, the hair's own skinned scalp vertices (or none) and, with
    /// `grid`, the velocity and density grid (or none).
    pub fn state_buffers(&self, grid: bool) -> [Option<(HairBuffer, u64)>; 6] {
        let s = &*self.settings;
        let num_vertices = s.num_vertices_padded() as u64;
        let pos_size = size_of::<GpuPosition>() as u64;
        [
            Some((B::Positions, num_vertices * pos_size)),
            Some((
                B::Velocities,
                num_vertices * size_of::<GpuVelocity>() as u64,
            )),
            Some((
                B::GlobalPoseTransforms,
                s.sim_strands.len() as u64 * pos_size,
            )),
            Some((B::RenderPositions, s.render_vertices.len() as u64 * 12)),
            self.own_scalp()
                .then(|| (B::ScalpVertices, s.scalp_vertices.len() as u64 * 12)),
            grid.then(|| (B::VelocityAndDensity, s.neutral_density.len() as u64 * 16)),
        ]
    }

    /// The start of a saved state: the hair's transforms and whether it is teleported next.
    pub fn state_header(&self) -> Vec<u8> {
        let mut header = STATE_MAGIC.to_vec();
        for p in [self.prev_position, self.position] {
            for c in [p.x, p.y, p.z] {
                header.extend_from_slice(&f64::from(c).to_le_bytes());
            }
        }
        for q in [self.prev_rotation, self.rotation] {
            header.extend_from_slice(bytemuck::bytes_of(&q.to_array()));
        }
        header.push(self.teleported as u8);
        header
    }

    /// A saved state: `header` (from `state_header`), then the contents of the buffers of
    /// `state_buffers` (empty for none), each after its length.
    pub fn state_bytes<'a>(header: Vec<u8>, parts: impl IntoIterator<Item = &'a [u8]>) -> Vec<u8> {
        let mut out = header;
        for part in parts {
            out.extend_from_slice(&(part.len() as u32).to_le_bytes());
            out.extend_from_slice(part);
        }
        out
    }

    /// Copies the simulation state back from the GPU (waiting for submitted work) so the
    /// accessors below return it. Slow; for inspection and tests. Unavailable on wasm32.
    pub fn read_back_gpu_state(&mut self, device: &mut Device) -> Result<(), RhiError> {
        let s = self.settings.clone();
        let scalp = self.has_scalp_vertices() && !s.scalp_vertices.is_empty();
        let mut read = |b: HairBuffer, size: usize, device: &mut Device| {
            let handle = self.device_buffer(b, 0, device)?;
            device.read_buffer(handle, 0, size.next_multiple_of(4) as u64)
        };
        let num_vertices = s.num_vertices_padded() as usize;
        let positions = read(
            B::Positions,
            num_vertices * size_of::<GpuPosition>(),
            device,
        )?;
        let velocities = read(
            B::Velocities,
            num_vertices * size_of::<GpuVelocity>(),
            device,
        )?;
        let render_positions = read(B::RenderPositions, s.render_vertices.len() * 12, device)?;
        let grid = read(B::VelocityAndDensity, s.neutral_density.len() * 16, device)?;
        let scalp_vertices = if scalp {
            read(B::ScalpVertices, s.scalp_vertices.len() * 12, device)?
        } else {
            Vec::new()
        };
        self.fill_read_back(
            &positions,
            &velocities,
            &render_positions,
            &grid,
            &scalp_vertices,
        );
        Ok(())
    }

    /// Sets what the accessors return from raw buffer contents (positions and velocities
    /// transposed as on the GPU).
    fn fill_read_back(
        &mut self,
        positions: &[u8],
        velocities: &[u8],
        render_positions: &[u8],
        grid: &[u8],
        scalp_vertices: &[u8],
    ) {
        let s = &*self.settings;
        let positions: Vec<GpuPosition> = bytemuck::pod_collect_to_vec(positions);
        let velocities: Vec<GpuVelocity> = bytemuck::pod_collect_to_vec(velocities);
        let vec3s = |bytes: &[u8]| -> Vec<Vec3> { bytemuck::pod_collect_to_vec(bytes) };
        let grid: Vec<[f32; 4]> = bytemuck::pod_collect_to_vec(grid);

        // Undo the transposition
        let n = s.sim_vertices.len();
        let r = &mut self.read_back;
        r.positions = vec![Vec3::ZERO; n];
        r.rotations = vec![Quat::IDENTITY; n];
        r.velocities = vec![Vec3::ZERO; n];
        r.angular_velocities = vec![Vec3::ZERO; n];
        let num_strands = s.sim_strands.len();
        for (si, strand) in s.sim_strands.iter().enumerate() {
            for v in 0..strand.vertex_count() as usize {
                let i = si + v * num_strands;
                let o = strand.start_vtx as usize + v;
                r.positions[o] = Vec3::from(positions[i].position);
                r.rotations[o] = Quat::from_array(positions[i].rotation);
                r.velocities[o] = Vec3::from(velocities[i].velocity);
                r.angular_velocities[o] = Vec3::from(velocities[i].angular_velocity);
            }
        }
        r.render_positions = vec3s(render_positions);
        r.velocity_and_density = grid.into_iter().map(Vec4::from).collect();
        r.scalp_vertices = vec3s(scalp_vertices);
    }

    /// Starts copying the running simulation state back without waiting (the way to save it on
    /// wasm32): positions, rotations, velocities, angular velocities, the skinned roots and
    /// scalp, the render positions, with `grid` also the velocity and density grid, and the
    /// hair's transforms. The copy holds the state as of the work submitted so far; updates made
    /// while it travels do not change it.
    pub fn read_state_async(
        &mut self,
        device: &mut Device,
        grid: bool,
    ) -> Result<HairStateRead, RhiError> {
        let mut parts = Vec::new();
        for part in self.state_buffers(grid) {
            let (b, size) = part.unwrap_or((B::Positions, 0));
            let handle = self.device_buffer(b, 0, device)?;
            parts.push((device.read_buffer_async(handle, 0, size)?, None));
        }
        Ok(HairStateRead {
            header: self.state_header(),
            parts,
        })
    }

    /// Continues from a state of `read_state_async` (of a hair with the same settings): writes it
    /// into the GPU buffers before the next update and sets the transforms, so the next updates
    /// run as they would have after the read. The accessors return the state too. Fails, changing
    /// nothing, for cut off or trailing bytes or a state of other settings.
    pub fn restore_state(&mut self, device: &mut Device, state: &[u8]) -> Result<(), RhiError> {
        assert!(self.buffers.is_some(), "Hair::init must run first");
        for (b, data) in self.restore_state_data(state)? {
            self.upload(b, &data, device)?;
        }
        Ok(())
    }

    /// Like `restore_state` without a device: sets the transforms and the accessors and returns
    /// what to write into which buffer before the next update.
    pub fn restore_state_data(
        &mut self,
        state: &[u8],
    ) -> Result<Vec<(HairBuffer, Vec<u8>)>, RhiError> {
        let st = self.parse_state(state)?;
        let mut writes = vec![
            (B::Positions, st.parts[0]),
            (B::Velocities, st.parts[1]),
            (B::GlobalPoseTransforms, st.parts[2]),
            (B::RenderPositions, st.parts[3]),
            (B::VelocityAndDensity, st.parts[5]),
        ];
        if self.has_scalp_vertices() {
            writes.push((B::ScalpVertices, st.parts[4]));
        }
        let writes = writes
            .into_iter()
            .filter(|(_, data)| !data.is_empty())
            .map(|(b, data)| (b, data.to_vec()))
            .collect();
        (self.prev_position, self.position) = (st.prev_position, st.position);
        (self.prev_rotation, self.rotation) = (st.prev_rotation, st.rotation);
        self.teleported = st.teleported;
        let p = st.parts;
        self.fill_read_back(p[0], p[1], p[3], p[5], p[4]);
        Ok(writes)
    }

    /// Makes the accessors (and `draw`) return a state of `read_state_async` without touching
    /// the GPU; for inspecting and drawing a running hair on every target.
    pub fn set_read_back(&mut self, state: &[u8]) -> Result<(), RhiError> {
        let p = self.parse_state(state)?.parts;
        self.fill_read_back(p[0], p[1], p[3], p[5], p[4]);
        Ok(())
    }

    fn parse_state<'a>(&self, state: &'a [u8]) -> Result<ParsedState<'a>, RhiError> {
        let bad =
            || RhiError::Validation("hair state is cut off, too long or of other settings".into());
        let s = &*self.settings;
        let mut rest = state.strip_prefix(STATE_MAGIC).ok_or_else(bad)?;
        let mut take = |n: usize| -> Result<&'a [u8], RhiError> {
            let (head, tail) = rest.split_at_checked(n).ok_or_else(bad)?;
            rest = tail;
            Ok(head)
        };
        let mut positions = [RVec3::ZERO; 2];
        for p in &mut positions {
            let c = take(24)?;
            let f = |i: usize| f64::from_le_bytes(c[8 * i..8 * i + 8].try_into().unwrap());
            *p = RVec3::new(f(0) as _, f(1) as _, f(2) as _);
        }
        let mut rotations = [Quat::IDENTITY; 2];
        for q in &mut rotations {
            *q = Quat::from_array(bytemuck::pod_read_unaligned(take(16)?));
        }
        let teleported = take(1)?[0] != 0;
        let num_vertices = s.num_vertices_padded() as usize;
        let pos_size = size_of::<GpuPosition>();
        let sizes: [&[usize]; 6] = [
            &[num_vertices * pos_size],
            &[num_vertices * size_of::<GpuVelocity>()],
            &[s.sim_strands.len() * pos_size],
            &[s.render_vertices.len() * 12],
            &[0, s.scalp_vertices.len() * 12],
            &[0, s.neutral_density.len() * 16],
        ];
        let mut parts = [&[][..]; 6];
        for (part, allowed) in parts.iter_mut().zip(sizes) {
            let len = u32::from_le_bytes(take(4)?.try_into().unwrap()) as usize;
            if !allowed.contains(&len) {
                return Err(bad());
            }
            *part = take(len)?;
        }
        if !rest.is_empty() {
            return Err(bad());
        }
        Ok(ParsedState {
            prev_position: positions[0],
            position: positions[1],
            prev_rotation: rotations[0],
            rotation: rotations[1],
            teleported,
            parts,
        })
    }

    /// Skinned scalp vertices (after `read_back_gpu_state`).
    pub fn scalp_vertices(&self) -> &[Vec3] {
        &self.read_back.scalp_vertices
    }

    /// Simulated vertex positions in hair space, indexed like `HairSettings::sim_vertices`
    /// (after `read_back_gpu_state`).
    pub fn positions(&self) -> &[Vec3] {
        &self.read_back.positions
    }

    /// Frames of the rods starting at each simulated vertex (after `read_back_gpu_state`).
    pub fn rotations(&self) -> &[Quat] {
        &self.read_back.rotations
    }

    pub fn velocities(&self) -> &[Vec3] {
        &self.read_back.velocities
    }

    pub fn angular_velocities(&self) -> &[Vec3] {
        &self.read_back.angular_velocities
    }

    /// Per grid cell: average velocity (xyz) and density (w) (after `read_back_gpu_state`).
    pub fn grid_velocity_and_density(&self) -> &[Vec4] {
        &self.read_back.velocity_and_density
    }

    /// Render vertex positions in hair space, indexed like `HairSettings::render_vertices`
    /// (after `read_back_gpu_state`).
    pub fn render_positions(&self) -> &[Vec3] {
        &self.read_back.render_positions
    }

    /// The device buffer of `b` once `init` made it (or the settings or application have it).
    fn existing(&self, b: HairBuffer) -> Option<BufferHandle> {
        let own = self.buffers.as_ref()?.get(&b).map(|&(h, _)| h);
        match b {
            B::ScalpVertices | B::ScalpTriangles if !self.own_scalp() => {
                self.external.get(&b).copied()
            }
            B::ScalpTriangles => self.settings.compute.and_then(|c| c.get(b)),
            B::RenderPositions => self.external.get(&b).copied().or(own),
            _ => own,
        }
    }

    /// Skinned scalp vertices (packed `f32` xyz).
    pub fn scalp_vertices_buffer(&self) -> Option<BufferHandle> {
        self.existing(B::ScalpVertices)
    }

    pub fn scalp_triangles_buffer(&self) -> Option<BufferHandle> {
        self.existing(B::ScalpTriangles)
    }

    /// Simulated positions and rotations, transposed (vertex v of strand s at `s + v * strands`).
    pub fn positions_buffer(&self) -> Option<BufferHandle> {
        self.existing(B::Positions)
    }

    /// Velocities, transposed like the positions.
    pub fn velocities_buffer(&self) -> Option<BufferHandle> {
        self.existing(B::Velocities)
    }

    /// The velocity and density grid.
    pub fn velocity_and_density_buffer(&self) -> Option<BufferHandle> {
        self.existing(B::VelocityAndDensity)
    }

    /// Render positions (packed `f32` xyz per render vertex), ready as a vertex buffer source.
    pub fn render_positions_buffer(&self) -> Option<BufferHandle> {
        self.existing(B::RenderPositions)
    }

    /// Frees the GPU objects of this hair (not the settings' nor externally provided buffers).
    pub fn destroy(mut self, device: &mut Device) -> Result<(), RhiError> {
        for (_, group) in self.bind_groups.drain() {
            device.destroy(group)?;
        }
        for (_, (buffer, _)) in self.buffers.take().into_iter().flatten() {
            device.destroy(buffer)?;
        }
        Ok(())
    }
}

/// Records `d` on `handles` (its bindings in order), in a compute pass of its own followed by a
/// barrier on what it wrote.
fn record(
    list: &mut CommandList,
    groups: &mut HashMap<(Kernel, Vec<BufferHandle>), BindGroupHandle>,
    shaders: &HairShaders,
    device: &mut Device,
    d: &HairDispatch,
    handles: &[BufferHandle],
) -> Result<(), RhiError> {
    let key = (d.kernel, handles.to_vec());
    let group = match groups.get(&key) {
        Some(&g) => g,
        None => {
            let entries = handles
                .iter()
                .enumerate()
                .map(|(i, &buffer)| BindGroupEntry {
                    binding: i as u32,
                    resource: BindingResource::whole(buffer),
                })
                .collect();
            let g = device.create_bind_group(&BindGroupDesc {
                layout: shaders.layout(d.kernel),
                entries,
            })?;
            groups.insert(key, g);
            g
        }
    };

    let uniforms = 1 + d.kernel.uses_iteration() as usize;
    let rw = ResourceState::ShaderReadWrite(ShaderStages::COMPUTE);
    let written = d
        .kernel
        .storage()
        .iter()
        .zip(&handles[uniforms..])
        .filter(|(w, _)| **w)
        .map(|(_, &buffer)| BufferBarrier {
            buffer,
            before: rw,
            after: rw,
        })
        .collect();
    list.push(Command::BeginComputePass(ComputePassDesc::default()))
        .push(Command::SetComputePipeline(shaders.pipeline(d.kernel)))
        .push(Command::SetBindGroup {
            index: 0,
            group,
            dynamic_offsets: vec![],
        })
        .push(Command::Dispatch {
            x: d.groups,
            y: 1,
            z: 1,
        })
        .push(Command::EndComputePass)
        .push(Command::Barrier {
            buffers: written,
            textures: vec![],
        });
    Ok(())
}

/// The shaders' shape lists for `shapes`: per shape its velocities, then the face planes, the
/// vertices and a header of face index ranges followed by the faces' vertex indices.
fn collision_shape_data(shapes: &[LeafShape]) -> Vec<(HairBuffer, Vec<u8>)> {
    let mut collision_shapes = Vec::with_capacity(shapes.len());
    let mut planes: Vec<[f32; 4]> = Vec::new();
    let mut vertices: Vec<f32> = Vec::new();
    // Header: per shape the face count, then (indices start, end) per face; 0 terminates
    let mut header: Vec<u32> = Vec::new();
    let mut indices: Vec<u32> = Vec::new();
    for shape in shapes {
        let faces = shape.polyhedron.faces.len();
        header.push(faces as u32);
        header.extend(std::iter::repeat_n(0, 2 * faces));
    }
    header.push(0);

    let mut header_pos = 0;
    for shape in shapes {
        let poly = &*shape.polyhedron;
        collision_shapes.push(GpuCollisionShape {
            center_of_mass: shape.position.to_array(),
            linear_velocity: shape.linear_velocity.to_array(),
            angular_velocity: shape.angular_velocity.to_array(),
            ..GpuCollisionShape::default()
        });

        // Points in hair space
        let first_vertex = (vertices.len() / 3) as u32;
        let points: Vec<Vec3A> = poly
            .points
            .iter()
            .map(|&p| shape.rotation * (shape.scale * p) + shape.position)
            .collect();
        for p in &points {
            vertices.extend_from_slice(&p.to_array());
        }

        header_pos += 1;
        let inside_out = is_inside_out(shape.scale);
        for face in &poly.faces {
            let mut face = face.clone();
            let [a, b, c] = [face[0], face[1], face[2]].map(|i| points[i as usize]);
            // Inside out shapes get the opposite winding
            let plane = if inside_out {
                face.reverse();
                Plane::from_points_ccw(c, b, a)
            } else {
                Plane::from_points_ccw(a, b, c)
            };
            planes.push(plane.normal().extend(plane.constant()).to_array());
            let start = (header.len() + indices.len()) as u32;
            header[header_pos] = start;
            header[header_pos + 1] = start + face.len() as u32;
            header_pos += 2;
            indices.extend(face.iter().map(|&v| v + first_vertex));
        }
    }
    header.extend_from_slice(&indices);
    vec![
        (
            B::CollisionShapes,
            bytemuck::cast_slice(&collision_shapes).to_vec(),
        ),
        (B::ShapePlanes, bytemuck::cast_slice(&planes).to_vec()),
        (B::ShapeVertices, bytemuck::cast_slice(&vertices).to_vec()),
        (B::ShapeIndices, bytemuck::cast_slice(&header).to_vec()),
    ]
}

/// The polyhedron of convex shape `shape`: a hull as it is, other convex shapes as the hull of
/// their triangulation. `None` when that has no volume.
fn polyhedron_of(
    cache: &mut HashMap<usize, (ShapeRef, Option<Arc<Polyhedron>>)>,
    shape: &ShapeRef,
) -> Option<Arc<Polyhedron>> {
    let key = Arc::as_ptr(shape) as *const () as usize;
    let entry = cache.entry(key).or_insert_with(|| {
        let poly = if let Some(hull) = shape.downcast_ref::<ConvexHullShape>() {
            Some(Polyhedron::of_hull(hull))
        } else {
            let mut points = Vec::new();
            shape.get_triangles(
                &AABox::biggest(),
                Vec3A::ZERO,
                Quat::IDENTITY,
                Vec3A::ONE,
                &mut |t, _| {
                    points.extend_from_slice(t);
                    std::ops::ControlFlow::Continue(())
                },
            );
            ConvexHullShapeSettings::with_convex_radius(points, 0.0)
                .create()
                .ok()
                .and_then(|h| h.downcast_ref::<ConvexHullShape>().map(Polyhedron::of_hull))
        };
        (shape.clone(), poly.map(Arc::new))
    });
    entry.1.clone()
}

/// The polyhedra of `shape` placed at `position`/`rotation`/`scale`, descending into compound
/// and decorated shapes; compound children outside `bounds` are skipped. Convex shapes are
/// polyhedra; a plane is its quad, which collides on its front; the triangles of other shapes
/// within `bounds` collide on both sides.
// shortcut: compound children are culled by their bounds against `bounds` rather than by an
// oriented box in compound space; move this into `Shape` when other users need it.
fn collect_leaves(
    cache: &mut HashMap<usize, (ShapeRef, Option<Arc<Polyhedron>>)>,
    shape: &ShapeRef,
    bounds: &AABox,
    position: Vec3A,
    rotation: Quat,
    scale: Vec3A,
    out: &mut Vec<(Arc<Polyhedron>, Vec3A, Quat, Vec3A)>,
) {
    let any: &dyn Shape = &**shape;
    if let Some(compound) = any.as_compound() {
        for sub in compound.sub_shapes() {
            let p = position + rotation * (scale * sub.position_com());
            let r = rotation * sub.rotation();
            let sc = sub.transform_scale(scale);
            let sub_bounds = sub
                .shape
                .world_space_bounds(&Affine3A::from_rotation_translation(r, p.into()), sc);
            if sub_bounds.overlaps(bounds) {
                collect_leaves(cache, &sub.shape, bounds, p, r, sc, out);
            }
        }
        return;
    }
    if let Some(scaled) = any.downcast_ref::<ScaledShape>() {
        let inner = any.as_decorated().unwrap().inner_shape();
        let scale = scale * scaled.scale();
        return collect_leaves(cache, inner, bounds, position, rotation, scale, out);
    }
    if let Some(rt) = any.downcast_ref::<RotatedTranslatedShape>() {
        let inner = any.as_decorated().unwrap().inner_shape();
        let (rotation, scale) = (rotation * rt.rotation(), rt.transform_scale(scale));
        return collect_leaves(cache, inner, bounds, position, rotation, scale, out);
    }
    if let Some(oc) = any.downcast_ref::<OffsetCenterOfMassShape>() {
        let inner = any.as_decorated().unwrap().inner_shape();
        let position = position - rotation * (scale * oc.offset());
        return collect_leaves(cache, inner, bounds, position, rotation, scale, out);
    }
    if any.as_convex().is_some()
        && let Some(poly) = polyhedron_of(cache, shape)
    {
        out.push((poly, position, rotation, scale));
        return;
    }
    // The rest in hair space relative to `position`
    let mut local = *bounds;
    local.translate(-position);
    let mut triangles = Vec::new();
    any.get_triangles(&local, Vec3A::ZERO, rotation, scale, &mut |t, _| {
        triangles.push(*t);
        std::ops::ControlFlow::Continue(())
    });
    let place = |points: Vec<Vec3A>, faces: Vec<Vec<u32>>| {
        let poly = Arc::new(Polyhedron { points, faces });
        (poly, position, Quat::IDENTITY, Vec3A::ONE)
    };
    if any.downcast_ref::<PlaneShape>().is_some() {
        if let [t0, t1] = triangles[..] {
            out.push(place(
                vec![t0[0], t0[1], t0[2], t1[2]],
                vec![vec![0, 1, 2, 3]],
            ));
        }
        return;
    }
    for t in triangles {
        out.push(place(t.to_vec(), vec![vec![0, 1, 2], vec![2, 1, 0]]));
    }
}
