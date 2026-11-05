//! WGSL for every pass. Each shader is the shared prelude plus its own bindings and entry points;
//! only core WebGPU features are used.

/// Structs mirroring the Rust GPU structs, and helpers that only take parameters.
const PRELUDE: &str = r#"
const PI: f32 = 3.14159265;
const NO_TRIANGLE: u32 = 0xffffffffu;

struct View {
    clip_from_world: mat4x4f,
    world_from_clip: mat4x4f,
    // the previous frame's clip_from_world, which the HZB at the frame start was built with
    prev_clip_from_world: mat4x4f,
    // left, right, bottom, top, near; xyz normal pointing inside, w distance
    planes: array<vec4f, 5>,
    // xyz eye position, w near plane distance
    eye: vec4f,
    // width, height, projection scale (pixels per unit at distance 1), LOD threshold in pixels
    viewport: vec4f,
    sky: vec4f,
    // instance slots, light count, debug view, visible cluster budget
    counts: vec4u,
    // visible triangle budget, nonzero when the HZB holds the previous frame's depth, node queue
    // capacity, mesh count
    budgets: vec4u,
}

struct Cluster {
    vertex_offset: u32,
    triangle_offset: u32,
    // vertex count in byte 0, triangle count in byte 1
    counts: u32,
    group: u32,
    cull_sphere: vec4f,
    self_lod_sphere: vec4f,
    self_error: f32,
    parent_error: f32,
    pad: vec2u,
}

struct Group {
    lod_sphere: vec4f,
    parent_error: f32,
    first_cluster: u32,
    cluster_count: u32,
    depth: u32,
}

struct Vertex {
    px: f32,
    py: f32,
    pz: f32,
    normal_oct: u32,
    u: f32,
    v: f32,
}

struct Instance {
    world_from_local: mat4x4f,
    normal_from_local: mat4x4f,
    prev_world_from_local: mat4x4f,
    material: u32,
    max_scale: f32,
    // index into the meshes; free slots hold an index past the last mesh
    mesh: u32,
    pad: u32,
}

struct Material {
    base_color: vec4f,
    emissive: vec3f,
    metallic: f32,
    roughness: f32,
}

struct Light {
    // directional: xyz direction the light travels, w = 0; point: xyz position, w = 1
    position: vec4f,
    // rgb radiance scale, w = range (point lights)
    color: vec4f,
}

struct CounterValues {
    // visible cluster slots taken, reserved triangles, kept triangles, dropped clusters and
    // triangles, clusters culled by occlusion
    clusters: u32,
    reserved: u32,
    triangles: u32,
    dropped_clusters: u32,
    dropped_triangles: u32,
    occluded: u32,
    // the visible clusters and kept triangles of pass 1, written after it
    first_clusters: u32,
    first_triangles: u32,
    // children queued after the seeds, nodes left for pass 2, the current level's queue range,
    // and where the next level starts
    nodes: u32,
    node_candidates: u32,
    level_start: u32,
    level_end: u32,
    mark: u32,
    // clusters queued for the cluster cull, the range the current cull pass covers, clusters
    // reaching the cluster test, and nodes culled by occlusion
    work: u32,
    work_start: u32,
    work_end: u32,
    tested: u32,
    occluded_nodes: u32,
    // instances seeding the traversal, left by pass 1 for pass 2, culled by occlusion
    visible_instances: u32,
    instance_candidates: u32,
    occluded_instances: u32,
    pad: array<u32, 11>,
}

fn triangle_count(c: Cluster) -> u32 {
    return (c.counts >> 8u) & 0xffu;
}

fn vertex_position(v: Vertex) -> vec3f {
    return vec3f(v.px, v.py, v.pz);
}

fn unpack_normal(packed: u32) -> vec3f {
    let e = unpack2x16snorm(packed);
    var n = vec3f(e, 1.0 - abs(e.x) - abs(e.y));
    if n.z < 0.0 {
        let s = select(vec2f(-1.0), vec2f(1.0), n.xy >= vec2f(0.0));
        n = vec3f((1.0 - abs(n.yx)) * s, n.z);
    }
    return normalize(n);
}

// Whether `error` at a mesh-space LOD sphere projects to at most the threshold, seen from the
// sphere's closest point; the same formula as the CPU `LodProjection`.
fn imperceptible(view: View, inst: Instance, sphere: vec4f, error: f32) -> bool {
    let center = (inst.world_from_local * vec4f(sphere.xyz, 1.0)).xyz;
    let d = max(distance(view.eye.xyz, center) - sphere.w * inst.max_scale, view.eye.w);
    return error * inst.max_scale * view.viewport.z <= view.viewport.w * d;
}

fn workgroup_index(wg: vec3u, groups: vec3u) -> u32 {
    return wg.x + wg.y * groups.x;
}

// Indirect dispatch arguments for `n` workgroups, as a 2D grid past the per-dimension limit.
fn grid(n: u32) -> vec3u {
    return vec3u(min(n, 65535u), (n + 65534u) / 65535u, 1u);
}
"#;

