// Every kernel's bindings and entry point. `shaders.rs` cuts this file at the `//! kernel <name>`
// markers and builds one module per kernel from the shared snippets plus its section.

//! kernel teleport
@group(0) @binding(1) var<storage, read> static_data: array<u32>;
@group(0) @binding(2) var<storage, read_write> positions: array<HairPosition>;
@group(0) @binding(3) var<storage, read_write> velocities: array<HairVelocity>;

// Puts every vertex in its modeled pose at rest
@compute @workgroup_size(PER_VERTEX_BATCH)
fn main(@builtin(global_invocation_id) tid: vec3u) {
    let vtx = tid.x;
    if (vtx >= ctx.num_vertices) {
        return;
    }
    positions[vtx] = HairPosition(initial_position(vtx), quat_decompress(initial_bishop(vtx)));
    velocities[vtx] = HairVelocity(vec3f(0.0), vec3f(0.0));
}

//! kernel apply_delta_transform
@group(0) @binding(1) var<storage, read> static_data: array<u32>;
@group(0) @binding(2) var<storage, read> materials: array<HairMaterial>;
@group(0) @binding(3) var<storage, read_write> positions: array<HairPosition>;
@group(0) @binding(4) var<storage, read_write> velocities: array<HairVelocity>;

// Moves the vertices with the change of the hair transform, by the world transform influence
@compute @workgroup_size(PER_VERTEX_BATCH)
fn main(@builtin(global_invocation_id) tid: vec3u) {
    // Roots are skipped, they're fixed
    let vtx = tid.x + ctx.num_strands;
    if (vtx >= ctx.num_vertices || is_vertex_fixed(vtx)) {
        return;
    }
    let strand_idx = vtx % ctx.num_strands;
    let material = materials[strand_material_index(strand_idx)];
    let strand_fraction = vertex_strand_fraction(vtx);
    var pos = positions[vtx];
    var vel = velocities[vtx];

    // With influence 1 the vertex keeps its place in the world
    let influence = gradient_sample(material.world_transform_influence, strand_fraction);
    pos.position += influence * (mat44_mul_3x4(ctx.delta_transform, pos.position) - pos.position);

    // Linear interpolation of the rotation by the influence
    pos.rotation = normalize(quat_mul_quat(influence * ctx.delta_transform_quat + vec4f(0.0, 0.0, 0.0, 1.0 - influence), pos.rotation));

    vel.velocity = mat44_mul_3x3(ctx.delta_transform, vel.velocity);
    vel.angular_velocity = mat44_mul_3x3(ctx.delta_transform, vel.angular_velocity);

    positions[vtx] = pos;
    velocities[vtx] = vel;
}

//! kernel skin_vertices
@group(0) @binding(1) var<storage, read> scalp_vertices: array<f32>;
@group(0) @binding(2) var<storage, read> scalp_skin_weights: array<HairSkinWeight>;
@group(0) @binding(3) var<storage, read> scalp_joint_matrices: array<mat4x4f>;
@group(0) @binding(4) var<storage, read_write> scalp_vertices_out: array<f32>;

// Linear blend skinning of the scalp mesh
@compute @workgroup_size(PER_VERTEX_BATCH)
fn main(@builtin(global_invocation_id) tid: vec3u) {
    let vtx = tid.x;
    if (vtx >= ctx.num_skin_vertices) {
        return;
    }
    let p = vec3f(scalp_vertices[3u * vtx], scalp_vertices[3u * vtx + 1u], scalp_vertices[3u * vtx + 2u]);
    var v = vec3f(0.0);
    let w_end = (vtx + 1u) * ctx.num_skin_weights_per_vertex;
    for (var w = vtx * ctx.num_skin_weights_per_vertex; w < w_end; w++) {
        let sw = scalp_skin_weights[w];
        if (sw.weight > 0.0) {
            v += sw.weight * mat44_mul_3x4(scalp_joint_matrices[sw.joint_idx], p);
        }
    }
    scalp_vertices_out[3u * vtx] = v.x;
    scalp_vertices_out[3u * vtx + 1u] = v.y;
    scalp_vertices_out[3u * vtx + 2u] = v.z;
}

