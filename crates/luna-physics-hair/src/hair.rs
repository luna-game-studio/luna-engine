//! A hair instance: its GPU state and the per update pipeline of compute dispatches.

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
    ConvexHullShape, OffsetCenterOfMassShape, RotatedTranslatedShape, ScaledShape, Shape, ShapeRef,
    ShapeSubType,
};
use luna_physics::world::PhysicsWorld;
use luna_rhi::{
    BindGroupDesc, BindGroupEntry, BindGroupHandle, BindingResource, BufferBarrier, BufferDesc,
    BufferHandle, BufferUsage, Command, CommandList, ComputePassDesc, Device, PendingRead,
    ResourceState, RhiError, ShaderStages,
};

use crate::gpu::*;
use crate::math::quat_from_columns;
use crate::settings::{DEFAULT_ITERATIONS_PER_SECOND, GradientSampler, GridSampler, HairSettings};
use crate::shaders::*;

/// A convex hull colliding with the hair, in hair space. Compound shapes are expanded to these.
struct LeafShape {
    rotation: Quat,
    position: Vec3A,
    scale: Vec3A,
    linear_velocity: Vec3A,
    angular_velocity: Vec3A,
    shape: ShapeRef,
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

/// GPU buffers of one hair.
struct Buffers {
    context: BufferHandle,
    iteration: BufferHandle,
    iteration_capacity: u32,
    scalp_joint_matrices: Option<BufferHandle>,
    target_positions: Option<BufferHandle>,
    target_global_pose_transforms: Option<BufferHandle>,
    global_pose_transforms: BufferHandle,
    collision_planes: BufferHandle,
    collision_shapes: Growing,
    shape_planes: Growing,
    shape_vertices: Growing,
    shape_indices: Growing,
    materials: BufferHandle,
    previous_positions: BufferHandle,
    positions: BufferHandle,
    velocities: BufferHandle,
    velocity_and_density: BufferHandle,
    render_positions: BufferHandle,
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
        let mut out = std::mem::take(&mut self.header);
        for (_, part) in self.parts.drain(..) {
            let part = part.unwrap();
            out.extend_from_slice(&(part.len() as u32).to_le_bytes());
            out.extend_from_slice(&part);
        }
        Some(Ok(out))
    }
}