/// Helpers reading the geometry pools; shaders using them bind `clusters`, `vertices`, `triangles`.
const GEOMETRY: &str = r#"
// Local vertex index stored at byte `byte` of the triangle pool.
fn local_index(byte: u32) -> u32 {
    return (triangles[byte >> 2u] >> ((byte & 3u) * 8u)) & 0xffu;
}

fn corner(c: Cluster, triangle: u32, k: u32) -> Vertex {
    return vertices[c.vertex_offset + local_index(c.triangle_offset + triangle * 3u + k)];
}
"#;

const CULL_COMMON: &str = r#"
// Same layout as `CounterValues`, with the counters the cull passes add to as atomics.
struct Counters {
    clusters: atomic<u32>,
    reserved: atomic<u32>,
    triangles: atomic<u32>,
    dropped_clusters: atomic<u32>,
    dropped_triangles: atomic<u32>,
    occluded: atomic<u32>,
    first_clusters: u32,
    first_triangles: u32,
    nodes: atomic<u32>,
    node_candidates: atomic<u32>,
    level_start: u32,
    level_end: u32,
    mark: u32,
    work: atomic<u32>,
    work_start: u32,
    work_end: u32,
    tested: atomic<u32>,
    occluded_nodes: atomic<u32>,
    visible_instances: atomic<u32>,
    instance_candidates: atomic<u32>,
    occluded_instances: atomic<u32>,
    pad: array<u32, 11>,
}

fn hzb_depth(p: vec2u, mip: u32) -> f32 {
    return textureLoad(hzb, min(p, textureDimensions(hzb, mip) - 1u), mip).r;
}

// Whether the world-space sphere lies entirely behind the depth in the HZB, projected with
// `clip_from_world`. Spheres crossing the near plane or off screen are never hidden.
fn hidden(clip_from_world: mat4x4f, center: vec3f, radius: f32) -> bool {
    var lo = vec2f(1e30);
    var hi = vec2f(-1e30);
    var nearest = 0.0;
    for (var i = 0u; i < 8u; i++) {
        let corner = center + radius * (vec3f(vec3u(i, i >> 1u, i >> 2u) & vec3u(1u)) * 2.0 - 1.0);
        let clip = clip_from_world * vec4f(corner, 1.0);
        if clip.w <= 0.0 || clip.z > clip.w {
            return false;
        }
        let ndc = clip.xyz / clip.w;
        lo = min(lo, ndc.xy);
        hi = max(hi, ndc.xy);
        nearest = max(nearest, ndc.z);
    }
    let size = view.viewport.xy;
    // Pixel rectangle, y down.
    let a = vec2f(lo.x * 0.5 + 0.5, 0.5 - hi.y * 0.5) * size;
    let b = vec2f(hi.x * 0.5 + 0.5, 0.5 - lo.y * 0.5) * size;
    if any(b < vec2f(0.0)) || any(a >= size) {
        return false;
    }
    let p0 = vec2u(clamp(a, vec2f(0.0), size - 1.0));
    let p1 = vec2u(clamp(b, vec2f(0.0), size - 1.0));
    // The finest mip where the rectangle spans at most 2 x 2 texels.
    let levels = textureNumLevels(hzb);
    var mip = 0u;
    while mip + 1u < levels && any((p1 >> vec2u(mip + 1u)) - (p0 >> vec2u(mip + 1u)) > vec2u(1u)) {
        mip++;
    }
    let t0 = p0 >> vec2u(mip + 1u);
    let t1 = p1 >> vec2u(mip + 1u);
    let farthest = min(
        min(hzb_depth(t0, mip), hzb_depth(vec2u(t1.x, t0.y), mip)),
        min(hzb_depth(vec2u(t0.x, t1.y), mip), hzb_depth(t1, mip)),
    );
    return nearest < farthest;
}

// For a mesh-space bounding sphere of an instance.
fn outside_frustum(inst: Instance, sphere: vec4f) -> bool {
    let center = (inst.world_from_local * vec4f(sphere.xyz, 1.0)).xyz;
    let radius = sphere.w * inst.max_scale;
    for (var i = 0u; i < 5u; i++) {
        if dot(view.planes[i].xyz, center) + view.planes[i].w < -radius {
            return true;
        }
    }
    return false;
}

fn hidden_now(inst: Instance, sphere: vec4f) -> bool {
    let center = (inst.world_from_local * vec4f(sphere.xyz, 1.0)).xyz;
    return hidden(view.clip_from_world, center, sphere.w * inst.max_scale);
}

// Tests where the sphere was in the previous frame, which is what the HZB at the frame start shows.
fn hidden_before(inst: Instance, sphere: vec4f) -> bool {
    let center = (inst.prev_world_from_local * vec4f(sphere.xyz, 1.0)).xyz;
    return hidden(view.prev_clip_from_world, center, sphere.w * inst.max_scale);
}

