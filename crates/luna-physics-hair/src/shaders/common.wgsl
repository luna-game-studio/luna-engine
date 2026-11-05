// Shared by every hair kernel: constants, structs (mirrored by the Rust `Gpu*` structs), the update
// context and math helpers. Buffers of vertices are transposed: vertex v of strand s is at
// `s + v * num_strands`, so the first num_strands entries are the (fixed) roots.

const PER_VERTEX_BATCH: u32 = 64u;
const PER_GRID_CELL_BATCH: u32 = 32u;
const PER_STRAND_BATCH: u32 = 32u;
const PER_RENDER_VERTEX_BATCH: u32 = 128u;
const NUM_SVERTEX_INFLUENCES: u32 = 3u;

// Density and velocity are accumulated in the grid in fixed point
const FLOAT_TO_FIXED: f32 = 1024.0;
const FIXED_TO_FLOAT: f32 = 1.0 / 1024.0;

struct HairPosition {
    position: vec3f,
    // xyz imaginary, w real
    rotation: vec4f,
}

struct HairVelocity {
    velocity: vec3f,
    angular_velocity: vec3f,
}

struct HairGlobalPoseTransform {
    position: vec3f,
    rotation: vec4f,
}

struct HairSkinWeight {
    joint_idx: u32,
    weight: f32,
}

struct HairSkinPoint {
    triangle_index: u32,
    u: f32,
    v: f32,
    to_bishop: u32,
}

struct HairSVertexInfluence {
    vertex_index: u32,
    relative_position: vec3f,
    weight: f32,
}

// Gradients are (multiplier, offset, min, max)
struct HairMaterial {
    world_transform_influence: vec4f,
    global_pose: vec4f,
    skin_global_pose: vec4f,
    gravity_factor: vec4f,
    hair_radius: vec4f,
    bend_compliance_multiplier: vec4f,
    grid_velocity_factor: vec4f,
    enable_collision: u32,
    enable_lra: u32,
    enable_grid: u32,
    friction: f32,
    exp_linear_damping_delta_time: f32,
    exp_angular_damping_delta_time: f32,
    bend_compliance_inv_delta_time_sq: f32,
    stretch_compliance_inv_delta_time_sq: f32,
    grid_density_force_factor: f32,
    inertia_multiplier: f32,
    max_linear_velocity_sq: f32,
    max_angular_velocity_sq: f32,
}

struct HairCollisionPlane {
    // xyz normal, w constant
    plane: vec4f,
    shape_index: u32,
}

struct HairCollisionShape {
    center_of_mass: vec3f,
    linear_velocity: vec3f,
    angular_velocity: vec3f,
}

struct HairUpdateContext {
    num_strands: u32,
    num_vertices: u32,
    num_grid_points: u32,
    num_render_vertices: u32,
    grid_size_min2: vec3u,
    two_div_delta_time: f32,
    grid_size_min1: vec3f,
    delta_time: f32,
    grid_offset: vec3f,
    half_delta_time: f32,
    grid_scale: vec3f,
    inv_delta_time_sq: f32,
    sub_step_gravity: vec3f,
    num_skin_vertices: u32,
    grid_stride: vec3u,
    num_skin_weights_per_vertex: u32,
    delta_transform: mat4x4f,
    scalp_to_head: mat4x4f,
    delta_transform_quat: vec4f,
    // Word offsets into the static data: fixed bits, strand fractions, strand vertex counts,
    // strand material indices
    static_offsets0: vec4u,
    // initial positions, initial Bishop frames, rest rotations, rest lengths
    static_offsets1: vec4u,
    // neutral density
    static_offsets2: vec4u,
}

struct HairIterationContext {
    // (iteration + 1) * delta_time
    accumulated_delta_time: f32,
    // 1 / (num_iterations - iteration): the part of the way to the target this iteration takes
    iteration_fraction: f32,
    pad: vec2f,
}

@group(0) @binding(0) var<uniform> ctx: HairUpdateContext;

fn square(v: f32) -> f32 {
    return v * v;
}

// Closest point to the origin on the segment a + t * ab, t in [0, 1]
fn closest_point_on_line(a: vec3f, ab: vec3f) -> vec3f {
    let v = clamp(-dot(a, ab) / dot(ab, ab), 0.0, 1.0);
    return a + v * ab;
}

fn mat44_mul_3x4(m: mat4x4f, v: vec3f) -> vec3f {
    return m[0].xyz * v.x + m[1].xyz * v.y + m[2].xyz * v.z + m[3].xyz;
}

fn mat44_mul_3x3(m: mat4x4f, v: vec3f) -> vec3f {
    return m[0].xyz * v.x + m[1].xyz * v.y + m[2].xyz * v.z;
}

fn quat_mul_vec3(q: vec4f, p: vec3f) -> vec3f {
    let v_xyz = q.xyz;
    let v_yzx = q.yzx;
    let q_cross_p = (p.yzx * v_xyz - v_yzx * p).yzx;
    let q_cross_q_cross_p = (q_cross_p.yzx * v_xyz - v_yzx * q_cross_p).yzx;
    let v = q.w * q_cross_p + q_cross_q_cross_p;
    return p + (v + v);
}