//! kernel skin_roots
@group(0) @binding(1) var<storage, read> skin_points: array<HairSkinPoint>;
@group(0) @binding(2) var<storage, read> scalp_vertices: array<f32>;
@group(0) @binding(3) var<storage, read> scalp_triangles: array<u32>;
@group(0) @binding(4) var<storage, read> static_data: array<u32>;
@group(0) @binding(5) var<storage, read_write> positions: array<HairPosition>;
@group(0) @binding(6) var<storage, read_write> global_pose_transforms: array<HairGlobalPoseTransform>;

fn scalp_vertex(i: u32) -> vec3f {
    return mat44_mul_3x3(ctx.scalp_to_head, vec3f(scalp_vertices[3u * i], scalp_vertices[3u * i + 1u], scalp_vertices[3u * i + 2u]));
}

// Places each root on its skinned scalp triangle with the triangle's frame
@compute @workgroup_size(PER_STRAND_BATCH)
fn main(@builtin(global_invocation_id) tid: vec3u) {
    let strand_idx = tid.x;
    if (strand_idx >= ctx.num_strands) {
        return;
    }
    let sp = skin_points[strand_idx];

    let tri_idx = sp.triangle_index * 3u;
    let v0 = scalp_vertex(scalp_triangles[tri_idx]);
    let v1 = scalp_vertex(scalp_triangles[tri_idx + 1u]);
    let v2 = scalp_vertex(scalp_triangles[tri_idx + 2u]);

    var root: HairPosition;
    root.position = sp.u * v0 + sp.v * v1 + (1.0 - sp.u - sp.v) * v2 + ctx.scalp_to_head[3].xyz;

    // Frame of the triangle: normal, binormal, first edge
    let tangent = normalize(v1 - v0);
    let normal = normalize(cross(tangent, v2 - v0));
    let binormal = cross(tangent, normal);
    let triangle_basis = quat_from_mat33(normal, binormal, tangent);

    // The root's new Bishop frame
    root.rotation = quat_mul_quat(triangle_basis, quat_decompress(sp.to_bishop));
    positions[strand_idx] = root;

    // Transform from the stored global pose to the skinned root
    var transform: HairGlobalPoseTransform;
    transform.rotation = quat_mul_quat(root.rotation, quat_conjugate(quat_decompress(initial_bishop(strand_idx))));
    transform.position = root.position - quat_mul_vec3(transform.rotation, initial_position(strand_idx));
    global_pose_transforms[strand_idx] = transform;
}

//! kernel apply_global_pose
@group(0) @binding(1) var<storage, read> static_data: array<u32>;
@group(0) @binding(2) var<storage, read> materials: array<HairMaterial>;
@group(0) @binding(3) var<storage, read> global_pose_transforms: array<HairGlobalPoseTransform>;
@group(0) @binding(4) var<storage, read_write> positions: array<HairPosition>;

// Hair that only follows its global pose: no simulation
@compute @workgroup_size(PER_VERTEX_BATCH)
fn main(@builtin(global_invocation_id) tid: vec3u) {
    let vtx = tid.x + ctx.num_strands;
    if (vtx >= ctx.num_vertices || is_vertex_fixed(vtx)) {
        return;
    }
    let strand_idx = vtx % ctx.num_strands;
    let material = materials[strand_material_index(strand_idx)];
    let strand_fraction = vertex_strand_fraction(vtx);
    let pos = HairPosition(vec3f(0.0), vec4f(0.0));
    positions[vtx] = apply_global_pose(pos, initial_position(vtx), quat_decompress(initial_bishop(vtx)), global_pose_transforms[strand_idx], material, strand_fraction);
}

//! kernel calculate_collision_planes
@group(0) @binding(1) var<storage, read> positions: array<HairPosition>;
@group(0) @binding(2) var<storage, read> shape_planes: array<vec4f>;
@group(0) @binding(3) var<storage, read> shape_vertices: array<f32>;
@group(0) @binding(4) var<storage, read> shape_indices: array<u32>;
@group(0) @binding(5) var<storage, read_write> collision_planes: array<HairCollisionPlane>;

fn shape_vertex(i: u32) -> vec3f {
    return vec3f(shape_vertices[3u * i], shape_vertices[3u * i + 1u], shape_vertices[3u * i + 2u]);
}