fn thread_index(wg: vec3u, groups_count: vec3u, lane: u32) -> u32 {
    return workgroup_index(wg, groups_count) * 64u + lane;
}
"#;

const TRAVERSE: &str = r#"
struct Node {
    lod_sphere: vec4f,
    max_parent_error: f32,
    child_offset: u32,
    child_count: u32,
    group: u32,
}

@group(0) @binding(0) var<uniform> view: View;
@group(0) @binding(1) var<storage, read> groups: array<Group>;
@group(0) @binding(2) var<storage, read> instances: array<Instance>;
@group(0) @binding(3) var<storage, read> nodes: array<Node>;
// mesh-space sphere around the cull spheres of every cluster below the node
@group(0) @binding(4) var<storage, read> node_bounds: array<vec4f>;
// (instance, node): the roots of visible instances and the children found so far from index 0;
// from index `view.budgets.z` the nodes pass 1 left for pass 2 and the roots of instances pass 2
// found visible
@group(0) @binding(5) var<storage, read_write> node_queue: array<vec2u>;
// (instance, cluster) for the cluster cull
@group(0) @binding(6) var<storage, read_write> work: array<vec2u>;
@group(0) @binding(7) var<storage, read_write> counters: Counters;
@group(0) @binding(8) var hzb: texture_2d<f32>;

// Drops the node's subtree when it holds no cluster of the LOD cut or is outside the frustum or
// hidden; otherwise queues its children, or for a leaf its group's clusters.
fn visit(item: vec2u, second: bool) {
    let inst = instances[item.x];
    let node = nodes[item.y];
    // Below a node whose largest parent error is imperceptible no cluster is in the cut. The
    // widening absorbs the slack the offline builder allows in nesting LOD spheres.
    let lod = vec4f(node.lod_sphere.xyz, node.lod_sphere.w * 1.0001 + 1e-6);
    if imperceptible(view, inst, lod, node.max_parent_error) {
        return;
    }
    let bounds = node_bounds[item.y];
    if outside_frustum(inst, bounds) {
        return;
    }
    if second {
        if hidden_now(inst, bounds) {
            atomicAdd(&counters.occluded_nodes, 1u);
            return;
        }
    } else if view.budgets.y != 0u && hidden_before(inst, bounds) {
        node_queue[view.budgets.z + atomicAdd(&counters.node_candidates, 1u)] = item;
        return;
    }
    if node.child_count == 0u {
        let g = groups[node.group];
        let first = atomicAdd(&counters.work, g.cluster_count);
        atomicAdd(&counters.tested, g.cluster_count);
        for (var k = 0u; k < g.cluster_count; k++) {
            work[first + k] = vec2u(item.x, g.first_cluster + k);
        }
    } else {
        let first = atomicAdd(&counters.nodes, node.child_count);
        for (var k = 0u; k < node.child_count; k++) {
            node_queue[first + k] = vec2u(item.x, node.child_offset + k);
        }
    }
}

// Pass 1 visits one BVH level; subtrees hidden in the previous frame's HZB wait for pass 2.
@compute @workgroup_size(64)
fn traverse_first(
    @builtin(workgroup_id) wg: vec3u,
    @builtin(num_workgroups) groups_count: vec3u,
    @builtin(local_invocation_index) lane: u32,
) {
    let i = counters.level_start + thread_index(wg, groups_count, lane);
    if i < counters.level_end {
        visit(node_queue[i], false);
    }
}

// Pass 2 visits one level, starting from the nodes pass 1 left, against the current HZB.
@compute @workgroup_size(64)
fn traverse_second(
    @builtin(workgroup_id) wg: vec3u,
    @builtin(num_workgroups) groups_count: vec3u,
    @builtin(local_invocation_index) lane: u32,
) {
    let i = counters.level_start + thread_index(wg, groups_count, lane);
    if i < counters.level_end {
        visit(node_queue[i], true);
    }
}
"#;

const INSTANCES: &str = r#"
struct Mesh {
    // mesh-space sphere around every cluster
    bounds: vec4f,
    // the BVH roots, one per LOD level, are nodes[node_offset..][..level_count]
    node_offset: u32,
    level_count: u32,
    pad: vec2u,
}

@group(0) @binding(0) var<uniform> view: View;
@group(0) @binding(1) var<storage, read> meshes: array<Mesh>;
@group(0) @binding(2) var<storage, read> instances: array<Instance>;
@group(0) @binding(3) var<storage, read_write> node_queue: array<vec2u>;
// instance slots pass 1 found hidden in the previous frame's HZB
@group(0) @binding(4) var<storage, read_write> instance_candidates: array<u32>;
@group(0) @binding(5) var<storage, read_write> counters: Counters;
@group(0) @binding(6) var hzb: texture_2d<f32>;

// Queues the instance's BVH roots at `first`.
fn seed(slot: u32, mesh: Mesh, first: u32) {
    atomicAdd(&counters.visible_instances, 1u);
    for (var r = 0u; r < mesh.level_count; r++) {
        node_queue[first + r] = vec2u(slot, mesh.node_offset + r);
    }
}