fn quat_mul_quat(l: vec4f, r: vec4f) -> vec4f {
    let x = l.w * r.x + l.x * r.w + l.y * r.z - l.z * r.y;
    let y = l.w * r.y - l.x * r.z + l.y * r.w + l.z * r.x;
    let z = l.w * r.z + l.x * r.y - l.y * r.x + l.z * r.w;
    let w = l.w * r.w - l.x * r.x - l.y * r.y - l.z * r.z;
    return vec4f(x, y, z, w);
}

// (l, 0) * r
fn quat_imaginary_mul_quat(l: vec3f, r: vec4f) -> vec4f {
    let x = l.x * r.w + l.y * r.z - l.z * r.y;
    let y = -l.x * r.z + l.y * r.w + l.z * r.x;
    let z = l.x * r.y - l.y * r.x + l.z * r.w;
    let w = -l.x * r.x - l.y * r.y - l.z * r.z;
    return vec4f(x, y, z, w);
}

fn quat_rotate_axis_z(q: vec4f) -> vec3f {
    return (q.z + q.z) * q.xyz + (q.w + q.w) * vec3f(q.y, -q.x, q.w) - vec3f(0.0, 0.0, 1.0);
}

fn quat_conjugate(q: vec4f) -> vec4f {
    return vec4f(-q.xyz, q.w);
}

// Inverse of the 32 bit unit quaternion packing (sign and index of the largest component, the
// other three in 9 bits each)
fn quat_decompress(value: u32) -> vec4f {
    let one_over_sqrt2 = 0.70710678;
    let num_bits = 9u;
    let mask = (1u << num_bits) - 1u;
    let max_value = mask - 1u;
    let half_max_value = i32(max_value >> 1u);
    let scale = 2.0 * one_over_sqrt2 / f32(max_value);

    let v3 = vec3f(
        f32(i32(value & mask) - half_max_value),
        f32(i32((value >> num_bits) & mask) - half_max_value),
        f32(i32((value >> (2u * num_bits)) & mask) - half_max_value)) * scale;
    var v = vec4f(v3, sqrt(max(1.0 - dot(v3, v3), 0.0)));
    if ((value & 0x80000000u) != 0u) {
        v = -v;
    }
    let max_element = (value >> 29u) & 3u;
    if (max_element == 0u) {
        v = v.wxyz;
    } else if (max_element == 1u) {
        v = v.xwyz;
    } else if (max_element == 2u) {
        v = v.xywz;
    }
    return v;
}

fn quat_from_mat33(c0: vec3f, c1: vec3f, c2: vec3f) -> vec4f {
    let tr = c0.x + c1.y + c2.z;
    if (tr >= 0.0) {
        let s = sqrt(tr + 1.0);
        let is = 0.5 / s;
        return vec4f((c1.z - c2.y) * is, (c2.x - c0.z) * is, (c0.y - c1.x) * is, 0.5 * s);
    }
    if (c0.x > c1.y && c0.x > c2.z) {
        let s = sqrt(c0.x - (c1.y + c2.z) + 1.0);
        let is = 0.5 / s;
        return vec4f(0.5 * s, (c1.x + c0.y) * is, (c0.z + c2.x) * is, (c1.z - c2.y) * is);
    } else if (c1.y > c2.z) {
        let s = sqrt(c1.y - (c2.z + c0.x) + 1.0);
        let is = 0.5 / s;
        return vec4f((c1.x + c0.y) * is, 0.5 * s, (c2.y + c1.z) * is, (c2.x - c0.z) * is);
    }
    let s = sqrt(c2.z - (c0.x + c1.y) + 1.0);
    let is = 0.5 / s;
    return vec4f((c0.z + c2.x) * is, (c2.y + c1.z) * is, 0.5 * s, (c0.y - c1.x) * is);
}

fn plane_from_point_and_normal(p: vec3f, n: vec3f) -> vec4f {
    return vec4f(n, -dot(n, p));
}

fn plane_signed_distance(plane: vec4f, p: vec3f) -> f32 {
    return dot(p, plane.xyz) + plane.w;
}

fn gradient_sample(sampler: vec4f, strand_fraction: f32) -> f32 {
    return min(sampler.w, max(sampler.z, sampler.y + strand_fraction * sampler.x));
}

struct GridLocation {
    index: vec3u,
    fraction: vec3f,
}

fn grid_position_to_index_and_fraction(p: vec3f) -> GridLocation {
    let grid_pos = min(max(p - ctx.grid_offset, vec3f(0.0)) * ctx.grid_scale, ctx.grid_size_min1);
    let index = min(vec3u(grid_pos), ctx.grid_size_min2);
    return GridLocation(index, grid_pos - vec3f(index));
}

fn grid_index_to_buffer_index(index: vec3u) -> u32 {
    return index.x + index.y * ctx.grid_stride.y + index.z * ctx.grid_stride.z;
}