// Finds, per vertex, the contact plane of the convex hull it penetrates most (or is closest to)
@compute @workgroup_size(PER_VERTEX_BATCH)
fn main(@builtin(global_invocation_id) tid: vec3u) {
    let vtx = tid.x + ctx.num_strands;
    if (vtx >= ctx.num_vertices) {
        return;
    }
    let pos = positions[vtx].position;

    // Start with a far away plane (no collision)
    var collision_plane = HairCollisionPlane(vec4f(1.0, 0.0, 0.0, 1.0e6), 0u);
    var largest_penetration = -1.0e6;

    // Shapes: face count, then (indices start, end) per face; a face count of 0 ends the list
    var current_idx = 0u;
    var current_plane = 0u;
    for (var current_shape_idx = 0u; ; current_shape_idx++) {
        var max_distance = -1.0e6;
        var max_plane_normal = vec3f(0.0);
        var max_plane_face_info = 0u;

        let nf = shape_indices[current_idx];
        current_idx++;
        if (nf == 0u) {
            break;
        }

        // Most facing plane
        for (var f = 0u; f < nf; f++) {
            let plane = shape_planes[current_plane];
            current_plane++;
            let distance = plane_signed_distance(plane, pos);
            if (distance > max_distance) {
                max_distance = distance;
                max_plane_normal = plane.xyz;
                max_plane_face_info = current_idx;
            }
            current_idx += 2u;
        }

        // The point projected on that plane, relative to the vertex
        var closest_point = -max_distance * max_plane_normal;

        // Outside the hull the closest point may lie on an edge of the face; inside, the closest
        // face holds the closest point
        let is_outside = max_distance > 0.0;
        if (is_outside) {
            var closest_point_dist_sq = 1.0e12;
            var vi = shape_indices[max_plane_face_info];
            let vi_end = shape_indices[max_plane_face_info + 1u];
            var p1 = shape_vertex(shape_indices[vi_end - 1u]);
            for (; vi < vi_end; vi++) {
                let p2 = shape_vertex(shape_indices[vi]);

                // Only an edge the vertex is outside of can hold the closest point
                let p1_p2 = p2 - p1;
                let p1_pos = p1 - pos;
                let edge_normal = cross(p1_p2, max_plane_normal);
                if (dot(edge_normal, p1_pos) <= 0.0) {
                    let closest = closest_point_on_line(p1_pos, p1_p2);
                    let distance_sq = dot(closest, closest);
                    if (distance_sq < closest_point_dist_sq) {
                        closest_point_dist_sq = distance_sq;
                        closest_point = closest;
                    }
                }
                p1 = p2;
            }
        }

        // Keep the largest penetration
        var normal = -closest_point;
        let normal_length = length(normal);
        var penetration = normal_length;
        if (is_outside) {
            penetration = -penetration;
        } else {
            normal = -normal;
        }
        if (penetration > largest_penetration) {
            if (normal_length > 0.0) {
                normal = normal / normal_length;
            } else {
                normal = max_plane_normal;
            }
            collision_plane.plane = plane_from_point_and_normal(pos + closest_point, normal);
            collision_plane.shape_index = current_shape_idx;
            largest_penetration = penetration;
        }
    }

    collision_planes[vtx] = collision_plane;
}

//! kernel grid_clear
@group(0) @binding(1) var<storage, read_write> grid: array<vec4i>;

@compute @workgroup_size(PER_GRID_CELL_BATCH)
fn main(@builtin(global_invocation_id) tid: vec3u) {
    let index = tid.x;
    if (index >= ctx.num_grid_points) {
        return;
    }
    grid[index] = vec4i(0);
}

//! kernel grid_accumulate
@group(0) @binding(1) var<storage, read> static_data: array<u32>;
@group(0) @binding(2) var<storage, read> positions: array<HairPosition>;
@group(0) @binding(3) var<storage, read> velocities: array<HairVelocity>;
@group(0) @binding(4) var<storage, read_write> grid: array<atomic<i32>>;

fn atomic_add_velocity_and_density(cell: u32, value: vec4i) {
    atomicAdd(&grid[4u * cell], value.x);
    atomicAdd(&grid[4u * cell + 1u], value.y);
    atomicAdd(&grid[4u * cell + 2u], value.z);
    atomicAdd(&grid[4u * cell + 3u], value.w);
}