// Pass 1: instances in the frustum seed the traversal, unless the previous frame's HZB hid them.
@compute @workgroup_size(64)
fn instance_cull_first(
    @builtin(workgroup_id) wg: vec3u,
    @builtin(num_workgroups) groups_count: vec3u,
    @builtin(local_invocation_index) lane: u32,
) {
    let slot = thread_index(wg, groups_count, lane);
    if slot >= view.counts.x {
        return;
    }
    let inst = instances[slot];
    if inst.mesh >= view.budgets.w {
        return;
    }
    let mesh = meshes[inst.mesh];
    if outside_frustum(inst, mesh.bounds) {
        return;
    }
    if view.budgets.y != 0u && hidden_before(inst, mesh.bounds) {
        instance_candidates[atomicAdd(&counters.instance_candidates, 1u)] = slot;
        return;
    }
    seed(slot, mesh, atomicAdd(&counters.nodes, mesh.level_count));
}

// Pass 2: the instances pass 1 left, against the HZB of what pass 1 drew.
@compute @workgroup_size(64)
fn instance_cull_second(
    @builtin(workgroup_id) wg: vec3u,
    @builtin(num_workgroups) groups_count: vec3u,
    @builtin(local_invocation_index) lane: u32,
) {
    let i = thread_index(wg, groups_count, lane);
    if i >= atomicLoad(&counters.instance_candidates) {
        return;
    }
    let slot = instance_candidates[i];
    let inst = instances[slot];
    let mesh = meshes[inst.mesh];
    if hidden_now(inst, mesh.bounds) {
        atomicAdd(&counters.occluded_instances, 1u);
        return;
    }
    seed(slot, mesh, view.budgets.z + atomicAdd(&counters.node_candidates, mesh.level_count));
}
"#;

const CULL: &str = r#"
@group(0) @binding(0) var<uniform> view: View;
@group(0) @binding(1) var<storage, read> clusters: array<Cluster>;
@group(0) @binding(2) var<storage, read> groups: array<Group>;
@group(0) @binding(3) var<storage, read> instances: array<Instance>;
// (instance, cluster) queued by the traversal, then the clusters pass 1 left for pass 2
@group(0) @binding(4) var<storage, read_write> work: array<vec2u>;
// (instance, cluster, first triangle slot, triangle count)
@group(0) @binding(5) var<storage, read_write> visible: array<vec4u>;
@group(0) @binding(6) var<storage, read_write> counters: Counters;
// R32Float depth pyramid: texel (x, y) of mip m holds the farthest (smallest reverse-Z) depth of
// the pixels [x, x + 1] * 2^(m + 1) by [y, y + 1] * 2^(m + 1)
@group(0) @binding(7) var hzb: texture_2d<f32>;

// Whether the cluster is in the LOD cut and its cull sphere touches the frustum.
fn in_cut_and_frustum(inst: Instance, c: Cluster) -> bool {
    return !imperceptible(view, inst, groups[c.group].lod_sphere, c.parent_error)
        && imperceptible(view, inst, c.self_lod_sphere, c.self_error)
        && !outside_frustum(inst, c.cull_sphere);
}

fn draw(item: vec2u, c: Cluster) {
    let n = triangle_count(c);
    let slot = atomicAdd(&counters.clusters, 1u);
    if slot >= view.counts.w {
        atomicAdd(&counters.dropped_clusters, 1u);
        atomicAdd(&counters.dropped_triangles, n);
        return;
    }
    // Reservations past the budget fail from the first failing one on, so kept triangles stay
    // contiguous from slot 0.
    let first = atomicAdd(&counters.reserved, n);
    var kept = n;
    if first + n > view.budgets.x {
        atomicAdd(&counters.dropped_triangles, n);
        kept = 0u;
    } else {
        atomicAdd(&counters.triangles, n);
    }
    visible[slot] = vec4u(item, first, kept);
}

// Pass 1: clusters hidden in the previous frame's HZB wait for pass 2, the rest are drawn.
@compute @workgroup_size(64)
fn cull_first(
    @builtin(workgroup_id) wg: vec3u,
    @builtin(num_workgroups) groups_count: vec3u,
    @builtin(local_invocation_index) lane: u32,
) {
    let i = counters.work_start + thread_index(wg, groups_count, lane);
    if i >= counters.work_end {
        return;
    }
    let item = work[i];
    let c = clusters[item.y];
    let inst = instances[item.x];
    if !in_cut_and_frustum(inst, c) {
        return;
    }
    if view.budgets.y != 0u && hidden_before(inst, c.cull_sphere) {
        work[atomicAdd(&counters.work, 1u)] = item;
        return;
    }
    draw(item, c);
}