/// A simulated hair groom. Its settings are shared; positions are in hair space (the space of the
/// settings' vertices), placed in the world by `position` and `rotation`.
pub struct Hair {
    settings: Arc<HairSettings>,
    prev_position: RVec3,
    position: RVec3,
    prev_rotation: Quat,
    rotation: Quat,
    teleported: bool,
    layer: ObjectLayer,
    scalp_to_head: Mat4,
    scalp_vertices: Option<BufferHandle>,
    scalp_triangles: Option<BufferHandle>,
    external_render_positions: Option<BufferHandle>,
    buffers: Option<Buffers>,
    bind_groups: HashMap<(Kernel, Vec<BufferHandle>), BindGroupHandle>,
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
            scalp_vertices: None,
            scalp_triangles: None,
            external_render_positions: None,
            buffers: None,
            bind_groups: HashMap::new(),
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
        self.scalp_vertices = Some(buffer);
    }

    /// Scalp triangle indices provided by the application (3 `u32` per triangle).
    pub fn set_scalp_triangles_buffer(&mut self, buffer: BufferHandle) {
        self.scalp_triangles = Some(buffer);
    }

    /// With externally provided scalp vertices: the transform from scalp space to hair space.
    pub fn set_scalp_to_head(&mut self, m: Mat4) {
        self.scalp_to_head = m;
    }

    /// Writes the render positions (packed `f32` xyz, `STORAGE` usage) into `buffer` instead of a
    /// buffer of the hair's own. Call before `init`.
    pub fn set_render_positions_buffer(&mut self, buffer: BufferHandle) {
        assert!(self.buffers.is_none(), "must be called before init");
        self.external_render_positions = Some(buffer);
    }

    /// Creates the GPU buffers. The settings need `init_compute` first.
    pub fn init(&mut self, device: &mut Device) -> Result<(), RhiError> {
        let s = &*self.settings;
        let sb = s
            .compute
            .expect("HairSettings::init_compute must run before Hair::init");
        assert!(!s.sim_strands.is_empty(), "hair needs at least one strand");
        let num_vertices = s.num_vertices_padded() as u64;
        let num_strands = s.sim_strands.len() as u64;
        let pos_size = size_of::<GpuPosition>() as u64;

        let mut scalp_joint_matrices = None;
        if !s.scalp_inverse_bind_pose.is_empty() && !s.scalp_vertices.is_empty() {
            scalp_joint_matrices = Some(create_buffer(
                device,
                &[],
                s.scalp_inverse_bind_pose.len() as u64 * 64,
            )?);
            self.scalp_vertices = Some(create_buffer(
                device,
                &[],
                s.scalp_vertices.len() as u64 * 12,
            )?);
            self.scalp_triangles = sb.scalp_triangles;
        }

        let global_pose_transforms = if self.scalp_vertices.is_some() {
            create_buffer(device, &[], num_strands * pos_size)?
        } else {
            // Nothing skins the roots: identity transforms
            let identity = GpuPosition {
                rotation: [0.0, 0.0, 0.0, 1.0],
                ..GpuPosition::default()
            };
            let data = vec![identity; num_strands as usize];
            create_buffer(device, bytemuck::cast_slice(&data), 0)?
        };

        let render_positions = match self.external_render_positions {
            Some(b) => b,
            None => create_buffer(device, &[], s.render_vertices.len() as u64 * 12)?,
        };

        self.buffers = Some(Buffers {
            context: device.create_buffer(&BufferDesc {
                size: size_of::<GpuContext>() as u64,
                usage: BufferUsage::UNIFORM | BufferUsage::COPY_DST,
            })?,
            iteration: create_iteration_buffer(device, 1)?,
            iteration_capacity: 1,
            scalp_joint_matrices,
            target_positions: None,
            target_global_pose_transforms: None,
            global_pose_transforms,
            collision_planes: create_buffer(
                device,
                &[],
                num_vertices * size_of::<GpuCollisionPlane>() as u64,
            )?,
            collision_shapes: Growing::new(device, size_of::<GpuCollisionShape>() as u64)?,
            shape_planes: Growing::new(device, 16)?,
            shape_vertices: Growing::new(device, 12)?,
            shape_indices: Growing::new(device, 4)?,
            materials: create_buffer(
                device,
                &[],
                s.materials.len() as u64 * size_of::<GpuMaterial>() as u64,
            )?,
            previous_positions: create_buffer(device, &[], num_vertices * pos_size)?,
            positions: create_buffer(device, &[], num_vertices * pos_size)?,
            velocities: create_buffer(device, &[], num_vertices * size_of::<GpuVelocity>() as u64)?,
            velocity_and_density: create_buffer(device, &[], s.neutral_density.len() as u64 * 16)?,
            render_positions,
        });
        Ok(())
    }

    fn initialize_context(&mut self, delta_time: f32, world: &PhysicsWorld) -> UpdateContext {
        let s = &*self.settings;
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

    /// Convex hulls of rigid, non sensor bodies overlapping the simulation bounds, in hair space.
    fn collect_shapes(&self, world: &PhysicsWorld) -> Vec<LeafShape> {
        let s = &*self.settings;
        let world_bounds = s.simulation_bounds.transformed(&self.world_transform());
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
            collect_leaf_hulls(
                body.shape(),
                &s.simulation_bounds,
                position,
                rotation,
                Vec3A::ONE,
                &mut leaves,
            );
            for (shape, position, rotation, scale) in leaves {
                // Velocity of the shape at its center of mass
                let world_point =
                    self.position + luna_physics::math::to_rvec3(self.rotation * position);
                shapes.push(LeafShape {
                    rotation,
                    position,
                    scale,
                    linear_velocity: inv_rotation * body.point_velocity(world_point),
                    angular_velocity: inv_rotation * body.angular_velocity(),
                    shape,
                });
            }
        }
        shapes
    }

    /// Steps the simulation by `delta_time` (clamped to the settings' `max_delta_time`) and
    /// submits the work. `joint_to_hair` takes the model space `joint_matrices` (one per inverse
    /// bind pose of the settings) to hair space; without joint matrices the scalp keeps its last
    /// skinned pose. Bodies of `world` that the hair's layer collides with are collision shapes.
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
        let ctx = self.initialize_context(delta_time, world);
        let settings = self.settings.clone();
        let s = &*settings;
        let sb = s.compute.expect("settings lost their GPU buffers");

        if let (Some(joints), Some(buffer)) = (
            joint_matrices,
            self.buffers.as_ref().and_then(|b| b.scalp_joint_matrices),
        ) {
            let m = s.prepare_for_scalp_skinning(joint_to_hair, joints);
            device.write_buffer(buffer, 0, bytemuck::cast_slice(&m))?;
        }

        if ctx.needs_collision {
            self.upload_collision_shapes(&ctx.shapes, device)?;
        }
        self.upload_materials(&ctx, device)?;
        self.upload_context(&ctx, &sb, device)?;
        self.upload_iterations(&ctx, device)?;

        let b = self.buffers.as_ref().unwrap();
        let num_strands = s.sim_strands.len() as u32;
        let num_vertices = s.num_vertices_padded();
        let per_vertex = num_vertices.div_ceil(PER_VERTEX_BATCH);
        let per_vertex_skip_root = (num_vertices - num_strands).div_ceil(PER_VERTEX_BATCH);
        let per_grid_cell = (s.neutral_density.len() as u32).div_ceil(PER_GRID_CELL_BATCH);
        let per_strand = num_strands.div_ceil(PER_STRAND_BATCH);
        let per_render_vertex = (s.render_vertices.len() as u32).div_ceil(PER_RENDER_VERTEX_BATCH);

        let mut list = CommandList::new();
        let mut d = Dispatcher {
            list: &mut list,
            shaders,
            context: b.context,
            iteration: b.iteration,
            groups: &mut self.bind_groups,
        };

        let was_teleported = self.teleported;
        self.teleported = false;
        if was_teleported {
            // Modeled pose, zero velocity
            d.run(
                device,
                Kernel::Teleport,
                &[sb.static_data, b.positions, b.velocities],
                per_vertex,
                None,
            )?;
        } else if !ctx.global_pose_only && ctx.has_transform_changed {
            d.run(
                device,
                Kernel::ApplyDeltaTransform,
                &[sb.static_data, b.materials, b.positions, b.velocities],
                per_vertex_skip_root,
                None,
            )?;
        }

        if let (Some(joints), Some(scalp_vertices), Some(skin_weights), Some(out)) = (
            b.scalp_joint_matrices,
            sb.scalp_vertices,
            sb.scalp_skin_weights,
            self.scalp_vertices,
        ) {
            d.run(
                device,
                Kernel::SkinVertices,
                &[scalp_vertices, skin_weights, joints, out],
                (s.scalp_vertices.len() as u32).div_ceil(PER_VERTEX_BATCH),
                None,
            )?;
        }

        let mut target_positions = b.target_positions;
        let mut target_global_pose_transforms = b.target_global_pose_transforms;
        if let (Some(scalp_vertices), Some(scalp_triangles), Some(skin_points)) =
            (self.scalp_vertices, self.scalp_triangles, sb.skin_points)
        {
            // Skinned roots go straight to the positions, or are interpolated towards over the
            // iterations
            let needs_interpolate = !ctx.global_pose_only && !was_teleported;
            if target_positions.is_none() && needs_interpolate {
                let size = num_strands as u64 * size_of::<GpuPosition>() as u64;
                target_positions = Some(create_buffer(device, &[], size)?);
                target_global_pose_transforms = Some(create_buffer(device, &[], size)?);
            }
            let (positions, transforms) = if needs_interpolate {
                (
                    target_positions.unwrap(),
                    target_global_pose_transforms.unwrap(),
                )
            } else {
                (b.positions, b.global_pose_transforms)
            };
            d.run(
                device,
                Kernel::SkinRoots,
                &[
                    skin_points,
                    scalp_vertices,
                    scalp_triangles,
                    sb.static_data,
                    positions,
                    transforms,
                ],
                per_strand,
                None,
            )?;
        }

        if ctx.global_pose_only {
            d.run(
                device,
                Kernel::ApplyGlobalPose,
                &[
                    sb.static_data,
                    b.materials,
                    b.global_pose_transforms,
                    b.positions,
                ],
                per_vertex_skip_root,
                None,
            )?;
        } else if ctx.num_iterations > 0 {
            if ctx.needs_collision {
                d.run(
                    device,
                    Kernel::CalculateCollisionPlanes,
                    &[
                        b.positions,
                        b.shape_planes.buffer,
                        b.shape_vertices.buffer,
                        b.shape_indices.buffer,
                        b.collision_planes,
                    ],
                    per_vertex_skip_root,
                    None,
                )?;
            }

            if ctx.needs_grid {
                d.run(
                    device,
                    Kernel::GridClear,
                    &[b.velocity_and_density],
                    per_grid_cell,
                    None,
                )?;
                d.run(
                    device,
                    Kernel::GridAccumulate,
                    &[
                        sb.static_data,
                        b.positions,
                        b.velocities,
                        b.velocity_and_density,
                    ],
                    per_vertex_skip_root,
                    None,
                )?;
                d.run(
                    device,
                    Kernel::GridNormalize,
                    &[b.velocity_and_density],
                    per_grid_cell,
                    None,
                )?;
            }

            d.run(
                device,
                Kernel::Integrate,
                &[
                    sb.static_data,
                    b.velocity_and_density,
                    b.materials,
                    b.velocities,
                    b.positions,
                    b.previous_positions,
                ],
                per_vertex_skip_root,
                None,
            )?;

            for it in 0..ctx.num_iterations {
                if let (Some(tp), Some(tt)) = (target_positions, target_global_pose_transforms)
                    && !was_teleported
                {
                    // Skinned roots move part of the way to their targets
                    d.run(
                        device,
                        Kernel::UpdateRoots,
                        &[tp, tt, b.positions, b.global_pose_transforms],
                        per_strand,
                        Some(it),
                    )?;
                }

                d.run(
                    device,
                    Kernel::UpdateStrands,
                    &[sb.static_data, b.materials, b.positions],
                    per_strand,
                    None,
                )?;

                if it == ctx.num_iterations - 1 {
                    d.run(
                        device,
                        Kernel::UpdateVelocity,
                        &[
                            sb.static_data,
                            b.materials,
                            b.previous_positions,
                            b.global_pose_transforms,
                            b.collision_shapes.buffer,
                            b.collision_planes,
                            b.positions,
                            b.velocities,
                        ],
                        per_vertex_skip_root,
                        Some(it),
                    )?;
                } else {
                    d.run(
                        device,
                        Kernel::UpdateVelocityIntegrate,
                        &[
                            sb.static_data,
                            b.velocity_and_density,
                            b.materials,
                            b.global_pose_transforms,
                            b.collision_shapes.buffer,
                            b.collision_planes,
                            b.previous_positions,
                            b.positions,
                        ],
                        per_vertex_skip_root,
                        Some(it),
                    )?;
                }
            }
        }

        // Simulated positions to render positions
        d.run(
            device,
            Kernel::CalculateRenderPositions,
            &[sb.svertex_influences, b.positions, b.render_positions],
            per_render_vertex,
            None,
        )?;

        device.submit(&list)?;
        let b = self.buffers.as_mut().unwrap();
        b.target_positions = target_positions;
        b.target_global_pose_transforms = target_global_pose_transforms;
        Ok(())
    }

    /// Converts the hulls to the shader's shape lists, growing the buffers when needed.
    fn upload_collision_shapes(
        &mut self,
        shapes: &[LeafShape],
        device: &mut Device,
    ) -> Result<(), RhiError> {
        let mut collision_shapes = Vec::with_capacity(shapes.len());
        let mut planes: Vec<[f32; 4]> = Vec::new();
        let mut vertices: Vec<f32> = Vec::new();
        // Header: per shape the face count, then (indices start, end) per face; 0 terminates
        let mut header: Vec<u32> = Vec::new();
        let mut indices: Vec<u32> = Vec::new();
        for shape in shapes {
            let ch = shape
                .shape
                .downcast_ref::<ConvexHullShape>()
                .expect("only convex hulls are collected");
            header.push(ch.num_faces() as u32);
            header.extend(std::iter::repeat_n(0, 2 * ch.num_faces()));
        }
        header.push(0);

        let mut header_pos = 0;
        for shape in shapes {
            let ch = shape.shape.downcast_ref::<ConvexHullShape>().unwrap();
            collision_shapes.push(GpuCollisionShape {
                center_of_mass: shape.position.to_array(),
                linear_velocity: shape.linear_velocity.to_array(),
                angular_velocity: shape.angular_velocity.to_array(),
                ..GpuCollisionShape::default()
            });

            // Points in hair space
            let first_vertex = (vertices.len() / 3) as u32;
            let points: Vec<Vec3A> = (0..ch.num_points())
                .map(|p| shape.rotation * (shape.scale * ch.point(p)) + shape.position)
                .collect();
            for p in &points {
                vertices.extend_from_slice(&p.to_array());
            }

            header_pos += 1;
            let inside_out = is_inside_out(shape.scale);
            for f in 0..ch.num_faces() {
                let mut face: Vec<usize> = ch.face_vertices(f).collect();
                let [a, b, c] = [face[0], face[1], face[2]].map(|i| points[i]);
                // Inside out hulls get the opposite winding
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
                indices.extend(face.iter().map(|&v| v as u32 + first_vertex));
            }
        }
        header.extend_from_slice(&indices);

        let b = self.buffers.as_mut().unwrap();
        let mut grown = false;
        for (buffer, data) in [
            (
                &mut b.collision_shapes,
                bytemuck::cast_slice(&collision_shapes),
            ),
            (&mut b.shape_planes, bytemuck::cast_slice(&planes)),
            (&mut b.shape_vertices, bytemuck::cast_slice(&vertices)),
            (
                &mut b.shape_indices,
                bytemuck::cast_slice::<u32, u8>(&header),
            ),
        ] {
            grown |= buffer.write(device, data)?;
        }
        if grown {
            // Bind groups may hold a destroyed buffer
            for (_, group) in self.bind_groups.drain() {
                device.destroy(group)?;
            }
        }
        Ok(())
    }

    fn upload_materials(&self, ctx: &UpdateContext, device: &mut Device) -> Result<(), RhiError> {
        let s = &*self.settings;
        let materials: Vec<GpuMaterial> = s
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
        let b = self.buffers.as_ref().unwrap();
        device.write_buffer(b.materials, 0, bytemuck::cast_slice(&materials))
    }

    fn upload_context(
        &self,
        ctx: &UpdateContext,
        sb: &SettingsBuffers,
        device: &mut Device,
    ) -> Result<(), RhiError> {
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
            static_offsets: sb.static_offsets,
        };
        let b = self.buffers.as_ref().unwrap();
        device.write_buffer(b.context, 0, bytemuck::bytes_of(&data))
    }

    fn upload_iterations(
        &mut self,
        ctx: &UpdateContext,
        device: &mut Device,
    ) -> Result<(), RhiError> {
        let b = self.buffers.as_mut().unwrap();
        if b.iteration_capacity < ctx.num_iterations {
            device.destroy(b.iteration)?;
            b.iteration = create_iteration_buffer(device, ctx.num_iterations)?;
            b.iteration_capacity = ctx.num_iterations;
            for (_, group) in self.bind_groups.drain() {
                device.destroy(group)?;
            }
        }
        let mut data = vec![0u8; (ctx.num_iterations as u64 * ITERATION_STRIDE) as usize];
        for i in 0..ctx.num_iterations {
            let it = GpuIterationContext {
                accumulated_delta_time: ctx.delta_time * (i + 1) as f32,
                iteration_fraction: 1.0 / (ctx.num_iterations - i) as f32,
                pad: [0.0; 2],
            };
            let at = (i as u64 * ITERATION_STRIDE) as usize;
            data[at..at + size_of::<GpuIterationContext>()]
                .copy_from_slice(bytemuck::bytes_of(&it));
        }
        if !data.is_empty() {
            device.write_buffer(b.iteration, 0, &data)?;
        }
        Ok(())
    }

    /// Copies the simulation state back from the GPU (waiting for submitted work) so the
    /// accessors below return it. Slow; for inspection and tests. Unavailable on wasm32.
    pub fn read_back_gpu_state(&mut self, device: &mut Device) -> Result<(), RhiError> {
        let s = &*self.settings;
        let b = self.buffers.as_ref().expect("Hair::init must run first");
        let read = |device: &mut Device, buffer: BufferHandle, size: usize| {
            device.read_buffer(buffer, 0, size.next_multiple_of(4) as u64)
        };

        let num_vertices = s.num_vertices_padded() as usize;
        let positions = read(device, b.positions, num_vertices * size_of::<GpuPosition>())?;
        let velocities = read(
            device,
            b.velocities,
            num_vertices * size_of::<GpuVelocity>(),
        )?;
        let render_positions = read(device, b.render_positions, s.render_vertices.len() * 12)?;
        let grid = read(device, b.velocity_and_density, s.neutral_density.len() * 16)?;
        let scalp_vertices = match self.scalp_vertices {
            Some(buffer) if !s.scalp_vertices.is_empty() => {
                read(device, buffer, s.scalp_vertices.len() * 12)?
            }
            _ => Vec::new(),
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
        &self,
        device: &mut Device,
        grid: bool,
    ) -> Result<HairStateRead, RhiError> {
        let s = &*self.settings;
        let b = self.buffers.as_ref().expect("Hair::init must run first");
        let num_vertices = s.num_vertices_padded() as u64;
        let pos_size = size_of::<GpuPosition>() as u64;
        let none = (b.positions, 0);
        let own_scalp = match self.scalp_vertices {
            Some(buffer) if b.scalp_joint_matrices.is_some() => {
                (buffer, s.scalp_vertices.len() as u64 * 12)
            }
            _ => none,
        };
        let grid = if grid {
            (b.velocity_and_density, s.neutral_density.len() as u64 * 16)
        } else {
            none
        };
        let parts = [
            (b.positions, num_vertices * pos_size),
            (b.velocities, num_vertices * size_of::<GpuVelocity>() as u64),
            (
                b.global_pose_transforms,
                s.sim_strands.len() as u64 * pos_size,
            ),
            (b.render_positions, s.render_vertices.len() as u64 * 12),
            own_scalp,
            grid,
        ];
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
        Ok(HairStateRead {
            header,
            parts: parts
                .into_iter()
                .map(|(buffer, size)| Ok((device.read_buffer_async(buffer, 0, size)?, None)))
                .collect::<Result<_, RhiError>>()?,
        })
    }

    /// Continues from a state of `read_state_async` (of a hair with the same settings): writes it
    /// into the GPU buffers before the next update and sets the transforms, so the next updates
    /// run as they would have after the read. The accessors return the state too. Fails, changing
    /// nothing, for cut off or trailing bytes or a state of other settings.
    pub fn restore_state(&mut self, device: &mut Device, state: &[u8]) -> Result<(), RhiError> {
        let st = self.parse_state(state)?;
        let b = self.buffers.as_ref().expect("Hair::init must run first");
        let mut writes = vec![
            (b.positions, st.parts[0]),
            (b.velocities, st.parts[1]),
            (b.global_pose_transforms, st.parts[2]),
            (b.render_positions, st.parts[3]),
            (b.velocity_and_density, st.parts[5]),
        ];
        if let Some(scalp) = self.scalp_vertices {
            writes.push((scalp, st.parts[4]));
        }
        for (buffer, data) in writes {
            if !data.is_empty() {
                device.write_buffer(buffer, 0, data)?;
            }
        }
        (self.prev_position, self.position) = (st.prev_position, st.position);
        (self.prev_rotation, self.rotation) = (st.prev_rotation, st.rotation);
        self.teleported = st.teleported;
        let p = st.parts;
        self.fill_read_back(p[0], p[1], p[3], p[5], p[4]);
        Ok(())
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

    /// Skinned scalp vertices (packed `f32` xyz).
    pub fn scalp_vertices_buffer(&self) -> Option<BufferHandle> {
        self.scalp_vertices
    }

    pub fn scalp_triangles_buffer(&self) -> Option<BufferHandle> {
        self.scalp_triangles
    }

    /// Simulated positions and rotations, transposed (vertex v of strand s at `s + v * strands`).
    pub fn positions_buffer(&self) -> Option<BufferHandle> {
        self.buffers.as_ref().map(|b| b.positions)
    }

    /// Velocities, transposed like the positions.
    pub fn velocities_buffer(&self) -> Option<BufferHandle> {
        self.buffers.as_ref().map(|b| b.velocities)
    }

    /// The velocity and density grid.
    pub fn velocity_and_density_buffer(&self) -> Option<BufferHandle> {
        self.buffers.as_ref().map(|b| b.velocity_and_density)
    }

    /// Render positions (packed `f32` xyz per render vertex), ready as a vertex buffer source.
    pub fn render_positions_buffer(&self) -> Option<BufferHandle> {
        self.buffers.as_ref().map(|b| b.render_positions)
    }

    /// Frees the GPU objects of this hair (not the settings' nor externally provided buffers).
    pub fn destroy(mut self, device: &mut Device) -> Result<(), RhiError> {
        for (_, group) in self.bind_groups.drain() {
            device.destroy(group)?;
        }
        let Some(b) = self.buffers.take() else {
            return Ok(());
        };
        let own_scalp = b.scalp_joint_matrices.is_some();
        let mut owned = vec![
            b.context,
            b.iteration,
            b.global_pose_transforms,
            b.collision_planes,
            b.collision_shapes.buffer,
            b.shape_planes.buffer,
            b.shape_vertices.buffer,
            b.shape_indices.buffer,
            b.materials,
            b.previous_positions,
            b.positions,
            b.velocities,
            b.velocity_and_density,
        ];
        owned.extend(b.scalp_joint_matrices);
        owned.extend(b.target_positions);
        owned.extend(b.target_global_pose_transforms);
        if own_scalp {
            owned.extend(self.scalp_vertices);
        }
        if self.external_render_positions.is_none() {
            owned.push(b.render_positions);
        }
        for buffer in owned {
            device.destroy(buffer)?;
        }
        Ok(())
    }
}

/// Records dispatches, each in its own compute pass followed by a barrier on what it wrote.
struct Dispatcher<'a> {
    list: &'a mut CommandList,
    shaders: &'a HairShaders,
    context: BufferHandle,
    iteration: BufferHandle,
    groups: &'a mut HashMap<(Kernel, Vec<BufferHandle>), BindGroupHandle>,
}