// Splats each vertex's velocity and unit mass into the 8 surrounding cells (fixed point)
@compute @workgroup_size(PER_VERTEX_BATCH)
fn main(@builtin(global_invocation_id) tid: vec3u) {
    let vtx = tid.x + ctx.num_strands;
    if (vtx >= ctx.num_vertices || is_vertex_fixed(vtx)) {
        return;
    }
    let loc = grid_position_to_index_and_fraction(positions[vtx].position);
    let ma = loc.fraction;
    let a = vec3f(1.0) - ma;

    let velocity_and_density = vec4f(velocities[vtx].velocity, 1.0) * FLOAT_TO_FIXED;

    let stride = ctx.grid_stride;
    let adr_000 = grid_index_to_buffer_index(loc.index);
    let adr_100 = adr_000 + 1u;
    let adr_010 = adr_000 + stride.y;
    let adr_110 = adr_010 + 1u;
    atomic_add_velocity_and_density(adr_000, vec4i(round(a.x * a.y * a.z * velocity_and_density)));
    atomic_add_velocity_and_density(adr_100, vec4i(round(ma.x * a.y * a.z * velocity_and_density)));
    atomic_add_velocity_and_density(adr_010, vec4i(round(a.x * ma.y * a.z * velocity_and_density)));
    atomic_add_velocity_and_density(adr_110, vec4i(round(ma.x * ma.y * a.z * velocity_and_density)));
    atomic_add_velocity_and_density(adr_000 + stride.z, vec4i(round(a.x * a.y * ma.z * velocity_and_density)));
    atomic_add_velocity_and_density(adr_100 + stride.z, vec4i(round(ma.x * a.y * ma.z * velocity_and_density)));
    atomic_add_velocity_and_density(adr_010 + stride.z, vec4i(round(a.x * ma.y * ma.z * velocity_and_density)));
    atomic_add_velocity_and_density(adr_110 + stride.z, vec4i(round(ma.x * ma.y * ma.z * velocity_and_density)));
}

//! kernel grid_normalize
@group(0) @binding(1) var<storage, read_write> grid: array<vec4i>;

// Fixed point back to float; velocity sums become average velocities
@compute @workgroup_size(PER_GRID_CELL_BATCH)
fn main(@builtin(global_invocation_id) tid: vec3u) {
    let index = tid.x;
    if (index >= ctx.num_grid_points) {
        return;
    }
    var v = vec4f(grid[index]) * FIXED_TO_FLOAT;
    let density = v.w;
    if (density > 1.0e-12) {
        v.x /= density;
        v.y /= density;
        v.z /= density;
    }
    grid[index] = bitcast<vec4i>(v);
}

//! kernel integrate
@group(0) @binding(1) var<storage, read> static_data: array<u32>;
@group(0) @binding(2) var<storage, read> grid: array<vec4f>;
@group(0) @binding(3) var<storage, read> materials: array<HairMaterial>;
@group(0) @binding(4) var<storage, read> velocities: array<HairVelocity>;
@group(0) @binding(5) var<storage, read_write> positions: array<HairPosition>;
@group(0) @binding(6) var<storage, read_write> previous_positions: array<HairPosition>;

// The first integration of a step
@compute @workgroup_size(PER_VERTEX_BATCH)
fn main(@builtin(global_invocation_id) tid: vec3u) {
    let vtx = tid.x + ctx.num_strands;
    if (vtx >= ctx.num_vertices || is_vertex_fixed(vtx)) {
        return;
    }
    let strand_idx = vtx % ctx.num_strands;
    let material = materials[strand_material_index(strand_idx)];
    let strand_fraction = vertex_strand_fraction(vtx);
    let pos = positions[vtx];
    previous_positions[vtx] = pos;
    let vel = apply_grid(pos, velocities[vtx], material, strand_fraction);
    positions[vtx] = integrate(pos, vel, material, strand_fraction);
}

//! kernel update_roots
@group(0) @binding(1) var<uniform> iteration: HairIterationContext;
@group(0) @binding(2) var<storage, read> target_positions: array<HairPosition>;
@group(0) @binding(3) var<storage, read> target_global_pose_transforms: array<HairGlobalPoseTransform>;
@group(0) @binding(4) var<storage, read_write> positions: array<HairPosition>;
@group(0) @binding(5) var<storage, read_write> global_pose_transforms: array<HairGlobalPoseTransform>;