// Pass 2: the clusters pass 1 left and those of the subtrees it left, against the HZB of what
// pass 1 drew.
@compute @workgroup_size(64)
fn cull_second(
    @builtin(workgroup_id) wg: vec3u,
    @builtin(num_workgroups) groups_count: vec3u,
    @builtin(local_invocation_index) lane: u32,
) {
    let i = counters.work_start + thread_index(wg, groups_count, lane);
    if i >= counters.work_end {
        return;
    }
    let item = work[i];
    let c = clusters[item.y];
    let inst = instances[item.x];
    if !in_cut_and_frustum(inst, c) {
        return;
    }
    if hidden_now(inst, c.cull_sphere) {
        atomicAdd(&counters.occluded, 1u);
        return;
    }
    draw(item, c);
}
"#;

// Single-thread passes that turn counters into the ranges and indirect arguments of the next pass.
const FINALIZE: &str = r#"
@group(0) @binding(0) var<uniform> view: View;
@group(0) @binding(1) var<storage, read_write> counters: CounterValues;
// u32 offsets: 0 pass 1 draw (vertex count, instance count, first vertex, first instance),
// 4 pass 1 expand, 8 cluster cull, 12 pass 2 expand, 20 traversal and 24 pass 2 instance cull
// dispatches (x, y, z, unused), 16 pass 2 draw
@group(0) @binding(2) var<storage, read_write> args: array<u32, 28>;

fn draw_args(base: u32, first_triangle: u32, triangles: u32) {
    args[base] = 3u * triangles;
    args[base + 1u] = 1u;
    args[base + 2u] = 3u * first_triangle;
    args[base + 3u] = 0u;
}

fn dispatch_args(base: u32, n: u32) {
    let g = grid(n);
    args[base] = g.x;
    args[base + 1u] = g.y;
    args[base + 2u] = g.z;
}

// Next traversal level: node_queue[start, end). The cluster cull covers what this cull pass has
// queued so far, so after the last level it covers all of it.
fn level(start: u32, end: u32) {
    counters.level_start = start;
    counters.level_end = end;
    dispatch_args(20u, (end - start + 63u) / 64u);
    counters.work_end = counters.work;
    dispatch_args(8u, (counters.work_end - counters.work_start + 63u) / 64u);
}

// Pass 1 starts at the roots the instance cull queued.
@compute @workgroup_size(1)
fn traverse_seeds() {
    counters.work_start = 0u;
    counters.mark = counters.nodes;
    level(0u, counters.nodes);
}

// Pass 2 starts at the nodes pass 1 left and the roots of the instances it left, and culls the
// clusters queued after pass 1's.
@compute @workgroup_size(1)
fn traverse_candidates() {
    counters.work_start = counters.work_end;
    counters.mark = counters.nodes;
    level(view.budgets.z, view.budgets.z + counters.node_candidates);
}

@compute @workgroup_size(1)
fn traverse_next() {
    let end = counters.nodes;
    level(counters.mark, end);
    counters.mark = end;
}

@compute @workgroup_size(1)
fn instance_args() {
    dispatch_args(24u, (counters.instance_candidates + 63u) / 64u);
}

@compute @workgroup_size(1)
fn finalize_first() {
    let n = min(counters.clusters, view.counts.w);
    counters.first_clusters = n;
    counters.first_triangles = counters.triangles;
    draw_args(0u, 0u, counters.triangles);
    dispatch_args(4u, n);
}

@compute @workgroup_size(1)
fn finalize_second() {
    let n = min(counters.clusters, view.counts.w);
    dispatch_args(12u, n - counters.first_clusters);
    draw_args(16u, counters.first_triangles, counters.triangles - counters.first_triangles);
}
"#;

const EXPAND: &str = r#"
@group(0) @binding(0) var<uniform> view: View;
@group(0) @binding(1) var<storage, read> counters: CounterValues;
@group(0) @binding(2) var<storage, read> visible: array<vec4u>;
@group(0) @binding(3) var<storage, read_write> visible_triangles: array<u32>;

fn expand_slot(slot: u32, lane: u32) {
    if slot >= min(counters.clusters, view.counts.w) {
        return;
    }
    let v = visible[slot];
    if lane < v.w {
        visible_triangles[v.z + lane] = (slot << 7u) | lane;
    }
}

@compute @workgroup_size(128)
fn expand_first(
    @builtin(workgroup_id) wg: vec3u,
    @builtin(num_workgroups) groups_count: vec3u,
    @builtin(local_invocation_index) lane: u32,
) {
    expand_slot(workgroup_index(wg, groups_count), lane);
}

// The clusters pass 2 appended after those of pass 1.
@compute @workgroup_size(128)
fn expand_second(
    @builtin(workgroup_id) wg: vec3u,
    @builtin(num_workgroups) groups_count: vec3u,
    @builtin(local_invocation_index) lane: u32,
) {
    expand_slot(counters.first_clusters + workgroup_index(wg, groups_count), lane);
}
"#;

// One HZB mip: each texel is the farthest (smallest reverse-Z) depth of the 2 x 2 source texels it
// covers, clamped at odd edges. The source is `src`, read through `load`.
const HZB: &str = r#"
@group(0) @binding(1) var dst: texture_storage_2d<r32float, write>;