impl Dispatcher<'_> {
    /// Dispatches `kernel` on `buffers` (its storage bindings in order); `iteration` selects the
    /// per iteration uniform.
    fn run(
        &mut self,
        device: &mut Device,
        kernel: Kernel,
        buffers: &[BufferHandle],
        workgroups: u32,
        iteration: Option<u32>,
    ) -> Result<(), RhiError> {
        if workgroups == 0 {
            return Ok(());
        }
        let key = (kernel, buffers.to_vec());
        let group = match self.groups.get(&key) {
            Some(&g) => g,
            None => {
                let mut entries = vec![BindGroupEntry {
                    binding: 0,
                    resource: BindingResource::whole(self.context),
                }];
                if kernel.uses_iteration() {
                    entries.push(BindGroupEntry {
                        binding: 1,
                        resource: BindingResource::Buffer {
                            buffer: self.iteration,
                            offset: 0,
                            size: Some(size_of::<GpuIterationContext>() as u64),
                        },
                    });
                }
                for (i, &buffer) in buffers.iter().enumerate() {
                    entries.push(BindGroupEntry {
                        binding: 2 + i as u32,
                        resource: BindingResource::whole(buffer),
                    });
                }
                let g = device.create_bind_group(&BindGroupDesc {
                    layout: self.shaders.layout(kernel),
                    entries,
                })?;
                self.groups.insert(key, g);
                g
            }
        };

        let rw = ResourceState::ShaderReadWrite(ShaderStages::COMPUTE);
        let written = kernel
            .storage()
            .iter()
            .zip(buffers)
            .filter(|(w, _)| **w)
            .map(|(_, &buffer)| BufferBarrier {
                buffer,
                before: rw,
                after: rw,
            })
            .collect();
        self.list
            .push(Command::BeginComputePass(ComputePassDesc::default()))
            .push(Command::SetComputePipeline(self.shaders.pipeline(kernel)))
            .push(Command::SetBindGroup {
                index: 0,
                group,
                dynamic_offsets: iteration
                    .map(|i| vec![(i as u64 * ITERATION_STRIDE) as u32])
                    .unwrap_or_default(),
            })
            .push(Command::Dispatch {
                x: workgroups,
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
}

fn create_iteration_buffer(device: &mut Device, count: u32) -> Result<BufferHandle, RhiError> {
    device.create_buffer(&BufferDesc {
        size: count.max(1) as u64 * ITERATION_STRIDE,
        usage: BufferUsage::UNIFORM | BufferUsage::COPY_DST,
    })
}

/// A storage buffer that is replaced by a bigger one when its data outgrows it.
struct Growing {
    buffer: BufferHandle,
    capacity: u64,
}

impl Growing {
    fn new(device: &mut Device, capacity: u64) -> Result<Self, RhiError> {
        Ok(Self {
            buffer: create_buffer(device, &[], capacity)?,
            capacity,
        })
    }

    /// Writes `data`; returns whether the buffer was replaced.
    fn write(&mut self, device: &mut Device, data: &[u8]) -> Result<bool, RhiError> {
        let grown = self.capacity < data.len() as u64;
        if grown {
            device.destroy(self.buffer)?;
            *self = Self::new(device, data.len() as u64)?;
        }
        if !data.is_empty() {
            device.write_buffer(self.buffer, 0, data)?;
        }
        Ok(grown)
    }
}

/// The convex hull leaves of `shape` placed at `position`/`rotation`/`scale`, descending into
/// compound and decorated shapes; compound children outside `bounds` are skipped.
// shortcut: children are culled by their bounds against `bounds` rather than by an oriented box
// in compound space, and other leaf types are ignored (as the reference does); move this into
// `Shape` when other users need leaf collection.
fn collect_leaf_hulls(
    shape: &ShapeRef,
    bounds: &AABox,
    position: Vec3A,
    rotation: Quat,
    scale: Vec3A,
    out: &mut Vec<(ShapeRef, Vec3A, Quat, Vec3A)>,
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
                collect_leaf_hulls(&sub.shape, bounds, p, r, sc, out);
            }
        }
    } else if let Some(scaled) = any.downcast_ref::<ScaledShape>() {
        let inner = any.as_decorated().unwrap().inner_shape();
        collect_leaf_hulls(
            inner,
            bounds,
            position,
            rotation,
            scale * scaled.scale(),
            out,
        );
    } else if let Some(rt) = any.downcast_ref::<RotatedTranslatedShape>() {
        let inner = any.as_decorated().unwrap().inner_shape();
        collect_leaf_hulls(
            inner,
            bounds,
            position,
            rotation * rt.rotation(),
            rt.transform_scale(scale),
            out,
        );
    } else if let Some(oc) = any.downcast_ref::<OffsetCenterOfMassShape>() {
        let inner = any.as_decorated().unwrap().inner_shape();
        collect_leaf_hulls(
            inner,
            bounds,
            position - rotation * (scale * oc.offset()),
            rotation,
            scale,
            out,
        );
    } else if any.sub_type() == ShapeSubType::ConvexHull {
        out.push((shape.clone(), position, rotation, scale));
    }
}