// Moves the skinned roots part of the way to their targets for this iteration
@compute @workgroup_size(PER_STRAND_BATCH)
fn main(@builtin(global_invocation_id) tid: vec3u) {
    let strand_idx = tid.x;
    if (strand_idx >= ctx.num_strands) {
        return;
    }
    let f = iteration.iteration_fraction;
    let inv_f = 1.0 - f;

    var pos = positions[strand_idx];
    let target_pos = target_positions[strand_idx];
    pos.position = pos.position * inv_f + target_pos.position * f;
    pos.rotation = normalize(pos.rotation * inv_f + target_pos.rotation * f);
    positions[strand_idx] = pos;

    var transform = global_pose_transforms[strand_idx];
    let target_transform = target_global_pose_transforms[strand_idx];
    transform.position = transform.position * inv_f + target_transform.position * f;
    transform.rotation = normalize(transform.rotation * inv_f + target_transform.rotation * f);
    global_pose_transforms[strand_idx] = transform;
}

//! kernel update_strands
@group(0) @binding(1) var<storage, read> static_data: array<u32>;
@group(0) @binding(2) var<storage, read> materials: array<HairMaterial>;
@group(0) @binding(3) var<storage, read_write> positions: array<HairPosition>;

// Keeps a vertex within the summed rest lengths of the root (long range attachment)
fn apply_lra(x0: vec3f, max_dist: f32, v: ptr<function, HairPosition>) {
    let delta = (*v).position - x0;
    let delta_len_sq = dot(delta, delta);
    if (delta_len_sq > square(max_dist)) {
        (*v).position = x0 + delta * max_dist / sqrt(delta_len_sq);
    }
}

// Cosserat rod stretch and shear constraint between two vertices and the first one's frame
fn apply_stretch_shear(v0: ptr<function, HairPosition>, v1: ptr<function, HairPosition>, length01: f32, inv_mass0: f32, inv_mass1: f32, material: HairMaterial) {
    // A thin rod of length L has inertia ~ m L^2; take the larger mass of the two vertices
    // (the 1 / L^2 is applied below)
    let rod_inv_mass = min(inv_mass0, inv_mass1) / material.inertia_multiplier;

    // The L^2 of the rod inertia cancels against the L^2 of the constraint
    let denom = inv_mass0 + inv_mass1 + 4.0 * rod_inv_mass + material.stretch_compliance_inv_delta_time_sq;
    if (denom >= 1.0e-12) {
        let x0 = (*v0).position;
        let x1 = (*v1).position;
        var rotation1 = (*v0).rotation;
        let d3 = quat_rotate_axis_z(rotation1);
        let delta = (x1 - x0 - d3 * length01) / denom;
        (*v0).position = x0 + inv_mass0 * delta;
        (*v1).position = x1 - inv_mass1 * delta;
        // q * e3_bar = q * (0, 0, -1, 0) = [-qy, qx, -qw, qz]
        let q_e3_bar = vec4f(-rotation1.y, rotation1.x, -rotation1.w, rotation1.z);
        // 1 / L^2 * L = 1 / L
        rotation1 += (2.0 * rod_inv_mass / length01) * quat_imaginary_mul_quat(delta, q_e3_bar);
        (*v0).rotation = normalize(rotation1);
    }
}

// Cosserat rod bend and twist constraint between the frames of two consecutive rods
fn apply_bend_twist(v0: ptr<function, HairPosition>, v1: ptr<function, HairPosition>, omega0: vec4f, length01: f32, length12: f32, strand_fraction1: f32, inv_mass0: f32, inv_mass1: f32, inv_mass2: f32, material: HairMaterial) {
    // Rod inertia ~ m L^2, with the larger mass of the two vertices
    let rod_inv_mass = min(inv_mass0, inv_mass1) / (material.inertia_multiplier * square(length01));
    let rod2_inv_mass = min(inv_mass1, inv_mass2) / (material.inertia_multiplier * square(length12));

    // Bend compliance multiplier at this point of the strand
    var fraction = strand_fraction1 * 3.0;
    let idx = u32(fraction);
    fraction = fraction - f32(idx);
    let multiplier = material.bend_compliance_multiplier[idx] * (1.0 - fraction) + material.bend_compliance_multiplier[idx + 1u] * fraction;

    let denom = rod_inv_mass + rod2_inv_mass + material.bend_compliance_inv_delta_time_sq * multiplier;
    if (denom >= 1.0e-12) {
        var rotation1 = (*v0).rotation;
        var rotation2 = (*v1).rotation;
        let omega = quat_mul_quat(quat_conjugate(rotation1), rotation2);
        let omega_min_omega0 = omega - omega0;
        let omega_plus_omega0 = omega + omega0;
        // The shorter of the two rotations
        var delta_omega = select(omega_min_omega0, omega_plus_omega0, dot(omega_plus_omega0, omega_plus_omega0) < dot(omega_min_omega0, omega_min_omega0));
        delta_omega /= denom;
        // The real part of the Darboux vector doesn't vanish, so it is dropped
        delta_omega.w = 0.0;
        let delta_rod2 = rod2_inv_mass * quat_mul_quat(rotation1, delta_omega);
        rotation1 += rod_inv_mass * quat_mul_quat(rotation2, delta_omega);
        rotation2 -= delta_rod2;
        (*v0).rotation = normalize(rotation1);
        (*v1).rotation = normalize(rotation2);
    }
}