@compute @workgroup_size(8, 8)
fn hzb(@builtin(global_invocation_id) gid: vec3u) {
    if any(gid.xy >= textureDimensions(dst)) {
        return;
    }
    let last = textureDimensions(src) - 1u;
    let p = gid.xy * 2u;
    let farthest = min(
        min(load(min(p, last)), load(min(p + vec2u(1u, 0u), last))),
        min(load(min(p + vec2u(0u, 1u), last)), load(min(p + vec2u(1u), last))),
    );
    textureStore(dst, gid.xy, vec4f(farthest));
}
"#;

const HZB_FROM_DEPTH: &str = r#"
@group(0) @binding(0) var src: texture_depth_2d;

fn load(p: vec2u) -> f32 {
    return textureLoad(src, p, 0);
}
"#;

const HZB_FROM_MIP: &str = r#"
@group(0) @binding(0) var src: texture_2d<f32>;

fn load(p: vec2u) -> f32 {
    return textureLoad(src, p, 0).r;
}
"#;

const RASTER: &str = r#"
@group(0) @binding(0) var<uniform> view: View;
@group(0) @binding(1) var<storage, read> visible_triangles: array<u32>;
@group(0) @binding(2) var<storage, read> visible: array<vec4u>;
@group(0) @binding(3) var<storage, read> clusters: array<Cluster>;
@group(0) @binding(4) var<storage, read> vertices: array<Vertex>;
@group(0) @binding(5) var<storage, read> triangles: array<u32>;
@group(0) @binding(6) var<storage, read> instances: array<Instance>;

struct RasterOut {
    @builtin(position) position: vec4f,
    @location(0) @interpolate(flat) id: u32,
}

@vertex
fn raster_vs(@builtin(vertex_index) index: u32) -> RasterOut {
    let id = visible_triangles[index / 3u];
    let v = visible[id >> 7u];
    let p = vertex_position(corner(clusters[v.y], id & 127u, index % 3u));
    let world = instances[v.x].world_from_local * vec4f(p, 1.0);
    return RasterOut(view.clip_from_world * world, id);
}

@fragment
fn raster_fs(in: RasterOut) -> @location(0) u32 {
    return in.id;
}
"#;

const RESOLVE: &str = r#"
@group(0) @binding(0) var<uniform> view: View;
@group(0) @binding(1) var vis: texture_2d<u32>;
@group(0) @binding(2) var<storage, read> visible: array<vec4u>;
@group(0) @binding(3) var<storage, read> clusters: array<Cluster>;
@group(0) @binding(4) var<storage, read> vertices: array<Vertex>;
@group(0) @binding(5) var<storage, read> triangles: array<u32>;
@group(0) @binding(6) var<storage, read> instances: array<Instance>;
@group(0) @binding(7) var<storage, read> materials: array<Material>;
@group(0) @binding(8) var albedo_metal: texture_storage_2d<rgba8unorm, write>;
@group(0) @binding(9) var normal_rough: texture_storage_2d<rgba16float, write>;
@group(0) @binding(10) var emissive: texture_storage_2d<rgba16float, write>;

// Barycentrics of the hit of the ray `origin + t * dir` with the triangle's plane.
fn barycentrics(origin: vec3f, dir: vec3f, p0: vec3f, p1: vec3f, p2: vec3f) -> vec3f {
    let e1 = p1 - p0;
    let e2 = p2 - p0;
    let h = cross(dir, e2);
    let a = dot(e1, h);
    if abs(a) < 1e-12 {
        return vec3f(1.0 / 3.0);
    }
    let s = origin - p0;
    let u = dot(s, h) / a;
    let w = dot(dir, cross(s, e1)) / a;
    return vec3f(1.0 - u - w, u, w);
}

@compute @workgroup_size(8, 8)
fn resolve(@builtin(global_invocation_id) gid: vec3u) {
    let size = textureDimensions(vis);
    if gid.x >= size.x || gid.y >= size.y {
        return;
    }
    let id = textureLoad(vis, gid.xy, 0).r;
    if id == NO_TRIANGLE {
        textureStore(albedo_metal, gid.xy, vec4f(0.0));
        textureStore(normal_rough, gid.xy, vec4f(0.0));
        textureStore(emissive, gid.xy, vec4f(0.0));
        return;
    }
    let v = visible[id >> 7u];
    let c = clusters[v.y];
    let inst = instances[v.x];
    var p: array<vec3f, 3>;
    var n: array<vec3f, 3>;
    for (var k = 0u; k < 3u; k++) {
        let vert = corner(c, id & 127u, k);
        p[k] = (inst.world_from_local * vec4f(vertex_position(vert), 1.0)).xyz;
        n[k] = unpack_normal(vert.normal_oct);
    }
    let ndc = vec2f(
        (f32(gid.x) + 0.5) / f32(size.x) * 2.0 - 1.0,
        1.0 - (f32(gid.y) + 0.5) / f32(size.y) * 2.0,
    );
    // Reverse-Z: NDC depth 1 is the near plane.
    let near = view.world_from_clip * vec4f(ndc, 1.0, 1.0);
    let dir = normalize(near.xyz / near.w - view.eye.xyz);
    let b = barycentrics(view.eye.xyz, dir, p[0], p[1], p[2]);
    let local_normal = b.x * n[0] + b.y * n[1] + b.z * n[2];
    let normal = normalize((inst.normal_from_local * vec4f(local_normal, 0.0)).xyz);
    let m = materials[inst.material];
    textureStore(albedo_metal, gid.xy, vec4f(m.base_color.rgb, m.metallic));
    textureStore(normal_rough, gid.xy, vec4f(normal, m.roughness));
    textureStore(emissive, gid.xy, vec4f(m.emissive, 0.0));
}
"#;

const LIGHTING: &str = r#"
@group(0) @binding(0) var<uniform> view: View;
@group(0) @binding(1) var depth: texture_depth_2d;
@group(0) @binding(2) var albedo_metal: texture_2d<f32>;
@group(0) @binding(3) var normal_rough: texture_2d<f32>;
@group(0) @binding(4) var emissive: texture_2d<f32>;
@group(0) @binding(5) var<storage, read> lights: array<Light>;
@group(0) @binding(6) var hdr: texture_storage_2d<rgba16float, write>;

const AMBIENT: f32 = 0.03;

// Cook-Torrance GGX specular plus Lambert diffuse for one light.
fn shade(n: vec3f, v: vec3f, l: vec3f, radiance: vec3f, albedo: vec3f, metallic: f32, roughness: f32) -> vec3f {
    let nl = max(dot(n, l), 0.0);
    if nl <= 0.0 {
        return vec3f(0.0);
    }
    let h = normalize(v + l);
    let nv = max(dot(n, v), 1e-4);
    let nh = max(dot(n, h), 0.0);
    let vh = max(dot(v, h), 0.0);
    let a = max(roughness * roughness, 1e-3);
    let a2 = a * a;
    let dd = nh * nh * (a2 - 1.0) + 1.0;
    let d = a2 / (PI * dd * dd);
    let k = (roughness + 1.0) * (roughness + 1.0) / 8.0;
    let g = nv / (nv * (1.0 - k) + k) * nl / (nl * (1.0 - k) + k);
    let f0 = mix(vec3f(0.04), albedo, metallic);
    let f = f0 + (1.0 - f0) * pow(1.0 - vh, 5.0);
    let specular = d * g * f / max(4.0 * nv * nl, 1e-4);
    let kd = (1.0 - f) * (1.0 - metallic);
    return (kd * albedo / PI + specular) * radiance * nl;
}

@compute @workgroup_size(8, 8)
fn lighting(@builtin(global_invocation_id) gid: vec3u) {
    let size = textureDimensions(depth);
    if gid.x >= size.x || gid.y >= size.y {
        return;
    }
    let z = textureLoad(depth, gid.xy, 0);
    if z <= 0.0 {
        textureStore(hdr, gid.xy, vec4f(view.sky.rgb, 1.0));
        return;
    }
    let ndc = vec2f(
        (f32(gid.x) + 0.5) / f32(size.x) * 2.0 - 1.0,
        1.0 - (f32(gid.y) + 0.5) / f32(size.y) * 2.0,
    );
    let h = view.world_from_clip * vec4f(ndc, z, 1.0);
    let position = h.xyz / h.w;
    let am = textureLoad(albedo_metal, gid.xy, 0);
    let nr = textureLoad(normal_rough, gid.xy, 0);
    let n = normalize(nr.xyz);
    let v = normalize(view.eye.xyz - position);
    var color = AMBIENT * am.rgb + textureLoad(emissive, gid.xy, 0).rgb;
    for (var i = 0u; i < view.counts.y; i++) {
        let light = lights[i];
        if light.position.w == 0.0 {
            color += shade(n, v, -normalize(light.position.xyz), light.color.rgb, am.rgb, am.a, nr.a);
        } else {
            let to_light = light.position.xyz - position;
            let d2 = max(dot(to_light, to_light), 1e-4);
            let range = light.color.w;
            let window = clamp(1.0 - (d2 * d2) / (range * range * range * range), 0.0, 1.0);
            let radiance = light.color.rgb * window * window / d2;
            color += shade(n, v, to_light / sqrt(d2), radiance, am.rgb, am.a, nr.a);
        }
    }
    textureStore(hdr, gid.xy, vec4f(color, 1.0));
}
"#;