// One solver iteration over each strand, root to tip, in stitched order: stretch of the next
// rod, stretch of this rod, then the bend between them
@compute @workgroup_size(PER_STRAND_BATCH)
fn main(@builtin(global_invocation_id) tid: vec3u) {
    let strand_idx = tid.x;
    if (strand_idx >= ctx.num_strands) {
        return;
    }
    let strand_vtx_count = strand_vertex_count(strand_idx);
    let material = materials[strand_material_index(strand_idx)];

    // The first two vertices
    var vtx_idx_to_load = strand_idx;
    var inv_mass0 = vertex_inv_mass(vtx_idx_to_load);
    var length0 = initial_length(vtx_idx_to_load);
    var v0 = positions[vtx_idx_to_load];

    // Long range attachments: the vertex everything hangs from and the distance along the strand
    let x0 = initial_position(vtx_idx_to_load);
    var max_dist = length0;

    vtx_idx_to_load += ctx.num_strands;
    var inv_mass1 = vertex_inv_mass(vtx_idx_to_load);
    var strand_fraction1 = vertex_strand_fraction(vtx_idx_to_load);
    var length1 = initial_length(vtx_idx_to_load);
    var v1 = positions[vtx_idx_to_load];

    if (material.enable_lra != 0u && inv_mass1 > 0.0) {
        apply_lra(x0, max_dist, &v1);
    }
    max_dist += length1;

    var vtx_idx_to_retire = strand_idx;
    for (var vtx = 2u; vtx < strand_vtx_count; vtx++) {
        // Rest rotation at the middle vertex
        let omega0 = quat_decompress(rest_omega0(vtx_idx_to_load));

        // Next vertex
        vtx_idx_to_load += ctx.num_strands;
        let inv_mass2 = vertex_inv_mass(vtx_idx_to_load);
        let strand_fraction2 = vertex_strand_fraction(vtx_idx_to_load);
        let length2 = initial_length(vtx_idx_to_load);
        var v2 = positions[vtx_idx_to_load];

        if (material.enable_lra != 0u && inv_mass2 > 0.0) {
            apply_lra(x0, max_dist, &v2);
        }
        max_dist += length2;

        apply_stretch_shear(&v1, &v2, length1, inv_mass1, inv_mass2, material);
        apply_stretch_shear(&v0, &v1, length0, inv_mass0, inv_mass1, material);
        apply_bend_twist(&v0, &v1, omega0, length0, length1, strand_fraction1, inv_mass0, inv_mass1, inv_mass2, material);

        // Done with v0
        positions[vtx_idx_to_retire] = v0;
        vtx_idx_to_retire += ctx.num_strands;

        inv_mass0 = inv_mass1;
        inv_mass1 = inv_mass2;
        strand_fraction1 = strand_fraction2;
        length0 = length1;
        length1 = length2;
        v0 = v1;
        v1 = v2;
    }

    // The second to last vertex
    positions[vtx_idx_to_retire] = v0;
    vtx_idx_to_retire += ctx.num_strands;

    // The last vertex has no rod of its own: it takes the rotation of the one before
    v1.rotation = v0.rotation;
    positions[vtx_idx_to_retire] = v1;
}

//! kernel update_velocity
@group(0) @binding(1) var<uniform> iteration: HairIterationContext;
@group(0) @binding(2) var<storage, read> static_data: array<u32>;
@group(0) @binding(3) var<storage, read> materials: array<HairMaterial>;
@group(0) @binding(4) var<storage, read> previous_positions: array<HairPosition>;
@group(0) @binding(5) var<storage, read> global_pose_transforms: array<HairGlobalPoseTransform>;
@group(0) @binding(6) var<storage, read> collision_shapes: array<HairCollisionShape>;
@group(0) @binding(7) var<storage, read> collision_planes: array<HairCollisionPlane>;
@group(0) @binding(8) var<storage, read_write> positions: array<HairPosition>;
@group(0) @binding(9) var<storage, read_write> velocities: array<HairVelocity>;