const FULLSCREEN: &str = r#"
@vertex
fn fullscreen(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
    let uv = vec2f(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4f(uv * 2.0 - 1.0, 0.0, 1.0);
}
"#;

const TONEMAP: &str = r#"
@group(0) @binding(0) var<uniform> view: View;
@group(0) @binding(1) var hdr: texture_2d<f32>;
@group(0) @binding(2) var albedo_metal: texture_2d<f32>;
@group(0) @binding(3) var normal_rough: texture_2d<f32>;
@group(0) @binding(4) var vis: texture_2d<u32>;
@group(0) @binding(5) var<storage, read> visible: array<vec4u>;
@group(0) @binding(6) var<storage, read> clusters: array<Cluster>;
@group(0) @binding(7) var<storage, read> groups: array<Group>;

// Narkowicz's ACES filmic fit.
fn aces(x: vec3f) -> vec3f {
    return clamp((x * (2.51 * x + 0.03)) / (x * (2.43 * x + 0.59) + 0.14), vec3f(0.0), vec3f(1.0));
}

fn hash_color(x: u32) -> vec3f {
    var h = x * 747796405u + 2891336453u;
    h = ((h >> ((h >> 28u) + 4u)) ^ h) * 277803737u;
    h = (h >> 22u) ^ h;
    return vec3f(f32(h & 255u), f32((h >> 8u) & 255u), f32((h >> 16u) & 255u)) / 255.0;
}

// Output is linear; the sRGB target encodes it.
@fragment
fn tonemap(@builtin(position) frag: vec4f) -> @location(0) vec4f {
    let p = vec2u(frag.xy);
    let id = textureLoad(vis, p, 0).r;
    var color = aces(textureLoad(hdr, p, 0).rgb);
    if id != NO_TRIANGLE {
        switch view.counts.z {
            case 1u: { color = textureLoad(albedo_metal, p, 0).rgb; }
            case 2u: { color = textureLoad(normal_rough, p, 0).xyz * 0.5 + 0.5; }
            case 3u: { color = hash_color(visible[id >> 7u].y); }
            case 4u: { color = hash_color(groups[clusters[visible[id >> 7u].y].group].depth + 7u); }
            default: {}
        }
    }
    return vec4f(color, 1.0);
}
"#;

const PRESENT: &str = r#"
@group(0) @binding(0) var image: texture_2d<f32>;

@fragment
fn present_srgb(@builtin(position) frag: vec4f) -> @location(0) vec4f {
    return textureLoad(image, vec2u(frag.xy), 0);
}

// For targets without hardware sRGB encoding.
@fragment
fn present_linear(@builtin(position) frag: vec4f) -> @location(0) vec4f {
    let c = textureLoad(image, vec2u(frag.xy), 0);
    let lo = c.rgb * 12.92;
    let hi = 1.055 * pow(c.rgb, vec3f(1.0 / 2.4)) - 0.055;
    return vec4f(select(hi, lo, c.rgb <= vec3f(0.0031308)), c.a);
}
"#;

fn compose(parts: &[&str]) -> String {
    parts.concat()
}

pub(crate) fn instance_cull() -> String {
    compose(&[PRELUDE, CULL_COMMON, INSTANCES])
}
pub(crate) fn traverse() -> String {
    compose(&[PRELUDE, CULL_COMMON, TRAVERSE])
}
pub(crate) fn cull() -> String {
    compose(&[PRELUDE, CULL_COMMON, CULL])
}
pub(crate) fn finalize() -> String {
    compose(&[PRELUDE, FINALIZE])
}
pub(crate) fn expand() -> String {
    compose(&[PRELUDE, EXPAND])
}
pub(crate) fn hzb_from_depth() -> String {
    compose(&[HZB_FROM_DEPTH, HZB])
}
pub(crate) fn hzb_from_mip() -> String {
    compose(&[HZB_FROM_MIP, HZB])
}
pub(crate) fn raster() -> String {
    compose(&[PRELUDE, GEOMETRY, RASTER])
}
pub(crate) fn resolve() -> String {
    compose(&[PRELUDE, GEOMETRY, RESOLVE])
}
pub(crate) fn lighting() -> String {
    compose(&[PRELUDE, LIGHTING])
}
pub(crate) fn tonemap() -> String {
    compose(&[PRELUDE, FULLSCREEN, TONEMAP])
}
pub(crate) fn present() -> String {
    compose(&[FULLSCREEN, PRESENT])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn validate(name: &str, source: &str) {
        let module = naga::front::wgsl::parse_str(source)
            .unwrap_or_else(|e| panic!("{name}: {}", e.emit_to_string(source)));
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::default(),
        )
        .validate(&module)
        .unwrap_or_else(|e| panic!("{name}: {}", e.emit_to_string(source)));
    }

    #[test]
    fn every_pass_shader_is_valid_portable_wgsl() {
        for (name, source) in [
            ("instance_cull", instance_cull()),
            ("traverse", traverse()),
            ("cull", cull()),
            ("finalize", finalize()),
            ("expand", expand()),
            ("hzb_from_depth", hzb_from_depth()),
            ("hzb_from_mip", hzb_from_mip()),
            ("raster", raster()),
            ("resolve", resolve()),
            ("lighting", lighting()),
            ("tonemap", tonemap()),
            ("present", present()),
        ] {
            assert!(!source.contains("enable "), "{name} uses an extension");
            validate(name, &source);
        }
    }
}