// The last iteration of a step: global pose, collision and the final velocities
@compute @workgroup_size(PER_VERTEX_BATCH)
fn main(@builtin(global_invocation_id) tid: vec3u) {
    let vtx = tid.x + ctx.num_strands;
    if (vtx >= ctx.num_vertices || is_vertex_fixed(vtx)) {
        return;
    }
    let strand_idx = vtx % ctx.num_strands;
    let material = materials[strand_material_index(strand_idx)];
    let strand_fraction = vertex_strand_fraction(vtx);

    let pos = apply_global_pose(positions[vtx], initial_position(vtx), quat_decompress(initial_bishop(vtx)), global_pose_transforms[strand_idx], material, strand_fraction);
    let pv = apply_collision_and_update_velocity(vtx, pos, previous_positions[vtx], material, strand_fraction);

    positions[vtx] = pv.pos;
    velocities[vtx] = limit_velocity(pv.vel, material);
}

//! kernel update_velocity_integrate
@group(0) @binding(1) var<uniform> iteration: HairIterationContext;
@group(0) @binding(2) var<storage, read> static_data: array<u32>;
@group(0) @binding(3) var<storage, read> grid: array<vec4f>;
@group(0) @binding(4) var<storage, read> materials: array<HairMaterial>;
@group(0) @binding(5) var<storage, read> global_pose_transforms: array<HairGlobalPoseTransform>;
@group(0) @binding(6) var<storage, read> collision_shapes: array<HairCollisionShape>;
@group(0) @binding(7) var<storage, read> collision_planes: array<HairCollisionPlane>;
@group(0) @binding(8) var<storage, read_write> previous_positions: array<HairPosition>;
@group(0) @binding(9) var<storage, read_write> positions: array<HairPosition>;

// An inner iteration: the velocity update of this iteration fused with the integration of the next
@compute @workgroup_size(PER_VERTEX_BATCH)
fn main(@builtin(global_invocation_id) tid: vec3u) {
    let vtx = tid.x + ctx.num_strands;
    if (vtx >= ctx.num_vertices || is_vertex_fixed(vtx)) {
        return;
    }
    let strand_idx = vtx % ctx.num_strands;
    let material = materials[strand_material_index(strand_idx)];
    let strand_fraction = vertex_strand_fraction(vtx);

    // Velocity update; the velocity stays local
    let pos = apply_global_pose(positions[vtx], initial_position(vtx), quat_decompress(initial_bishop(vtx)), global_pose_transforms[strand_idx], material, strand_fraction);
    let pv = apply_collision_and_update_velocity(vtx, pos, previous_positions[vtx], material, strand_fraction);
    var vel = limit_velocity(pv.vel, material);

    // Integration
    previous_positions[vtx] = pv.pos;
    vel = apply_grid(pv.pos, vel, material, strand_fraction);
    positions[vtx] = integrate(pv.pos, vel, material, strand_fraction);
}

//! kernel calculate_render_positions
@group(0) @binding(1) var<storage, read> svertex_influences: array<HairSVertexInfluence>;
@group(0) @binding(2) var<storage, read> positions: array<HairPosition>;
@group(0) @binding(3) var<storage, read_write> render_positions: array<f32>;

// Each render vertex follows its simulated vertices, weighted
@compute @workgroup_size(PER_RENDER_VERTEX_BATCH)
fn main(@builtin(global_invocation_id) tid: vec3u) {
    let vtx = tid.x;
    if (vtx >= ctx.num_render_vertices) {
        return;
    }
    var out_position = vec3f(0.0);
    for (var idx = vtx * NUM_SVERTEX_INFLUENCES; idx < (vtx + 1u) * NUM_SVERTEX_INFLUENCES; idx++) {
        let inf = svertex_influences[idx];
        let sim_vtx = positions[inf.vertex_index];
        out_position += inf.weight * (sim_vtx.position + quat_mul_vec3(sim_vtx.rotation, inf.relative_position));
    }
    render_positions[3u * vtx] = out_position.x;
    render_positions[3u * vtx + 1u] = out_position.y;
    render_positions[3u * vtx + 2u] = out_position.z;
}
