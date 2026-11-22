//! WGSL for every pass. Each shader is the shared prelude plus its own bindings and entry points,
//! written once in the portable form (per-pass bind groups, core WebGPU only). The bindless
//! variant is derived from it: every `@group(0)` declaration becomes a slot of a global binding
//! array, indexed through the pass's slot table, so the shader logic is the same text in both.

use std::collections::{HashMap, HashSet};

use luna_rhi::{
    BindGroupLayoutEntry, BindingKind, SampleType, SamplerKind, ShaderStages, StorageAccess,
    TextureFormat, ViewDimension,
};

/// Structs mirroring the Rust GPU structs, and helpers that only take parameters.
const PRELUDE: &str = r#"// The sky's face size in texels and how many mips its chain has: a mip is read back from the
// view's dimensions, so these turn a size into a mip index. One layer per cube face.
const SKY_FACE_SIZE: f32 = 16.0;
const SKY_MIPS: u32 = 5u;
const SKY_FACES: u32 = 6u;

const PI: f32 = 3.14159265;
const NO_TRIANGLE: u32 = 0xffffffffu;
// Visibility words above opaque clusters are reserved for dynamic draw indices.
const DYNAMIC_MESH: u32 = 0xfe000000u;
const NO_TEXTURE: u32 = 0xffffffffu;
// The blended clusters a view lists for the gather, which runs one workgroup for each: as many
// as the triangles a view blends, since a cluster holds at least one, so the list is never what
// runs out first. A view with more in sight drops the rest and counts them as dropped clusters.
const BLENDED_CLUSTERS: u32 = 262144u;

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
    // the sky's zenith colour, and how much of it the atmosphere scatters
    sky: vec4f,
    // instance slots, light count, debug view, visible cluster budget
    counts: vec4u,
    // visible triangle budget, nonzero when the HZB holds the previous frame's depth, node queue
    // capacity, mesh count
    budgets: vec4u,
    // material count, nonzero when back-face culling is on, nonzero in a view that lists no
    // blended cluster (a shadow view's, which has no room for them), nonzero when the fog's glow
    // is shadowed
    extra: vec4u,
    // the near cascade of the scene's directional shadow, seen from the sun (depth 0 nearest)
    scene_shadow_from_world: mat4x4f,
    // scene shadow strength (0 turns it off), the share of this cascade's range that fades into
    // the next one, texel in meters, extra bias in meters
    scene_shadow: vec4f,
    // the second cascade: the same four lanes
    scene_shadow_far_from_world: mat4x4f,
    scene_shadow_far: vec4f,
    // the third and fourth cascades, the same lanes again, each over a range twice as long
    scene_shadow_c2_from_world: mat4x4f,
    scene_shadow_c2: vec4f,
    scene_shadow_c3_from_world: mat4x4f,
    scene_shadow_c3: vec4f,
    // where each cascade ends, in meters from the eye: reaching 0 means the shadows are off
    scene_shadow_split: vec4f,
    // the image being written: its width and height, which the scale-up pass divides by (the frame
    // itself is drawn at `viewport.xy`, so a smaller viewport is what makes that pass necessary),
    // then how strongly the lens flares and how hard the scale-up sharpens
    output: vec4f,
    // this frame's sub-pixel jitter in NDC, then how much it moved since the last frame
    jitter: vec4f,
    // the sun: xyz the way it travels, w 1 when there is one
    sun_direction: vec4f,
    // that light's colour with its illuminance folded in, xyz, then the share of its shadow
    // distance over which its shadow fades out
    sun_colour: vec4f,
    // the sky's horizon colour, then unused
    horizon: vec4f,
    // in the view block of a shadow atlas tile, the light's range in metres, which the tile's
    // depth is a share of; 0 in every other view block
    tile_reach: f32,
    pad: u32,
    // how many probes the frame has: their buffer only grows, so what lies past this count is
    // left over from an earlier frame
    probe_count: u32,
    // the angular radius of the sun's disc in radians, 0 for none
    sun_disc: f32,
    // what a material image's gradients are multiplied by: the frame's size over the target's
    // where the temporal resolve scales the frame up, so the image is sampled at the mip a pixel
    // of the target selects, and 1 everywhere else; then unused
    texture_scale: vec4f,
    // the cloud layer: its coverage (0 none, 1 overcast), its scale, how far it has drifted along
    // x, unused
    clouds: vec4f,
    // the scene's fog: its density (0 for none), the height it is anchored at, how fast it thins
    // above that height, the most of what is behind it it may hide
    fog: vec4f,
    // the fog's own colour, then unused; with no fog, the colour a fog has by default
    fog_colour: vec4f,
    // how far from the eye the fog starts and ends (0 for no end), then unused
    fog_reach: vec4f,
}

// What the post-process effects of one view do, folded from the project defaults and the volumes
// that reach its eye.
struct PostFx {
    // bloom intensity (0 turns it off), luminance threshold, threshold knee, highlight clamp
    bloom: vec4f,
    // base mip mix, high mip mix, mip 0 width, mip count
    bloom_mips: vec4f,
    // the artist's exposure in EV, tone mapping mode (0 ACES, 1 Neutral, 2 None), how much of the
    // eye's adapted exposure the view takes (0 to 1), nonzero when the image is balanced or graded
    // at all
    tone: vec4f,
    // what the white balance multiplies the image by, and the vignette's intensity
    white: vec4f,
    // vignette shape, film grain, grain particle size as a share of the frame's height, grain speed
    artifacts: vec4f,
    // chromatic aberration (how far red and blue are read apart at the frame's edge, as a share of
    // its height), screen fade, time in seconds, the reflection sample's index (0 when reflections
    // do not sample)
    lens: vec4f,
    // shadow range, with the grade of the whole image folded in: saturation, contrast, gamma, gain
    shadows: vec4f,
    // shadow range: offset, luma where shadows end, ambient occlusion strength, its radius
    shadows_end: vec4f,
    // midtone range, folded the same way: saturation, contrast, gamma, gain
    midtones: vec4f,
    // midtone range: offset, then unused
    midtones_extra: vec4f,
    // highlight range, folded the same way: saturation, contrast, gamma, gain
    highlights: vec4f,
    // highlight range: offset, luma where highlights start, unused, unused
    highlights_start: vec4f,
    // depth of field, in meters from the eye: where the sharp region starts and where it ends, how
    // long the near transition is and how long the far one is
    dof: vec4f,
    // depth of field's widest blur radius as a share of the frame's height (0 turns it off), then
    // unused
    dof_blur: vec4f,
    // what the motion since the last frame is multiplied by to give the smear (0 turns motion blur
    // off), the longest smear as a share of the frame's height, whether the temporal history is
    // valid, how much of it to keep
    motion: vec4f,
    // reflection strength (0 turns it off), how far a ray reaches, the roughness it stops at, how
    // much of the previous frame's reflection to keep
    reflections: vec4f,
    // eye adaptation: the lowest and the highest exposure in EV it reaches, and how far towards
    // its target this frame steps while the scene got brighter and while it got darker, as speed
    // times seconds
    adaptation: vec4f,
    // how much of the grading table the tone map mixes in (0 none), then unused
    grading_lut: vec4f,
}

fn luminance(c: vec3f) -> f32 {
    return dot(c, vec3f(0.2126, 0.7152, 0.0722));
}

struct Cluster {
    vertex_offset: u32,
    triangle_offset: u32,
    // vertex count in byte 0, triangle count in byte 1, material slot in byte 2
    counts: u32,
    group: u32,
    cull_sphere: vec4f,
    self_lod_sphere: vec4f,
    self_error: f32,
    parent_error: f32,
    // normal cone, snorm8: axis xyz, cutoff
    cone: u32,
    pad: u32,
}

struct Group {
    lod_sphere: vec4f,
    parent_error: f32,
    first_cluster: u32,
    cluster_count: u32,
    depth: u32,
}

// unorm16 position and texture coordinates inside the mesh's quantization bounds
struct Vertex {
    position_xy: u32,
    position_z: u32,
    normal_oct: u32,
    uv: u32,
}

struct Mesh {
    // mesh-space sphere around every cluster
    bounds: vec4f,
    // the BVH roots, one per LOD level, are nodes[node_offset..][..level_count]
    node_offset: u32,
    level_count: u32,
    pad: vec2u,
    // a quantized position is position_min + position_extent * q / 65535
    position_min: vec4f,
    position_extent: vec4f,
    // texture coordinates: min in xy, extent in zw
    uv: vec4f,
}

struct Instance {
    world_from_local: mat4x4f,
    normal_from_local: mat4x4f,
    prev_world_from_local: mat4x4f,
    material: u32,
    max_scale: f32,
    // index into the meshes; free slots hold an index past the last mesh
    mesh: u32,
    // TAKES_NO_DECAL when no decal paints the instance
    flags: u32,
    highlight: vec4f,
}

const TAKES_NO_DECAL: u32 = 1u;

struct Material {
    base_color: vec4f,
    emissive: vec3f,
    metallic: f32,
    roughness: f32,
    // material texture indices, NO_TEXTURE when absent
    base_color_tex: u32,
    normal_tex: u32,
    metal_rough_tex: u32,
    // the shading (0 lit, 1 unlit, 2 transmitting) in bits 0-1, the blend (0 opaque, 1 cutout,
    // 2 blend, 3 add) in bits 2-3, a cutout's cutoff in 255ths in the second byte. The fields from
    // here on are scalars rather than one `vec3u`: a vector aligns to 16, which would push the
    // struct's 64 bytes to 80.
    modes: u32,
    // the index of refraction minus one: how far the surface bends the opaque scene behind it, in
    // fractions of the frame
    distortion: f32,
    // light baked into an image at the surface's own texture coordinates, NO_TEXTURE when absent
    lightmap_tex: u32,
    // an image multiplied into the emission, NO_TEXTURE when absent
    emissive_tex: u32,
}

// How light reaches the surface: 0 lit, 1 unlit, 2 transmitting.
fn shading_mode(m: Material) -> u32 {
    return m.modes & 3u;
}

// Whether this material is a cutout: the raster pass keeps or drops each fragment by its cutoff
// and nothing of it is blended.
fn cutout(m: Material) -> bool {
    return ((m.modes >> 2u) & 3u) == 1u;
}

// Whether the forward pass draws this material: it blends or adds.
fn blended(m: Material) -> bool {
    return ((m.modes >> 2u) & 3u) >= 2u;
}

struct Light {
    // directional: xyz direction the light travels, w = 0; point: xyz position, w = 1; spot: xyz
    // position, w = 2
    position: vec4f,
    // rgb radiance scale, w = range (point and spot lights)
    color: vec4f,
    // a spot's xyz direction and the cosine of its outer angle in w; a directional light's shadow
    // range, which only the CPU reads; zero for a point light
    cone: vec4f,
    // the shadow the light casts: x its strength (0 casts none), y extra bias in meters; then z,
    // the cosine of a spot's inner angle
    shadow: vec4f,
}

// How much of a spot's cone reaches a point: whole inside the inner angle, nothing outside the
// outer one, and falling off between the two, so an inner angle of nothing falls off across the
// whole cone and one that meets the outer angle cuts.
fn spot_cone(light: Light, to_light: vec3f) -> f32 {
    if light.position.w < 1.5 {
        return 1.0;
    }
    let outer = light.cone.w;
    let inner = max(light.shadow.z, outer + 1e-4);
    // The cone points the way the light travels, so the direction towards the light is reversed.
    let cos_angle = dot(normalize(-to_light), light.cone.xyz);
    return smoothstep(outer, inner, cos_angle);
}

// A point or spot light as a point in the world sees it.
struct Arriving {
    // the unit direction from the point towards the light
    towards: vec3f,
    // what arrives there, before the surface's own response; zero where the light does not reach
    radiance: vec3f,
}

// The one rule every pass shades a point or spot light by: its intensity over the square of the
// distance, inside a window that takes it to nothing at its range, times a spot's cone.
fn local_light(light: Light, position: vec3f) -> Arriving {
    let to_light = light.position.xyz - position;
    let d2 = max(dot(to_light, to_light), 1e-4);
    let range = light.color.w;
    let window = clamp(1.0 - (d2 * d2) / (range * range * range * range), 0.0, 1.0);
    let radiance = light.color.rgb * window * window / d2 * spot_cone(light, to_light);
    return Arriving(to_light / sqrt(d2), radiance);
}

struct CounterValues {
    // visible cluster slots taken, reserved triangles, kept opaque triangles, dropped clusters
    // and triangles, clusters culled by occlusion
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
    // clusters whose normal cone faces away from the eye
    backfacing: u32,
    // transparent triangles their depth slice had no room for, written by the slice sort
    dropped_transparent: u32,
    // blended clusters listed for the gather, kept cutout triangles, and those of pass 1,
    // written after it
    blended: u32,
    cutouts: u32,
    first_cutouts: u32,
    pad: array<u32, 6>,
}

fn triangle_count(c: Cluster) -> u32 {
    return (c.counts >> 8u) & 0xffu;
}

fn material_slot(c: Cluster) -> u32 {
    return (c.counts >> 16u) & 0xffu;
}

fn vertex_position(v: Vertex, m: Mesh) -> vec3f {
    let q = vec3f(unpack2x16unorm(v.position_xy), unpack2x16unorm(v.position_z).x);
    return m.position_min.xyz + m.position_extent.xyz * q;
}

fn vertex_uv(v: Vertex, m: Mesh) -> vec2f {
    return m.uv.xy + m.uv.zw * unpack2x16unorm(v.uv);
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

fn workgroup_index(wg: vec3u, grid_size: vec3u) -> u32 {
    return wg.x + wg.y * grid_size.x;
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
    backfacing: atomic<u32>,
    dropped_transparent: u32,
    blended: atomic<u32>,
    cutouts: atomic<u32>,
    first_cutouts: u32,
    pad: array<u32, 6>,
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
// (instance, cluster, first triangle slot, triangle count): the clusters the visibility pass
// draws from slot 0, and after the budget of those the blended ones, which the gather reads
@group(0) @binding(5) var<storage, read_write> visible: array<vec4u>;
@group(0) @binding(6) var<storage, read_write> counters: Counters;
// R32Float depth pyramid: texel (x, y) of mip m holds the farthest (smallest reverse-Z) depth of
// the pixels [x, x + 1] * 2^(m + 1) by [y, y + 1] * 2^(m + 1)
@group(0) @binding(7) var hzb: texture_2d<f32>;
// What tells which path a cluster's surface takes.
@group(0) @binding(8) var<storage, read> materials: array<Material>;

// Whether the cluster is in the LOD cut and its cull sphere touches the frustum.
fn in_cut_and_frustum(inst: Instance, c: Cluster) -> bool {
    return !imperceptible(view, inst, groups[c.group].lod_sphere, c.parent_error)
        && imperceptible(view, inst, c.self_lod_sphere, c.self_error)
        && !outside_frustum(inst, c.cull_sphere);
}

// Whether every triangle of the cluster faces away from the eye, by its normal cone. Tested in
// mesh space, which keeps facing under any instance transform, mirrors and non-uniform scale too.
fn faces_away(inst: Instance, c: Cluster) -> bool {
    if view.extra.y == 0u {
        return false;
    }
    // normal_from_local is the transposed inverse of world_from_local.
    let eye = (transpose(inst.normal_from_local) * vec4f(view.eye.xyz, 1.0)).xyz;
    let cone = unpack4x8snorm(c.cone);
    let d = c.cull_sphere.xyz - eye;
    return dot(d, cone.xyz) >= cone.w * length(d) + c.cull_sphere.w;
}

// Sends a cluster that passed every test down the path its instance's material takes. A blended
// one joins the list the gather reads and reserves no triangle, so it reaches neither the
// visibility buffer nor a shadow map. Any other takes a slot and a range of the triangle list:
// an opaque one from the front of the list, drawn by the stage that only writes the id, a cutout
// from its end, drawn by the stage that samples the material's image and drops fragments.
fn draw(item: vec2u, c: Cluster, material: Material) {
    let n = triangle_count(c);
    if blended(material) {
        if view.extra.z != 0u {
            return;
        }
        let listed = atomicAdd(&counters.blended, 1u);
        if listed >= BLENDED_CLUSTERS {
            atomicAdd(&counters.dropped_clusters, 1u);
            atomicAdd(&counters.dropped_triangles, n);
            return;
        }
        visible[view.counts.w + listed] = vec4u(item, 0u, n);
        return;
    }
    let slot = atomicAdd(&counters.clusters, 1u);
    if slot >= view.counts.w {
        atomicAdd(&counters.dropped_clusters, 1u);
        atomicAdd(&counters.dropped_triangles, n);
        return;
    }
    // The two ranges share the budget. A reservation past it fails and so does every later one,
    // so what was reserved before fits, and each range is contiguous from its own end.
    var first = 0u;
    var kept = n;
    if atomicAdd(&counters.reserved, n) + n > view.budgets.x {
        atomicAdd(&counters.dropped_triangles, n);
        kept = 0u;
    } else if cutout(material) {
        first = view.budgets.x - n - atomicAdd(&counters.cutouts, n);
    } else {
        first = atomicAdd(&counters.triangles, n);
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
    if faces_away(inst, c) {
        atomicAdd(&counters.backfacing, 1u);
        return;
    }
    if view.budgets.y != 0u && hidden_before(inst, c.cull_sphere) {
        work[atomicAdd(&counters.work, 1u)] = item;
        return;
    }
    draw(item, c, materials[inst.material]);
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
    if faces_away(inst, c) {
        atomicAdd(&counters.backfacing, 1u);
        return;
    }
    if hidden_now(inst, c.cull_sphere) {
        atomicAdd(&counters.occluded, 1u);
        return;
    }
    draw(item, c, materials[inst.material]);
}
"#;

// Single-thread passes that turn counters into the ranges and indirect arguments of the next pass.
const FINALIZE: &str = r#"
@group(0) @binding(0) var<uniform> view: View;
@group(0) @binding(1) var<storage, read_write> counters: CounterValues;
// u32 offsets: 0 pass 1 draw (vertex count, instance count, first vertex, first instance),
// 4 pass 1 expand, 8 cluster cull, 12 pass 2 expand, 20 traversal and 24 pass 2 instance cull
// dispatches (x, y, z, unused), 16 pass 2 draw, 28 and 29 the draw record counts of passes 1
// and 2 (for draws with a GPU count), 32 a dispatch over the blended clusters of both passes,
// 36 and 40 the cutout draws of passes 1 and 2, 30 and 31 their record counts
@group(0) @binding(2) var<storage, read_write> args: array<u32, 44>;

// The draw record at `base`, counted at `count` when it draws anything.
fn draw_args(base: u32, count: u32, first_triangle: u32, triangles: u32) {
    args[base] = 3u * triangles;
    args[base + 1u] = 1u;
    args[base + 2u] = 3u * first_triangle;
    args[base + 3u] = 0u;
    args[count] = select(0u, 1u, triangles > 0u);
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

// The gather's dispatch: a workgroup for each blended cluster listed so far.
fn gather_args() {
    dispatch_args(32u, min(counters.blended, BLENDED_CLUSTERS));
}

// Cutouts fill the triangle list from its end down, so a pass's cutouts start where the list of
// them now ends.
fn cutout_args(base: u32, count: u32, triangles: u32) {
    draw_args(base, count, view.budgets.x - counters.cutouts, triangles);
}

@compute @workgroup_size(1)
fn finalize_first() {
    let n = min(counters.clusters, view.counts.w);
    counters.first_clusters = n;
    counters.first_triangles = counters.triangles;
    counters.first_cutouts = counters.cutouts;
    draw_args(0u, 28u, 0u, counters.triangles);
    cutout_args(36u, 30u, counters.cutouts);
    dispatch_args(4u, n);
    gather_args();
}

@compute @workgroup_size(1)
fn finalize_second() {
    let n = min(counters.clusters, view.counts.w);
    dispatch_args(12u, n - counters.first_clusters);
    gather_args();
    draw_args(16u, 29u, counters.first_triangles, counters.triangles - counters.first_triangles);
    cutout_args(40u, 31u, counters.cutouts - counters.first_cutouts);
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

/// How the transparent triangles are laid out, for the passes that gather and order them.
const TRANSPARENT_SLICES: &str = r#"
// The transparent triangles, put in order so the forward pass can blend them back to front: the
// gather lists them, they are counted by slice of depth, each slice is given the room it counted,
// they are moved there, and each slice is put in order.
//
// Triangles a view blends: one budget, shared by every depth. What is past it is counted.
const TRANSPARENT_TOTAL: u32 = 262144u;
// Slices of depth, evenly spaced in the logarithm of distance from the near plane to the farthest
// triangle gathered. A triangle's key is its place in that range in 24 bits, and its slice the
// top 16 of them, so slice 0 is the nearest.
const TRANSPARENT_BUCKETS: u32 = 65536u;
// Comparisons the ordering of the slices may make in a frame: a slice of n triangles makes n
// squared. One slice alone may hold 16 384.
const TRANSPARENT_SORT_BUDGET: u32 = 268435456u;

// The list: a header, then four regions of TRANSPARENT_TOTAL words. The header holds how many
// triangles the gather met, the bits of the smallest depth among them inverted (so that zero is
// none and an atomic maximum finds it), and how many blended clusters the cull listed.
const LIST_GATHERED: u32 = 0u;
const LIST_FARTHEST: u32 = 1u;
const LIST_BLENDED: u32 = 2u;
// The entries as gathered, which the ordering replaces from the region's end down with the
// entries in the order they are drawn; each entry's depth, which the count replaces with its key;
// the entries moved to their slices; and their keys.
const LIST_ENTRIES: u32 = 16u;
const LIST_KEYS: u32 = LIST_ENTRIES + TRANSPARENT_TOTAL;
const LIST_PLACED: u32 = LIST_ENTRIES + 2u * TRANSPARENT_TOTAL;
const LIST_PLACED_KEYS: u32 = LIST_ENTRIES + 3u * TRANSPARENT_TOTAL;

// The slices: the forward pass's draw (vertex count, instance count, first vertex, first
// instance); two words for each of the 128 threads that give the slices their room, which are
// how many triangles its slices counted together and what ordering them costs; then three words
// a slice: how many triangles it counted, which becomes where the next one moved into it goes,
// where its room starts, and how many it keeps.
const SLICE_SUMS: u32 = 4u;
const SLICE_COUNTS: u32 = 260u;
const SLICE_BEGINS: u32 = SLICE_COUNTS + TRANSPARENT_BUCKETS;
const SLICE_KEPT: u32 = SLICE_COUNTS + 2u * TRANSPARENT_BUCKETS;

// The key of a surface at reverse-Z depth `depth` in a list whose header holds `farthest`. Depth
// is `near / distance`, so its logarithm over the farthest triangle's is how far along the range
// the surface is, in the logarithm of distance: 0 at the near plane, 1 at the farthest.
fn transparent_key(depth: f32, farthest: u32) -> u32 {
    let span = log(bitcast<f32>(~farthest));
    var along = 0.0;
    if span < 0.0 {
        along = clamp(log(depth) / span, 0.0, 1.0);
    }
    return min(u32(along * 16777216.0), 16777215u);
}
"#;

/// The triangles of the blended clusters the cull listed, each with its depth: the gathering half
/// of the forward pass.
const TRANSPARENT: &str = r#"
@group(0) @binding(0) var<uniform> view: View;
@group(0) @binding(1) var<storage, read> visible: array<vec4u>;
@group(0) @binding(2) var<storage, read> clusters: array<Cluster>;
@group(0) @binding(3) var<storage, read> vertices: array<Vertex>;
@group(0) @binding(4) var<storage, read> triangles: array<u32>;
@group(0) @binding(5) var<storage, read> instances: array<Instance>;
@group(0) @binding(6) var<storage, read> meshes: array<Mesh>;
// The list of transparent triangles. Atomic here because the gather counts in its header.
@group(0) @binding(7) var<storage, read_write> transparent: array<atomic<u32>>;
// Two dispatches: of the passes that walk the gathered list, 128 entries a workgroup, and of the
// two that give the slices their room, one workgroup once anything is gathered. A buffer of its
// own: a pass cannot bind the buffer its dispatch is read from, and those passes read the list.
@group(0) @binding(8) var<storage, read_write> transparent_args: array<atomic<u32>>;

// One workgroup per blended cluster, one thread per triangle of the cluster. The dispatch is a
// grid at least as long as the list the cull left after the slots of what the visibility pass
// draws.
@compute @workgroup_size(128)
fn transparent_gather(
    @builtin(workgroup_id) wg: vec3u,
    @builtin(num_workgroups) groups_count: vec3u,
    @builtin(local_invocation_index) lane: u32,
) {
    let listed = workgroup_index(wg, groups_count);
    if listed >= min(atomicLoad(&transparent[LIST_BLENDED]), BLENDED_CLUSTERS) {
        return;
    }
    let slot = view.counts.w + listed;
    let v = visible[slot];
    if lane >= v.w {
        return;
    }
    let inst = instances[v.x];
    let c = clusters[v.y];
    let mesh = meshes[inst.mesh];
    // The triangle's own middle, at the eye's depth: a cluster's would give every triangle of it
    // one depth, and a surface inside another, or a piece that spans a range of depth, would then
    // blend in the order of those middles instead of the order the eye meets the surfaces in.
    let middle = (vertex_position(corner(c, lane, 0u), mesh)
        + vertex_position(corner(c, lane, 1u), mesh)
        + vertex_position(corner(c, lane, 2u), mesh)) / 3.0;
    let clip = view.clip_from_world * (inst.world_from_local * vec4f(middle, 1.0));
    // Reverse-Z makes depth `near / distance`: 1 at the near plane, and never zero here, so its
    // logarithm is finite. A positive number's bits order as the number does.
    let depth = bitcast<u32>(clamp(clip.z / max(clip.w, 1e-6), 1e-30, 1.0));
    // The farthest counts whether or not the triangle is kept, so it is the same every run.
    atomicMax(&transparent[LIST_FARTHEST], ~depth);
    let at = atomicAdd(&transparent[LIST_GATHERED], 1u);
    if at >= TRANSPARENT_TOTAL {
        return;
    }
    atomicStore(&transparent[LIST_ENTRIES + at], (slot << 7u) | lane);
    atomicStore(&transparent[LIST_KEYS + at], depth);
    atomicMax(&transparent_args[0], at / 128u + 1u);
    // What does not depend on the count is written by the one thread that was first.
    if at == 0u {
        atomicStore(&transparent_args[1], 1u);
        atomicStore(&transparent_args[2], 1u);
        atomicStore(&transparent_args[4], 1u);
        atomicStore(&transparent_args[5], 1u);
        atomicStore(&transparent_args[6], 1u);
    }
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
@group(0) @binding(7) var<storage, read> meshes: array<Mesh>;
@group(0) @binding(8) var<storage, read> materials: array<Material>;

struct RasterOut {
    @builtin(position) position: vec4f,
    @location(0) @interpolate(flat) id: u32,
}

struct CutoutOut {
    @builtin(position) position: vec4f,
    @location(0) @interpolate(flat) id: u32,
    // The surface's own coordinates, so a cutout can read the alpha its image carries.
    @location(1) uv: vec2f,
}

// The corner of a visible triangle that a vertex index names.
struct Pulled {
    position: vec4f,
    id: u32,
    corner: Vertex,
    mesh: u32,
}

fn pull(index: u32) -> Pulled {
    let id = visible_triangles[index / 3u];
    let v = visible[id >> 7u];
    let inst = instances[v.x];
    // A mirroring transform reverses the winding; swapping two corners keeps front faces
    // counter-clockwise for back-face culling.
    let m = inst.world_from_local;
    var k = index % 3u;
    if determinant(mat3x3f(m[0].xyz, m[1].xyz, m[2].xyz)) < 0.0 && k != 0u {
        k = 3u - k;
    }
    let vert = corner(clusters[v.y], id & 127u, k);
    let p = vertex_position(vert, meshes[inst.mesh]);
    return Pulled(view.clip_from_world * (m * vec4f(p, 1.0)), id, vert, inst.mesh);
}

// The opaque range of the triangle list: the cull put no blended cluster and no cutout in it, so
// the fragment stage writes the id and nothing else, and the depth test runs before it.
@vertex
fn raster_vs(@builtin(vertex_index) index: u32) -> RasterOut {
    let p = pull(index);
    return RasterOut(p.position, p.id);
}

@fragment
fn raster_fs(in: RasterOut) -> @location(0) u32 {
    return in.id;
}

// The cutout range, which the cull filled with the clusters of materials that carry a cutoff.
@vertex
fn cutout_vs(@builtin(vertex_index) index: u32) -> CutoutOut {
    let p = pull(index);
    return CutoutOut(p.position, p.id, vertex_uv(p.corner, meshes[p.mesh]));
}

// A cutout drops the fragments its image makes transparent and keeps the rest, so the surface
// stays in this pass and takes its shadows, its occlusion and its reflections. Doing this by
// blending in the forward pass instead would show the back of a leaf through the front.
@fragment
fn cutout_fs(in: CutoutOut) -> @location(0) u32 {
    if cut_away(in.id, in.uv) {
        discard;
    }
    return in.id;
}

"#;

// Whether a cutout's fragment at `uv` of visible triangle `id` falls under its material's cutoff:
// the material's own alpha, times its image's where it has one. The raster pass and the shadow
// passes drop the same fragments, so a cutout casts the shadow of what is drawn of it.
const CUTOUT: &str = r#"
fn cut_away(id: u32, uv: vec2f) -> bool {
    let v = visible[id >> 7u];
    let material = materials[instances[v.x].material];
    var a = material.base_color.a;
    // Taken before the branch: a derivative needs every pixel of the quad on the same path.
    let ddx = dpdx(uv);
    let ddy = dpdy(uv);
    if material.base_color_tex != NO_TEXTURE {
        a *= sample_material(material.base_color_tex, uv, ddx, ddy).a;
    }
    return a < f32((material.modes >> 8u) & 0xffu) / 255.0;
}
"#;

const SHADOW: &str = r#"
@group(0) @binding(0) var<uniform> view: View;
@group(0) @binding(1) var<storage, read> visible_triangles: array<u32>;
@group(0) @binding(2) var<storage, read> visible: array<vec4u>;
@group(0) @binding(3) var<storage, read> clusters: array<Cluster>;
@group(0) @binding(4) var<storage, read> vertices: array<Vertex>;
@group(0) @binding(5) var<storage, read> triangles: array<u32>;
@group(0) @binding(6) var<storage, read> instances: array<Instance>;
@group(0) @binding(7) var<storage, read> meshes: array<Mesh>;
@group(0) @binding(8) var<storage, read> materials: array<Material>;

// The triangles the raster pass draws, both its ranges, seen from a light: depth only, no colour.
// A blended cluster reserved no triangle, so a see-through surface casts no shadow. The opaque
// range is drawn with no fragment stage; the cutout range with one that drops what the raster pass
// drops, so a cutout casts the shadow of what is left of it. The cascades differ only in which of
// the frame's transforms they project with, so each has its own entry point rather than the pass
// changing the uniform between draws; an atlas tile binds a view block of its own.

// The corner of a visible triangle that a vertex index names.
struct ShadowCorner {
    id: u32,
    corner: Vertex,
    world_from_local: mat4x4f,
    mesh: u32,
}

fn shadow_corner(index: u32) -> ShadowCorner {
    let id = visible_triangles[index / 3u];
    let v = visible[id >> 7u];
    let inst = instances[v.x];
    let m = inst.world_from_local;
    // A mirroring transform reverses the winding; swapping two corners keeps front faces
    // counter-clockwise for the front-face cull.
    var k = index % 3u;
    if determinant(mat3x3f(m[0].xyz, m[1].xyz, m[2].xyz)) < 0.0 && k != 0u {
        k = 3u - k;
    }
    return ShadowCorner(id, corner(clusters[v.y], id & 127u, k), m, inst.mesh);
}

fn shadow_world(c: ShadowCorner) -> vec3f {
    let p = vertex_position(c.corner, meshes[c.mesh]);
    return (c.world_from_local * vec4f(p, 1.0)).xyz;
}

fn cascade_position(c: ShadowCorner, from_world: mat4x4f) -> vec4f {
    return cascade_clip(shadow_world(c), from_world);
}

fn tile_position(c: ShadowCorner) -> vec4f {
    return tile_clip(shadow_world(c));
}

@vertex
fn shadow_vs(@builtin(vertex_index) index: u32) -> @builtin(position) vec4f {
    return cascade_position(shadow_corner(index), view.scene_shadow_from_world);
}

@vertex
fn shadow_far_vs(@builtin(vertex_index) index: u32) -> @builtin(position) vec4f {
    return cascade_position(shadow_corner(index), view.scene_shadow_far_from_world);
}

@vertex
fn shadow_c2_vs(@builtin(vertex_index) index: u32) -> @builtin(position) vec4f {
    return cascade_position(shadow_corner(index), view.scene_shadow_c2_from_world);
}

@vertex
fn shadow_c3_vs(@builtin(vertex_index) index: u32) -> @builtin(position) vec4f {
    return cascade_position(shadow_corner(index), view.scene_shadow_c3_from_world);
}

@vertex
fn shadow_tile_vs(@builtin(vertex_index) index: u32) -> @builtin(position) vec4f {
    return tile_position(shadow_corner(index));
}

// Empties a tile before it is drawn again: a triangle over the whole viewport, at the far end,
// written whatever the tile held.
@vertex
fn shadow_tile_clear_vs(@builtin(vertex_index) index: u32) -> @builtin(position) vec4f {
    let corner = vec2f(f32((index << 1u) & 2u), f32(index & 2u));
    return vec4f(corner * 2.0 - 1.0, 1.0, 1.0);
}

// The cutout range: the same positions, with what its fragment stage reads the image by.
struct ShadowCutoutOut {
    @builtin(position) position: vec4f,
    @location(0) @interpolate(flat) id: u32,
    @location(1) uv: vec2f,
}

fn shadow_cutout(c: ShadowCorner, position: vec4f) -> ShadowCutoutOut {
    return ShadowCutoutOut(position, c.id, vertex_uv(c.corner, meshes[c.mesh]));
}

@vertex
fn shadow_cutout_vs(@builtin(vertex_index) index: u32) -> ShadowCutoutOut {
    let c = shadow_corner(index);
    return shadow_cutout(c, cascade_position(c, view.scene_shadow_from_world));
}

@vertex
fn shadow_cutout_far_vs(@builtin(vertex_index) index: u32) -> ShadowCutoutOut {
    let c = shadow_corner(index);
    return shadow_cutout(c, cascade_position(c, view.scene_shadow_far_from_world));
}

@vertex
fn shadow_cutout_c2_vs(@builtin(vertex_index) index: u32) -> ShadowCutoutOut {
    let c = shadow_corner(index);
    return shadow_cutout(c, cascade_position(c, view.scene_shadow_c2_from_world));
}

@vertex
fn shadow_cutout_c3_vs(@builtin(vertex_index) index: u32) -> ShadowCutoutOut {
    let c = shadow_corner(index);
    return shadow_cutout(c, cascade_position(c, view.scene_shadow_c3_from_world));
}

@vertex
fn shadow_cutout_tile_vs(@builtin(vertex_index) index: u32) -> ShadowCutoutOut {
    let c = shadow_corner(index);
    return shadow_cutout(c, tile_position(c));
}

@fragment
fn shadow_cutout_fs(in: ShadowCutoutOut) {
    if cut_away(in.id, in.uv) {
        discard;
    }
}
"#;

/// Where a shadow caster lands in a cascade or in a tile of the atlas. Every pass that draws into
/// the shadow maps has it; the pass binds the block of the view it draws for as `view`.
const SHADOW_CLIP: &str = r#"
// A cascade's box starts at the part of the view it is fitted to, but what shadows that part may
// stand anywhere between it and the sun. Such a caster is flattened onto the front of the box
// instead of being clipped away: it is nearer than every receiver in the box either way.
// shortcut: flattened per vertex, so a triangle reaching from in front of the box deep into it
// reads nearer than it is between its corners; clamp depth per fragment if meshes get that large.
fn cascade_clip(world: vec3f, from_world: mat4x4f) -> vec4f {
    let clip = from_world * vec4f(world, 1.0);
    return vec4f(clip.xy, max(clip.z, 0.0), clip.w);
}

// A tile of the shadow atlas is drawn with the view block of its own light bound, whose
// projection is the light's.
fn tile_clip(world: vec3f) -> vec4f {
    let clip = view.clip_from_world * vec4f(world, 1.0);
    // A perspective divide makes depth non-linear, so a tile stores the distance from the light
    // itself: the lookup then compares one linear number, and the nearer surface still wins the
    // `Less` test.
    let reach = max(view.tile_reach, 0.001);
    let linear = clamp(clip.w / reach, 0.0, 1.0);
    return vec4f(clip.x, clip.y, linear * clip.w, clip.w);
}
"#;

/// The depth-only entry points of a caster outside the cluster lists, `{name}_shadow_vs` for the
/// first cascade, `_far`, `_c2` and `_c3` for the others and `_tile` for a tile of the atlas: each
/// projects the point `{name}_shadow_world(vertex, instance, light)` gives, where `light` is the way
/// to the sun (w 0) for a cascade and the light's place (w 1) for a tile, which a caster that turns
/// to face its light faces.
pub(crate) fn caster_entries(name: &str) -> String {
    let cascades = [
        ("", "scene_shadow_from_world"),
        ("_far", "scene_shadow_far_from_world"),
        ("_c2", "scene_shadow_c2_from_world"),
        ("_c3", "scene_shadow_c3_from_world"),
    ];
    let mut out = String::new();
    for (suffix, matrix) in cascades {
        out += &format!(
            "
@vertex
fn {name}_shadow{suffix}_vs(@builtin(vertex_index) index: u32, @builtin(instance_index) instance: u32) -> @builtin(position) vec4f {{
    let world = {name}_shadow_world(index, instance, vec4f(-view.sun_direction.xyz, 0.0));
    return cascade_clip(world, view.{matrix});
}}
"
        );
    }
    out + &format!(
        "
@vertex
fn {name}_shadow_tile_vs(@builtin(vertex_index) index: u32, @builtin(instance_index) instance: u32) -> @builtin(position) vec4f {{
    return tile_clip({name}_shadow_world(index, instance, vec4f(view.eye.xyz, 1.0)));
}}
"
    )
}

/// The entry points `caster_entries` makes, by the map they draw into: the four cascades, then a
/// tile of the atlas.
pub(crate) const CASTER_ENTRIES: [&str; 5] = [
    "shadow_vs",
    "shadow_far_vs",
    "shadow_c2_vs",
    "shadow_c3_vs",
    "shadow_tile_vs",
];

const VELOCITY: &str = r#"
@group(0) @binding(0) var<uniform> view: View;
@group(0) @binding(1) var vis: texture_2d<u32>;
@group(0) @binding(2) var scene_depth: texture_depth_2d;
@group(0) @binding(3) var<storage, read> visible: array<vec4u>;
@group(0) @binding(4) var<storage, read> instances: array<Instance>;
@group(0) @binding(5) var velocity_out: texture_storage_2d<rg32float, write>;

// Where this pixel's surface was in the previous frame, in NDC: what a temporal consumer reprojects
// with. Surfaces that did not move read zero, and so does the sky under a camera that does not turn.
@compute @workgroup_size(8, 8)
fn velocity(@builtin(global_invocation_id) gid: vec3u) {
    let size = textureDimensions(scene_depth);
    if gid.x >= size.x || gid.y >= size.y {
        return;
    }
    var v = vec2f(0.0);
    let z = textureLoad(scene_depth, gid.xy, 0);
    let id = textureLoad(vis, gid.xy, 0).x;
    let ndc = vec2f(
        (f32(gid.x) + 0.5) / f32(size.x) * 2.0 - 1.0,
        1.0 - (f32(gid.y) + 0.5) / f32(size.y) * 2.0,
    );
    // The sky is the point at infinity along the pixel's ray: a direction, with a w of 0, which
    // a camera's turning moves across the frame and its travel does not.
    let far = view.world_from_clip * vec4f(ndc, 0.5, 1.0);
    var world = vec4f(far.xyz / far.w - view.eye.xyz, 0.0);
    // Where the point was a frame ago. A dynamic mesh's id names no instance: the camera's motion
    // is written for it here, and the pass after this one writes its own over it.
    var before = world;
    if z > 0.0 {
        let h = view.world_from_clip * vec4f(ndc, z, 1.0);
        world = vec4f(h.xyz / h.w, 1.0);
        before = world;
        if id < DYNAMIC_MESH {
            // Through local space, so a moved transform and an animated mesh both come out right.
            // The instance already carries `inverse(world)` transposed for the normals: turn it
            // back rather than inverting a matrix per pixel.
            let inst = instances[visible[id >> 7u].x];
            let local = transpose(inst.normal_from_local) * world;
            before = inst.prev_world_from_local * local;
        }
    }
    let prev = view.prev_clip_from_world * before;
    let now = view.clip_from_world * world;
    if prev.w > 0.0 && now.w > 0.0 {
        // The projection is jittered per frame for temporal anti-aliasing; the motion a consumer
        // reprojects with is the one without that jitter, and it is exactly a difference.
        v = now.xy / now.w - prev.xy / prev.w - view.jitter.zw;
    }
    textureStore(velocity_out, gid.xy, vec4f(v, 0.0, 1.0));
}
"#;

/// The forward pass's vertex stage for the clusters' triangles: bindings 1 to 8.
const FORWARD_CLUSTERS: &str = r#"
@group(0) @binding(1) var<storage, read> transparent: array<u32>;
@group(0) @binding(2) var<storage, read> visible: array<vec4u>;
@group(0) @binding(3) var<storage, read> clusters: array<Cluster>;
@group(0) @binding(4) var<storage, read> vertices: array<Vertex>;
@group(0) @binding(5) var<storage, read> triangles: array<u32>;
@group(0) @binding(6) var<storage, read> instances: array<Instance>;
@group(0) @binding(7) var<storage, read> meshes: array<Mesh>;
@group(0) @binding(8) var<storage, read> materials: array<Material>;

@vertex
fn forward_vs(@builtin(vertex_index) index: u32) -> ForwardOut {
    let id = transparent[index / 3u];
    let v = visible[id >> 7u];
    let inst = instances[v.x];
    let material = materials[inst.material];
    let m = inst.world_from_local;
    var k = index % 3u;
    if determinant(mat3x3f(m[0].xyz, m[1].xyz, m[2].xyz)) < 0.0 && k != 0u {
        k = 3u - k;
    }
    let vert = corner(clusters[v.y], id & 127u, k);
    let world = m * vec4f(vertex_position(vert, meshes[inst.mesh]), 1.0);
    return ForwardOut(
        view.clip_from_world * world,
        material.base_color,
        material.emissive,
        vec2f(material.metallic, material.roughness),
        world.xyz,
        material.modes & 0xfu,
        material.distortion,
        vertex_uv(vert, meshes[inst.mesh]),
        material.base_color_tex,
        vec3u(
            material.metal_rough_tex,
            material.emissive_tex,
            material.normal_tex,
        ),
        (inst.normal_from_local * vec4f(unpack_normal(vert.normal_oct), 0.0)).xyz,
    );
}
"#;

/// The forward pass's vertex stage for the see-through dynamic meshes, in place of the clusters'
/// one: the same fragment stage shades both.
const FORWARD_DYNAMIC: &str = r#"
// Six per vertex: world position xyz, then normal xyz.
@group(0) @binding(1) var<storage, read> dynamic_vertices: array<f32>;
// Three per triangle, into the vertices of every dynamic mesh.
@group(0) @binding(2) var<storage, read> dynamic_indices: array<u32>;
// Two per draw, its material first.
@group(0) @binding(3) var<storage, read> dynamic_draws: array<u32>;
@group(0) @binding(4) var<storage, read> materials: array<Material>;

// The draw's first instance is its place in `dynamic_draws`. A dynamic mesh has no texture
// coordinates, so its material's images are not sampled.
@vertex
fn forward_dynamic_vs(
    @builtin(vertex_index) index: u32,
    @builtin(instance_index) draw: u32,
) -> ForwardOut {
    let v = 6u * dynamic_indices[index];
    let p = vec3f(dynamic_vertices[v], dynamic_vertices[v + 1u], dynamic_vertices[v + 2u]);
    let n = vec3f(dynamic_vertices[v + 3u], dynamic_vertices[v + 4u], dynamic_vertices[v + 5u]);
    var row = dynamic_draws[6u * draw];
    if row >= view.extra.x {
        row = 0u;
    }
    let material = materials[row];
    return ForwardOut(
        view.clip_from_world * vec4f(p, 1.0),
        material.base_color,
        material.emissive,
        vec2f(material.metallic, material.roughness),
        p,
        (material.modes & 0xfu) | TURNS_TO_THE_EYE,
        material.distortion,
        vec2f(0.0),
        NO_TEXTURE,
        vec3u(NO_TEXTURE),
        n,
    );
}
"#;

const FORWARD: &str = r#"
@group(0) @binding(0) var<uniform> view: View;
// The vertex stage's bindings, 1 to 8, are in the part that draws the clusters or the one that
// draws the dynamic meshes; the fragment stage has its own, and the two stages of a pipeline may
// declare different bindings.
// The light list and the post-process block sit after the four maps the shadowed part declares,
// and the shadow atlas and the probes are the pass's last two bindings.
@group(0) @binding(13) var<storage, read> lights: array<Light>;
@group(0) @binding(14) var<uniform> post: PostFx;
// The scene as it was before this pass drew: what a distorting surface bends.
@group(0) @binding(15) var behind: texture_2d<f32>;
// The prefiltered sky, after the light grid's two; the material images' two follow it.
@group(0) @binding(18) var sky_cube: texture_2d_array<f32>;

// The forward pass: the triangles of the clusters the cull listed as blended and the dynamic
// meshes whose material blends, which no other pass draws. The vertex stage hands the fragment stage the material it read: the fragment stage then
// binds only the lights, the light grid and the probes as storage buffers, which keeps the pass
// under the eight a stage allows.
struct ForwardOut {
    @builtin(position) position: vec4f,
    @location(0) @interpolate(flat) color: vec4f,
    @location(1) @interpolate(flat) emissive: vec3f,
    @location(2) @interpolate(flat) metal_rough: vec2f,
    @location(3) world: vec3f,
    // The material's shading in bits 0-1, its blend in bits 2-3, and TURNS_TO_THE_EYE.
    @location(4) @interpolate(flat) modes: u32,
    // How far the surface bends what is behind it; a flat interpolant because it is one value per
    // triangle's material, not something to blend across a face.
    @location(5) @interpolate(flat) distortion: f32,
    // The surface's own texture coordinates, so the images its material names can be sampled.
    @location(6) uv: vec2f,
    // The base-colour image the material names, `NO_TEXTURE` when it has none.
    @location(7) @interpolate(flat) base_color_tex: u32,
    // The metal-roughness, emission and normal images, `NO_TEXTURE` where the material has none.
    @location(8) @interpolate(flat) extra_tex: vec3u,
    // The surface's normal in the world, from the vertices' own.
    @location(9) normal: vec3f,
}

// Set in `modes` for a surface whose normals need not agree with its winding, a dynamic mesh's: its
// normal turns to the side of the triangle the eye sees, as the dynamic mesh pass turns it, rather
// than by which face of the triangle is in front.
const TURNS_TO_THE_EYE: u32 = 16u;

// What the fragment hands the blend, which adds it to what the attachment holds times one minus
// its alpha: `shaded` laid over what is behind it, and for a surface that bends the scene, over the
// scene read a little to one side. The shift is the surface's facing as the eye sees it, so the rim
// of a ball moves what is behind it further than its middle does.
fn over_the_bent_scene(shaded: vec4f, n: vec3f, pixel: vec2f, distortion: f32) -> vec4f {
    if distortion <= 0.0 {
        return vec4f(shaded.rgb * shaded.a, shaded.a);
    }
    // A direction through the projection, with the projection's own scale taken back out, is the
    // direction in view space.
    let facing = (view.clip_from_world * vec4f(n, 0.0)).xy * view.viewport.xy / (2.0 * view.viewport.z);
    let shift = vec2f(facing.x, -facing.y) * distortion * view.viewport.xy;
    // A shift past the frame reads the frame's own last pixel.
    let at = clamp(vec2i(pixel + shift), vec2i(0), vec2i(view.viewport.xy) - 1);
    // The scene from before this pass drew, at the shifted point and at the fragment's own. The
    // attachment holds `own` under whatever see-through surfaces were drawn behind this one, and
    // they have to stay: so `own` is not replaced but changed into `bent`, by keeping the share of
    // it `bent` still holds and adding what `bent` has beyond that. With nothing see-through
    // behind, that is exactly `bent`. Neither part is negative, so no pixel ends below zero.
    // shortcut: a see-through surface in between is dimmed with `own` where the shift lands on
    // something darker and lets the excess through whole where it lands on something brighter; a
    // pass of its own over the bending surfaces, copying the frame after the others, when that
    // shows.
    let bent = textureLoad(behind, at, 0).rgb;
    let own = textureLoad(behind, vec2i(pixel), 0).rgb;
    let shares = select(bent / max(own, vec3f(1e-6)), vec3f(1.0), bent >= own);
    let kept = min(shares.x, min(shares.y, shares.z));
    let through = 1.0 - shaded.a;
    let added = shaded.rgb * shaded.a + through * max(bent - kept * own, vec3f(0.0));
    return vec4f(added, 1.0 - through * kept);
}

// What the fragment hands the blend for a surface of colour `colour`, before the fog, and alpha
// `a`, `to_surface` from the eye. An additive surface adds its light times its alpha and keeps all
// of what is behind it, so it never darkens it; the fog in front of it hides a share of that light
// and adds none of its own, since the fog over what is behind is in the frame already. Any other
// surface lies over the scene, bent where it bends it.
fn onto_the_frame(
    colour: vec3f,
    a: f32,
    add: bool,
    n: vec3f,
    pixel: vec2f,
    distortion: f32,
    to_surface: vec3f,
) -> vec4f {
    let distance = length(to_surface);
    let shown = fogged(colour, to_surface / distance, distance);
    // The fog view shows the nearest surface's fog, as the light complexity view its loop.
    if view.counts.z == 10u && view.fog.x > 0.0 {
        return vec4f(shown, 1.0);
    }
    if add {
        var through = 1.0;
        if view.fog.x > 0.0 {
            through = 1.0 - fog_along(to_surface / distance, distance).a;
        }
        return vec4f(colour * a * through, 0.0);
    }
    return over_the_bent_scene(vec4f(shown, a), n, pixel, distortion);
}

@fragment
fn forward_fs(in: ForwardOut, @builtin(front_facing) front: bool) -> @location(0) vec4f {
    // The base-colour image, rgb and alpha together: a see-through surface with art on it varies
    // across itself instead of blending one flat colour. The derivatives are the screen-space ones
    // of the coordinates, which is what a forward draw can know.
    var base = in.color;
    var emissive = in.emissive;
    var metal_rough = in.metal_rough;
    let ddx = dpdx(in.uv);
    let ddy = dpdy(in.uv);
    if in.base_color_tex != NO_TEXTURE {
        let texel = sample_material(in.base_color_tex, in.uv, ddx, ddy);
        base = vec4f(base.rgb * srgb_to_linear(texel.rgb), base.a * texel.a);
    }
    if in.extra_tex.x != NO_TEXTURE {
        // glTF channels: roughness in green, metalness in blue. `metal_rough` is in that order.
        let mr = sample_material(in.extra_tex.x, in.uv, ddx, ddy);
        metal_rough = metal_rough * vec2f(mr.b, mr.g);
    }
    if in.extra_tex.y != NO_TEXTURE {
        emissive *= srgb_to_linear(sample_material(in.extra_tex.y, in.uv, ddx, ddy).rgb);
    }
    // Towards the eye: the BRDF's specular takes the view direction with the surface's own facing.
    let v_dir = normalize(view.eye.xyz - in.world);
    // The normal the vertices carry, interpolated across the face as the deferred path
    // interpolates it, so a curved surface shades as one. The back of a face, where it is drawn,
    // faces the other way.
    var n = normalize(in.normal);
    // Taken before any branch: a derivative needs every pixel of the quad on the same path.
    let dp1 = dpdx(in.world);
    let dp2 = dpdy(in.world);
    let face = cross(dp1, dp2);
    if (in.modes & TURNS_TO_THE_EYE) != 0u {
        if dot(n, face) * dot(face, view.eye.xyz - in.world) < 0.0 {
            n = -n;
        }
    } else if !front {
        n = -n;
    }
    // The normal image, in the tangent frame the coordinates imply. The deferred pass builds that
    // frame from the triangle's three corners; here the same formula runs on the screen-space
    // derivatives of the position and the coordinates, which is what one vertex can know.
    if in.extra_tex.z != NO_TEXTURE {
        let dp2perp = cross(dp2, n);
        let dp1perp = cross(n, dp1);
        let t = dp2perp * ddx.x + dp1perp * ddy.x;
        let b = dp2perp * ddx.y + dp1perp * ddy.y;
        let scale = inverseSqrt(max(max(dot(t, t), dot(b, b)), 1e-12));
        let texel = sample_material(in.extra_tex.z, in.uv, ddx, ddy).xyz * 2.0 - 1.0;
        n = normalize(t * scale * texel.x + b * scale * texel.y + n * texel.z);
    }
    // An unlit surface shows what it is made of and nothing of the scene's light. It walks no
    // light, so the light complexity view shows what is behind it.
    // The fog between the eye and the surface, as the lighting pass puts it over an opaque one.
    let to_surface = in.world - view.eye.xyz;
    let shading = in.modes & 3u;
    let add = ((in.modes >> 2u) & 3u) == 3u;
    if shading == 1u {
        if view.counts.z == 11u {
            return vec4f(0.0);
        }
        return onto_the_frame(
            base.rgb + emissive,
            base.a,
            add,
            n,
            in.position.xy,
            in.distortion,
            to_surface,
        );
    }
    // The light of what is around the surface, by the rule the lighting pass lights an opaque one
    // by, and the sun from the view uniform; every other light is read from the light list,
    // further down.
    // No ambient occlusion: the target holds the opaque surfaces' own, from a depth this surface
    // is not in, and the value behind glass would darken it by what lies behind it.
    var color = environment_light(in.world, n, v_dir, base.rgb, metal_rough.x, metal_rough.y);
    if view.sun_direction.w > 0.0 {
        // The sun is the one light the scene's cascades can block, so it takes the visibility test
        // the lighting pass runs; with no shadow map bound it returns 1 and shades as before.
        color += light_visibility(in.world, n)
            * shade(
                n,
                v_dir,
                -normalize(view.sun_direction.xyz),
                view.sun_colour.rgb,
                base.rgb,
                metal_rough.x,
                metal_rough.y,
            );
    }
    // A transmitting surface shows the light that reached its far side, which no amount of shading
    // on the side facing the eye would put there: the sun through a leaf, a shaded lamp through its
    // paper. The far side is lit when the sun is behind the surface, and it is the side whose
    // shadow counts.
    if shading == 2u && view.sun_direction.w > 0.0 {
        let to_sun = -normalize(view.sun_direction.xyz);
        color += transmitted(n, to_sun, view.sun_colour.rgb, base.rgb)
            * light_visibility(in.world, -n);
    }
    // Every other light of the surface's cluster, by the rule the lighting pass shades it by: a
    // lamp in front of a window should show through it, and a second directional light lights
    // glass as it lights a wall.
    let run = light_run(in.world);
    var reaching = 0u;
    for (var k = 0u; k < light_count(run); k++) {
        let i = light_at(run, k);
        let light = lights[i];
        var towards = -normalize(light.position.xyz);
        var radiance = light.color.rgb;
        if light.position.w == 0.0 {
            reaching += 1u;
            // The light at the head of the list is the sun, shaded above with its shadow.
            if i == 0u {
                continue;
            }
        } else {
            let arriving = local_light(light, in.world);
            // Out of range or cone: nothing to shade, as in the lighting pass.
            if all(arriving.radiance <= vec3f(0.0)) {
                continue;
            }
            reaching += 1u;
            towards = arriving.towards;
            radiance = arriving.radiance;
        }
        // A local light's tile blocks it as it does on an opaque surface; a transmitting surface
        // shows what reached its far side, and that side's shadow is the one that counts there.
        color += shade(n, v_dir, towards, radiance, base.rgb, metal_rough.x, metal_rough.y)
            * local_visibility(in.world, n, i);
        if shading == 2u {
            color += transmitted(n, towards, radiance, base.rgb) * local_visibility(in.world, -n, i);
        }
    }
    // The light complexity view shows this surface's own loop, over whatever is behind it.
    if view.counts.z == 11u {
        return vec4f(light_complexity(light_count(run), reaching), 1.0);
    }
    return onto_the_frame(
        color + emissive,
        base.a,
        add,
        n,
        in.position.xy,
        in.distortion,
        to_surface,
    );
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
@group(0) @binding(11) var<storage, read> meshes: array<Mesh>;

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

// Direction from the eye through `pixel` (pixel units, top-left origin, y down).
fn pixel_ray(pixel: vec2f, size: vec2f) -> vec3f {
    let ndc = vec2f(pixel.x / size.x * 2.0 - 1.0, 1.0 - pixel.y / size.y * 2.0);
    // Reverse-Z: NDC depth 1 is the near plane.
    let near = view.world_from_clip * vec4f(ndc, 1.0, 1.0);
    return normalize(near.xyz / near.w - view.eye.xyz);
}

// The normal with a tangent-space normal map texel applied; the tangent frame follows the
// triangle's texture coordinates.
fn perturb(n: vec3f, p: array<vec3f, 3>, uv: array<vec2f, 3>, texel: vec3f) -> vec3f {
    let dp1 = p[1] - p[0];
    let dp2 = p[2] - p[0];
    let duv1 = uv[1] - uv[0];
    let duv2 = uv[2] - uv[0];
    let det = duv1.x * duv2.y - duv2.x * duv1.y;
    if abs(det) < 1e-12 {
        return n;
    }
    let t = (dp1 * duv2.y - dp2 * duv1.y) / det;
    let b = (dp2 * duv1.x - dp1 * duv2.x) / det;
    let tangent = normalize(t - n * dot(n, t));
    let bitangent = cross(n, tangent) * select(-1.0, 1.0, dot(cross(n, tangent), b) >= 0.0);
    let m = texel * 2.0 - 1.0;
    return normalize(tangent * m.x + bitangent * m.y + n * m.z);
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
    let mesh = meshes[inst.mesh];
    var p: array<vec3f, 3>;
    var n: array<vec3f, 3>;
    var uv: array<vec2f, 3>;
    for (var k = 0u; k < 3u; k++) {
        let vert = corner(c, id & 127u, k);
        p[k] = (inst.world_from_local * vec4f(vertex_position(vert, mesh), 1.0)).xyz;
        n[k] = unpack_normal(vert.normal_oct);
        uv[k] = vertex_uv(vert, mesh);
    }
    let fsize = vec2f(size);
    let pixel = vec2f(gid.xy) + 0.5;
    let b = barycentrics(view.eye.xyz, pixel_ray(pixel, fsize), p[0], p[1], p[2]);
    let local_normal = b.x * n[0] + b.y * n[1] + b.z * n[2];
    var normal = normalize((inst.normal_from_local * vec4f(local_normal, 0.0)).xyz);
    // Texture coordinates here and, on the triangle's plane, one pixel right and one down: their
    // differences are the analytic derivatives the samples use.
    let bx = barycentrics(view.eye.xyz, pixel_ray(pixel + vec2f(1.0, 0.0), fsize), p[0], p[1], p[2]);
    let by = barycentrics(view.eye.xyz, pixel_ray(pixel + vec2f(0.0, 1.0), fsize), p[0], p[1], p[2]);
    let t = b.x * uv[0] + b.y * uv[1] + b.z * uv[2];
    let ddx = bx.x * uv[0] + bx.y * uv[1] + bx.z * uv[2] - t;
    let ddy = by.x * uv[0] + by.y * uv[1] + by.z * uv[2] - t;

    // The cluster's slot picks among the instance's materials, which start at its own.
    var material = inst.material + material_slot(c);
    if material >= view.extra.x {
        material = inst.material;
    }
    let m = materials[material];
    var base_color = m.base_color.rgb;
    var metallic = m.metallic;
    var roughness = m.roughness;
    if m.base_color_tex != NO_TEXTURE {
        base_color *= srgb_to_linear(sample_material(m.base_color_tex, t, ddx, ddy).rgb);
    }
    if m.metal_rough_tex != NO_TEXTURE {
        // glTF channels: roughness in green, metalness in blue.
        let mr = sample_material(m.metal_rough_tex, t, ddx, ddy);
        roughness *= mr.g;
        metallic *= mr.b;
    }
    if m.normal_tex != NO_TEXTURE {
        normal = perturb(normal, p, uv, sample_material(m.normal_tex, t, ddx, ddy).xyz);
    }
    // Light baked into an image is added to what the surface gives off, not to what the lights
    // compute: the bake already counted what reached the surface, so the occlusion that removes
    // indirect light must not remove it again. The diffuse response of baked radiance is that
    // radiance times the albedo.
    var baked = m.emissive;
    if m.emissive_tex != NO_TEXTURE {
        baked *= srgb_to_linear(sample_material(m.emissive_tex, t, ddx, ddy).rgb);
    }
    if m.lightmap_tex != NO_TEXTURE {
        baked += srgb_to_linear(sample_material(m.lightmap_tex, t, ddx, ddy).rgb) * base_color;
    }
    // An unlit surface reflects nothing, and its lighting reads no roughness: it is written fully
    // rough, which screen-space reflection trusts nowhere, since its confidence falls to nothing
    // at its roughness limit and that limit is at most 1.
    if shading_mode(m) == 1u {
        roughness = 1.0;
    }
    textureStore(albedo_metal, gid.xy, vec4f(base_color, metallic));
    textureStore(normal_rough, gid.xy, vec4f(normal, roughness));
    // The emission's spare alpha carries the material's shading to the lighting pass.
    textureStore(emissive, gid.xy, vec4f(baked, f32(shading_mode(m))));
}
"#;

/// The sky function, shared by the lighting pass and the environment a surface reflects: it reads
/// `view`, which every part that includes it declares.
const SKY: &str = r#"// The sky's own gradient: the horizon's colour at and below the horizon, the zenith's straight up.
fn sky_gradient(direction: vec3f) -> vec3f {
    return mix(view.horizon.rgb, view.sky.rgb, clamp(direction.y, 0.0, 1.0));
}

// The sun's light where it meets the sky, after the air on its way in: one unit of it with the sun
// overhead and dozens along the horizon. Short wavelengths are lost first, so a low sun is red, and
// once it has set none arrives. Overhead nothing is lost, so a high sun keeps its colour.
fn sunlight() -> vec3f {
    if view.sun_direction.w == 0.0 {
        return vec3f(0.0);
    }
    let height = -normalize(view.sun_direction.xyz).y;
    let air = 1.0 / (max(height, 0.0) + 0.03) - 1.0 / 1.03;
    let risen = smoothstep(-0.1, 0.02, height);
    return view.sun_colour.rgb * exp(-vec3f(0.22, 0.48, 1.0) * 0.1 * air) * risen;
}

// Rayleigh and Mie scattering along the view ray, in the shape a sky has: the light that reaches the
// eye is the sun's, scattered in by the air the ray passes through. Short wavelengths scatter most,
// so the sky is blue, and the more air the more of it: the zenith is deep where the column is thin
// and the horizon bright where it is thick. Nothing takes light out again along the way, so the
// horizon brightens without paling. The Mie lobe adds the glow around the sun. A fifth of the
// gradient stays under it, which is all that is left once the sun has set.
fn scattered(direction: vec3f, gradient: vec3f) -> vec3f {
    if view.sun_direction.w == 0.0 {
        return gradient;
    }
    let to_sun = -normalize(view.sun_direction.xyz);
    let mu = dot(direction, to_sun);
    // How much air a ray passes through: one unit at the zenith, many at the horizon.
    let air = 1.0 / (max(direction.y, 0.0) + 0.12);
    let rayleigh = vec3f(0.22, 0.48, 1.0) * (1.0 + mu * mu) * air * 0.12;
    let mie = vec3f(1.0, 0.98, 0.94) * pow(max(mu, 0.0), 8.0) * 0.9;
    return (rayleigh + mie) * sunlight() * 0.25 + gradient * 0.2;
}

fn cloud_hash(p: vec2f) -> f32 {
    var h = fract(sin(dot(p, vec2f(127.1, 311.7))) * 43758.5453);
    return h;
}

// Value noise on a square lattice, smoothed between the corners: enough to make a cloud layer out
// of, and deterministic so a frame can be compared with another.
fn cloud_noise(p: vec2f) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let u = f * f * (3.0 - 2.0 * f);
    let a = cloud_hash(i);
    let b = cloud_hash(i + vec2f(1.0, 0.0));
    let c = cloud_hash(i + vec2f(0.0, 1.0));
    let d = cloud_hash(i + vec2f(1.0, 1.0));
    return mix(mix(a, b, u.x), mix(c, d, u.x), u.y);
}

/// How much cloud covers a direction: a plane a fixed way up, projected along the ray, with the
/// fractal noise a layer of cumulus has, drifted along x. Nothing below the horizon.
fn cloud_cover(direction: vec3f) -> f32 {
    if direction.y <= 0.03 {
        return 0.0;
    }
    // The ray meets the layer at a distance that grows as it flattens, so the noise compresses
    // towards the horizon the way real cloud does.
    let p = direction.xz / direction.y * 1.6 / view.clouds.y + vec2f(view.clouds.z, 0.0);
    var n = 0.0;
    var amp = 0.5;
    var freq = 1.0;
    for (var i = 0; i < 4; i++) {
        n += amp * cloud_noise(p * freq);
        amp *= 0.5;
        freq *= 2.07;
    }
    // The noise lies between 0 and 0.94: no coverage puts the threshold above all of it, and full
    // coverage below.
    let threshold = 0.95 - 1.2 * view.clouds.x;
    return smoothstep(threshold, threshold + 0.24, n) * clamp(direction.y * 5.0, 0.0, 1.0);
}

// The sky in a direction: the gradient, scattered through the atmosphere as far as the sky asks, with
// the cloud layer over it. It holds no sun disc, which the lighting pass adds where it draws the sky:
// the sun's light reaches surfaces as a light, so what a surface takes from the sky leaves it out.
fn sky_colour(direction: vec3f) -> vec3f {
    let gradient = sky_gradient(direction);
    var sky = gradient;
    if view.sky.w > 0.0 {
        sky = mix(gradient, scattered(direction, gradient), view.sky.w);
    }
    if view.clouds.x > 0.0 {
        // A cloud is grey in the light of the sky around it, and brighter towards the sun it is
        // between the eye and, in the colour the sun's light has when it gets there.
        let around = luminance(view.horizon.rgb);
        var cloud_shade = mix(view.horizon.rgb, vec3f(around), 0.8) * 1.2;
        if view.sun_direction.w > 0.0 {
            let sun = -normalize(view.sun_direction.xyz);
            cloud_shade += sunlight() * max(dot(direction, sun), 0.0) * 0.5;
        }
        sky = mix(sky, cloud_shade, cloud_cover(direction));
    }
    return sky;
}

// The sun's disc, as bright as nothing else in the frame: drawn where the sky is drawn and nowhere
// else, since the sun's light reaches surfaces as a light. Its edge is softened over the outer tenth
// of its radius, so it does not alias.
fn sun_disc(direction: vec3f) -> vec3f {
    if view.sun_disc <= 0.0 || view.sun_direction.w == 0.0 {
        return vec3f(0.0);
    }
    let towards = dot(direction, -normalize(view.sun_direction.xyz));
    let inside = smoothstep(cos(view.sun_disc), cos(view.sun_disc * 0.9), towards);
    // shortcut: the disc is a fixed multiple of the sun's illuminance rather than that
    // illuminance spread over the disc's solid angle, which overflows a half float for a disc the
    // sun's real size; make it physical once the frame holds a wider range.
    return sunlight() * SUN_DISC * inside;
}

const SUN_DISC: f32 = 50.0;
"#;

/// The sky prefiltered into a cube face: one texel of face `face` at the mip the destination view
/// is, holding the sky averaged over the lobe that mip's roughness stands for.
/// The face's size in texels, the mip count of its chain, and how many faces a cube has: the shader
/// declares the same three, and the guard test holds the first two together.
pub(crate) const SKY_FACE_SIZE: u32 = 16;
pub(crate) const SKY_MIPS: u32 = 5;
pub(crate) const SKY_FACES: u32 = 6;

const SKY_PREFILTER: &str = r#"
@group(0) @binding(0) var<uniform> view: View;
@group(0) @binding(1) var<storage, read> lights: array<Light>;
@group(0) @binding(2) var<uniform> post: PostFx;
// Six layers, one per face, written in one dispatch: the layer is the invocation's z. A record per
// face would be the other way, but a buffer's contents cannot be seeded from the frame builder and
// a pass has no uniform of its own either.
@group(0) @binding(3) var dst: texture_storage_2d_array<rgba16float, write>;

// Taps per texel: the lobe widens with the mip, and this many spread over it is enough to blur.
const SKY_PREFILTER_TAPS: u32 = 16u;

fn lobe_source(direction: vec3f) -> vec3f {
    return sky_colour(direction);
}

@compute @workgroup_size(8, 8)
fn sky_prefilter(@builtin(global_invocation_id) gid: vec3u) {
    // A storage array reports only width and height, so the layer count is the constant.
    let size = textureDimensions(dst);
    if any(gid.xy >= size) || gid.z >= SKY_FACES {
        return;
    }
    // The mip is the view's own size against the face's base size, so nothing has to carry it.
    let mip = u32(round(log2(f32(SKY_FACE_SIZE) / f32(size.x))));
    let uv = (vec2f(gid.xy) + 0.5) / f32(size.x) * 2.0 - 1.0;
    // The chain starts one step into the blur and ends at the whole hemisphere: the sky with no
    // blur at all is `sky_colour`, which whoever wants it calls, so no mip is spent on it.
    let spread = f32(mip + 1u) / f32(SKY_MIPS);
    let colour = lobe(face_direction(gid.z, uv), spread, SKY_PREFILTER_TAPS);
    textureStore(dst, gid.xy, gid.z, vec4f(colour, 1.0));
}
"#;

/// A probe's captured faces prefiltered into the rest of its mips: one texel of a face at the mip
/// the destination view is, holding mip 0 averaged over the lobe that mip's roughness stands for.
/// The face's size and the length of the chain, which the shader declares too and a guard test
/// holds together.
pub(crate) const PROBE_FACE_SIZE: u32 = 128;
pub(crate) const PROBE_MIPS: u32 = 8;

const PROBE_PREFILTER: &str = r#"
// Mip 0 of the probe's six layers, the faces as they were drawn.
@group(0) @binding(0) var probe_cube: texture_2d_array<f32>;
@group(0) @binding(1) var dst: texture_storage_2d_array<rgba16float, write>;

// A captured scene has edges a sky has not, so more taps go into each texel; it runs once a
// capture, not once a frame.
const PROBE_PREFILTER_TAPS: u32 = 64u;

fn lobe_source(direction: vec3f) -> vec3f {
    let t = cube_texel(direction);
    return probe_face(t.face, t.st, 0u);
}

@compute @workgroup_size(8, 8)
fn probe_prefilter(@builtin(global_invocation_id) gid: vec3u) {
    let size = textureDimensions(dst);
    if any(gid.xy >= size) || gid.z >= 6u {
        return;
    }
    let mip = u32(round(log2(PROBE_FACE_SIZE / f32(size.x))));
    let uv = (vec2f(gid.xy) + 0.5) / f32(size.x) * 2.0 - 1.0;
    // Mip 0 is the capture itself, a mirror's reflection; the last is the whole hemisphere, the
    // irradiance the diffuse term reads.
    let spread = f32(mip) / f32(PROBE_MIPS - 1u);
    let colour = lobe(face_direction(gid.z, uv), spread, PROBE_PREFILTER_TAPS);
    textureStore(dst, gid.xy, gid.z, vec4f(colour, 1.0));
}
"#;

/// The lobe a prefilter averages its source over, `lobe_source`, which each prefilter defines.
const LOBE: &str = r#"// `lobe_source` over a cone: `spread` 0 is the direction alone, and 1 is the whole hemisphere around
// it weighted by the cosine, which is the irradiance over pi the coarsest mip carries.
fn lobe(direction: vec3f, spread: f32, taps: u32) -> vec3f {
    if spread <= 0.0 {
        return lobe_source(direction);
    }
    // The basis must not be parallel to the direction: near the pole the axis of reference is X,
    // and everywhere else Y. Swapping these makes the cross product zero at the pole, which is
    // exactly where the coarsest mip samples -- its texel centre is the face axis itself.
    let up = select(vec3f(0.0, 1.0, 0.0), vec3f(1.0, 0.0, 0.0), abs(direction.y) > 0.9);
    let t = normalize(cross(up, direction));
    let b = cross(direction, t);
    // The sine of the cone's half angle: 1 at the widest, where the cone is the hemisphere.
    let cone = spread * spread;
    var sum = vec3f(0.0);
    for (var i = 0u; i < taps; i++) {
        // A golden-angle spiral spreads the taps evenly over a disc however few there are, and
        // lifting the disc onto the sphere above it crowds them towards the normal as the cosine
        // does. So the plain mean of the taps is the cosine-weighted mean of the source, and the
        // widest lobe is irradiance over pi.
        let a = f32(i) * 2.3999632;
        let r = sqrt((f32(i) + 0.5) / f32(taps)) * cone;
        let d = direction * sqrt(max(1.0 - r * r, 0.0)) + (t * cos(a) + b * sin(a)) * r;
        sum += lobe_source(d);
    }
    return sum / f32(taps);
}
"#;

/// A cube's six faces as layers of an array: shared by the sky and the probes, so both lay their
/// faces out the same way.
const CUBE: &str = r#"// A cube face's own axes, as a camera drawing it from the cube's centre holds them: the columns
// are its right, its up and the way it looks, a turn of a camera looking down -Z. Faces 0..5 look
// down +X, -X, +Y, -Y, +Z and -Z.
fn face_basis(face: u32) -> mat3x3f {
    switch face {
        case 0u: { return mat3x3f(vec3f(0.0, 0.0, 1.0), vec3f(0.0, 1.0, 0.0), vec3f(1.0, 0.0, 0.0)); }
        case 1u: { return mat3x3f(vec3f(0.0, 0.0, -1.0), vec3f(0.0, 1.0, 0.0), vec3f(-1.0, 0.0, 0.0)); }
        case 2u: { return mat3x3f(vec3f(1.0, 0.0, 0.0), vec3f(0.0, 0.0, 1.0), vec3f(0.0, 1.0, 0.0)); }
        case 3u: { return mat3x3f(vec3f(1.0, 0.0, 0.0), vec3f(0.0, 0.0, -1.0), vec3f(0.0, -1.0, 0.0)); }
        case 4u: { return mat3x3f(vec3f(-1.0, 0.0, 0.0), vec3f(0.0, 1.0, 0.0), vec3f(0.0, 0.0, 1.0)); }
        default: { return mat3x3f(vec3f(1.0, 0.0, 0.0), vec3f(0.0, 1.0, 0.0), vec3f(0.0, 0.0, -1.0)); }
    }
}

// The direction through a place on a face: `uv` in [-1, 1], x to the right and y down, as the
// rows of the image the camera drew run.
fn face_direction(face: u32, uv: vec2f) -> vec3f {
    let b = face_basis(face);
    return normalize(b[2] + b[0] * uv.x - b[1] * uv.y);
}

// Where a direction lands on the cube: the face whose axis is its largest component, and the place
// on it `face_direction` takes back.
struct CubeTexel {
    face: u32,
    st: vec2f,
}

fn cube_texel(n: vec3f) -> CubeTexel {
    let a = abs(n);
    var face = 0u;
    if a.x >= a.y && a.x >= a.z {
        face = select(1u, 0u, n.x > 0.0);
    } else if a.y >= a.z {
        face = select(3u, 2u, n.y > 0.0);
    } else {
        face = select(5u, 4u, n.z > 0.0);
    }
    let b = face_basis(face);
    let st = vec2f(dot(n, b[0]), -dot(n, b[1])) / max(dot(n, b[2]), 1e-6);
    return CubeTexel(face, st);
}
"#;

/// The BRDF, pure arithmetic with nothing bound, so the forward pass can shade without binding the
/// light list the shading model needs.
const SHADE: &str = r#"// Which cascade shades a point, and where in the last share of that cascade's range it sits: 0
// nowhere near the next one, rising to 1 at the split.
struct Cascade {
    index: u32,
    fade: f32,
}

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

// What a transmitting surface shows of a light on its far side: the light that fell there, spread
// as the lit side spreads it. `n` is the side the eye is on, so the far side faces `-n`.
fn transmitted(n: vec3f, towards: vec3f, radiance: vec3f, albedo: vec3f) -> vec3f {
    return albedo / PI * radiance * max(dot(-n, towards), 0.0);
}
"#;

/// Indirect light, which every pass that lights a surface takes: the lighting pass, the forward
/// pass and the strands. It reads the prefiltered sky, which each of them binds as `sky_cube`.
const SHADING: &str = r#"// The ground bounces only what it receives: a fraction of the irradiance the sky sends it.
const GROUND_BOUNCE: f32 = 0.35;

// Indirect light: the share of the hemisphere a surface sees, lit by the prefiltered sky's
// irradiance above it and by the ground's bounce of that sky below, at the radiance the sky is drawn
// with. Ambient occlusion multiplies this, and it is the body a screen-space bounce or a probe grid
// would replace.
fn indirect(n: vec3f) -> vec3f {
    let up = clamp(n.y * 0.5 + 0.5, 0.0, 1.0);
    let ground = sky_irradiance(vec3f(0.0, 1.0, 0.0)) * GROUND_BOUNCE;
    return mix(ground, sky_irradiance(n), up);
}
"#;

/// Ambient occlusion, a pass of its own before the lighting: the share of the hemisphere around
/// each opaque surface that the depth buffer leaves open, into a one-channel target.
const AO: &str = r#"
@group(0) @binding(0) var<uniform> view: View;
@group(0) @binding(1) var<uniform> post: PostFx;
@group(0) @binding(2) var depth: texture_depth_2d;
@group(0) @binding(3) var normal_rough: texture_2d<f32>;
@group(0) @binding(4) var occlusion: texture_storage_2d<r32float, write>;

const TAU: f32 = 6.28318530718;
// How many directions test the hemisphere, and how far in front of the surface a sample has to be
// before the scene at its screen place counts as blocking it.
const AO_TAPS: u32 = 8u;
const AO_BIAS: f32 = 0.04;
// Nothing closer to the surface than this counts: it is the surface itself.
const AO_LIFT: f32 = 0.08;
// The most of the frame's height the radius spans: a surface near the eye keeps its taps around
// itself instead of scattering them over the frame.
const AO_WIDEST: f32 = 0.1;
// Where the radius spans less of the frame's height than the first, the occlusion fades, and it is
// gone at the second: the taps no longer resolve anything there.
const AO_FADE_FROM: f32 = 0.02;
const AO_FADE_TO: f32 = 0.01;

// The share of the hemisphere around each pixel's surface that nearby geometry leaves open,
// with the strength applied: 1 where nothing occludes, and on the sky.
@compute @workgroup_size(8, 8)
fn ao(@builtin(global_invocation_id) gid: vec3u) {
    let size = textureDimensions(depth);
    if gid.x >= size.x || gid.y >= size.y {
        return;
    }
    let z = textureLoad(depth, gid.xy, 0);
    if z <= 0.0 {
        textureStore(occlusion, gid.xy, vec4f(1.0));
        return;
    }
    let position = pixel_world(gid.xy, z, size);
    let n = normalize(textureLoad(normal_rough, gid.xy, 0).xyz);
    let distance = length(position - view.eye.xyz);
    // How much of the frame's height the radius spans here, from the pixels a meter spans at one
    // meter from the eye.
    let share = post.shadows_end.w * view.viewport.z / (distance * view.viewport.y);
    let radius = post.shadows_end.w * min(1.0, AO_WIDEST / share);
    let strength = post.shadows_end.z
        * clamp((share - AO_FADE_TO) / (AO_FADE_FROM - AO_FADE_TO), 0.0, 1.0);
    if strength <= 0.0 {
        textureStore(occlusion, gid.xy, vec4f(1.0));
        return;
    }
    // A tangent frame around the normal, from whichever axis it is not parallel to.
    let up = select(vec3f(0.0, 1.0, 0.0), vec3f(1.0, 0.0, 0.0), abs(n.y) > 0.9);
    let t = normalize(cross(up, n));
    let b = cross(n, t);
    // Each pixel of a 4 x 4 block turns the taps by its own sixteenth of a turn, in an order that
    // keeps neighbours apart: the blur after this averages every block to all sixteen.
    let cell = ((gid.y % 4u) * 4u + gid.x % 4u) * 7u % 16u;
    let turned = (f32(cell) + 0.5) / 16.0 * TAU;
    var blocked = 0.0;
    for (var i = 0u; i < AO_TAPS; i++) {
        // A golden-angle spiral gives evenly spread directions at every tap count.
        let a = turned + f32(i) * 2.3999632;
        let r = sqrt((f32(i) + 0.5) / f32(AO_TAPS));
        let d = normalize(t * cos(a) * r + b * sin(a) * r + n * sqrt(max(1.0 - r * r, 0.0)));
        // Near taps stay close, so a corner is found without the whole hemisphere being far away.
        let reach = radius * (0.25 + 0.75 * f32(i % 3u) / 2.0);
        let sample = position + n * AO_LIFT + d * reach;
        let c = view.clip_from_world * vec4f(sample, 1.0);
        if c.w <= 0.0 {
            continue;
        }
        let ndc = c.xy / c.w;
        let uv = vec2f(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
        if any(uv < vec2f(0.0)) || any(uv >= vec2f(1.0)) {
            continue;
        }
        let zs = textureLoad(depth, vec2i(uv * vec2f(size)), 0);
        if zs <= 0.0 {
            continue;
        }
        let h = view.world_from_clip * vec4f(ndc, zs, 1.0);
        let scene = h.xyz / h.w;
        // Something further in front of the sample than the radius is not around this surface:
        // it only happens to be on the same part of the screen.
        let in_front = length(sample - view.eye.xyz) - length(scene - view.eye.xyz);
        if in_front > AO_BIAS && in_front < radius {
            blocked += 1.0;
        }
    }
    let open = clamp(1.0 - strength * blocked / f32(AO_TAPS), 0.0, 1.0);
    textureStore(occlusion, gid.xy, vec4f(open));
}
"#;

/// The world position of a pixel of the depth buffer, for the occlusion and its blur.
const PIXEL_WORLD: &str = r#"
fn pixel_world(pixel: vec2u, z: f32, size: vec2u) -> vec3f {
    let ndc = vec2f(
        (f32(pixel.x) + 0.5) / f32(size.x) * 2.0 - 1.0,
        1.0 - (f32(pixel.y) + 0.5) / f32(size.y) * 2.0,
    );
    let h = view.world_from_clip * vec4f(ndc, z, 1.0);
    return h.xyz / h.w;
}
"#;

/// The occlusion's blur: each pixel the mean of the 4 x 4 block around it, over the pixels on its
/// own surface, which takes out the pattern the taps were turned by and keeps the edges.
const AO_BLUR: &str = r#"
@group(0) @binding(0) var<uniform> view: View;
@group(0) @binding(1) var depth: texture_depth_2d;
@group(0) @binding(2) var normal_rough: texture_2d<f32>;
@group(0) @binding(3) var noisy: texture_2d<f32>;
@group(0) @binding(4) var occlusion: texture_storage_2d<r32float, write>;

// How far off a pixel's plane a neighbour may lie and still be its surface, as a share of the
// pixel's distance from the eye.
const AO_PLANE: f32 = 0.02;

@compute @workgroup_size(8, 8)
fn ao_blur(@builtin(global_invocation_id) gid: vec3u) {
    let size = textureDimensions(depth);
    if gid.x >= size.x || gid.y >= size.y {
        return;
    }
    let z = textureLoad(depth, gid.xy, 0);
    if z <= 0.0 {
        textureStore(occlusion, gid.xy, vec4f(1.0));
        return;
    }
    let position = pixel_world(gid.xy, z, size);
    let n = normalize(textureLoad(normal_rough, gid.xy, 0).xyz);
    let tolerance = AO_PLANE * length(position - view.eye.xyz);
    var sum = 0.0;
    var count = 0.0;
    for (var dy = -2; dy < 2; dy++) {
        for (var dx = -2; dx < 2; dx++) {
            let q = vec2i(gid.xy) + vec2i(dx, dy);
            if any(q < vec2i(0)) || any(q >= vec2i(size)) {
                continue;
            }
            let zq = textureLoad(depth, q, 0);
            if zq <= 0.0 {
                continue;
            }
            // A neighbour off this pixel's plane is another surface, whose occlusion is its own.
            let off = dot(pixel_world(vec2u(q), zq, size) - position, n);
            if abs(off) > tolerance {
                continue;
            }
            sum += textureLoad(noisy, q, 0).r;
            count += 1.0;
        }
    }
    // The pixel itself is always on its own plane, so `count` is at least 1.
    textureStore(occlusion, gid.xy, vec4f(sum / count));
}
"#;

/// The fog, one function for every pass that shades what the eye sees: the lighting pass's surfaces
/// and sky, the forward pass's see-through surfaces and the strands. It needs the light list, the
/// light grid and `light_visibility`, which each of those passes has.
const FOG: &str = r#"// How far a ray that meets nothing reaches: far enough that fog which does not thin with height
// hides everything along it.
const FOG_ENDLESS: f32 = 1e9;
const FOG_SAMPLES: u32 = 8u;

// Henyey-Greenstein, one lobe, forward: a droplet sends most of what it takes in on onwards, which
// is why fog is brightest with a light in the eye. `cos_t` is between the way the eye looks and the
// way towards the light.
fn fog_phase(cos_t: f32) -> f32 {
    let g = 0.6;
    let gg = g * g;
    return (1.0 - gg) / (12.566371 * pow(max(1.0 + gg - 2.0 * g * cos_t, 1e-4), 1.5));
}

// The optical depth over the first `t` meters of a ray where the fog's density is `base` and falls
// by `fall` per meter: the density falls exponentially with height, and the height changes
// linearly along a ray, so this has a closed form, and so does its inverse.
fn fog_depth(base: f32, fall: f32, t: f32) -> f32 {
    if abs(fall * t) <= 1e-4 {
        return base * t;
    }
    return base * (1.0 - exp(min(-fall * t, 80.0))) / fall;
}

// The fog along `distance` meters of the unit ray `direction` from the eye: in rgb the light it
// gives towards the eye, in a the share of what lies behind it that it hides. Nothing when there is
// no fog.
//
// The medium is lit, so besides its own colour it scatters the sun where the sun reaches the air,
// and every point and spot light whose range holds the ray: looking towards a light the fog glows.
// The sun's share is the shadow along the ray, not at the surface, since the air over a shadow is
// mostly in the sun: it is read at eight points, each where an equal share of the fog's opacity
// has gathered, so each counts the same and they crowd where the fog is thick and near. A lamp's
// glow is integrated along the stretch of the ray inside its range in closed form, the inverse
// square of the distance exactly and the rest -- the fog's density, what the fog in front hides,
// the window, the cone and the phase -- taken where the stretch passes nearest the light. The
// lamps are those the light grid lists for the clusters the ray crosses, each depth slice's
// over the stretch of the ray inside that slice, so no light counts twice.
// shortcut: a spot's cone is taken at the point of the ray nearest the light, so a ray that
// crosses the beam far from that point misses its glow; clip the stretch to the cone when a
// scene shows it.
fn fog_along(direction: vec3f, distance: f32) -> vec4f {
    let density = view.fog.x;
    let start = view.fog_reach.x;
    var end = distance;
    if view.fog_reach.y > 0.0 {
        end = min(end, view.fog_reach.y);
    }
    let span = end - start;
    if density <= 0.0 || span <= 0.0 {
        return vec4f(0.0);
    }
    let entry = view.eye.xyz + direction * start;
    // The density where the fog starts, and how fast it falls per meter along the ray.
    let base = density * exp(clamp(-view.fog.z * (entry.y - view.fog.y), -80.0, 80.0));
    let fall = view.fog.z * direction.y;
    let opacity = 1.0 - exp(-fog_depth(base, fall, span));
    if opacity <= 0.0 {
        return vec4f(0.0);
    }
    var lit = view.fog_colour.rgb;
    if view.sun_direction.w > 0.0 {
        var reach = 1.0;
        if view.extra.w == 1u {
            reach = 0.0;
            for (var i = 0u; i < FOG_SAMPLES; i++) {
                // How far past `entry` the optical depth reaches this sample's share.
                let gathered = -log(1.0 - opacity * (f32(i) + 0.5) / f32(FOG_SAMPLES));
                var t = gathered / base;
                if abs(fall * span) > 1e-4 {
                    t = -log(max(1.0 - fall * gathered / base, 1e-30)) / fall;
                }
                reach += light_visibility(entry + direction * t, vec3f(0.0));
            }
            reach /= f32(FOG_SAMPLES);
        }
        let phase = fog_phase(dot(direction, -normalize(view.sun_direction.xyz)));
        lit += view.sun_colour.rgb * phase * reach;
    }
    // The lamps' light scattered towards the eye, as radiance added in front of what is behind.
    var lamps = vec3f(0.0);
    // How deep into the view a meter along the ray goes, which says where it crosses each slice.
    let m = view.clip_from_world;
    let deep = max(dot(vec3f(m[0].w, m[1].w, m[2].w), direction), 1e-6);
    // A frame whose only light is the sun, which heads the list, has no lamp to look for.
    var slices = LIGHT_SLICES;
    if view.counts.y <= select(0u, 1u, view.sun_direction.w > 0.0) {
        slices = 0u;
    }
    for (var s = 0u; s < slices; s++) {
        var near = 0.0;
        if s > 0u {
            near = exp2(f32(s) * LIGHT_OCTAVES / f32(LIGHT_SLICES)) / deep;
        }
        var far = end;
        if s + 1u < LIGHT_SLICES {
            far = min(far, exp2(f32(s + 1u) * LIGHT_OCTAVES / f32(LIGHT_SLICES)) / deep);
        }
        near = max(near, start);
        if far <= near {
            continue;
        }
        let run = light_run(view.eye.xyz + direction * (0.5 * (near + far)));
        for (var k = 0u; k < light_count(run); k++) {
            let light = lights[light_at(run, k)];
            if light.position.w == 0.0 {
                continue;
            }
            let to = light.position.xyz - view.eye.xyz;
            let closest = dot(to, direction);
            let off = max(dot(to, to) - closest * closest, 0.0);
            let range = light.color.w;
            if off >= range * range {
                continue;
            }
            let half = sqrt(range * range - off);
            let a = max(near, closest - half);
            let b = min(far, closest + half);
            if b <= a {
                continue;
            }
            let t = clamp(closest, a, b);
            let at = view.eye.xyz + direction * t;
            let arriving = local_light(light, at);
            if all(arriving.radiance <= vec3f(0.0)) {
                continue;
            }
            // The inverse square over the stretch, in place of its value at `at`.
            let h = max(sqrt(off), 0.01);
            let along = (atan((b - closest) / h) - atan((a - closest) / h)) / h;
            let d = light.position.xyz - at;
            let here = density * exp(clamp(-view.fog.z * (at.y - view.fog.y), -80.0, 80.0));
            let seen = exp(-fog_depth(base, fall, t - start));
            lamps += arriving.radiance * max(dot(d, d), 1e-4) * along * here * seen
                * fog_phase(dot(direction, arriving.towards));
        }
    }
    // Mixed in by the opacity like the rest of the fog's light, so it is divided by it here.
    lit += lamps / opacity;
    return vec4f(lit, min(opacity, view.fog.w));
}

// `colour` seen through the fog from `distance` meters along the unit ray `direction`. The fog
// view shows the fog's own light instead, so what it carries can be read without the surface under
// it in the same number.
fn fogged(colour: vec3f, direction: vec3f, distance: f32) -> vec3f {
    if view.fog.x <= 0.0 {
        return colour;
    }
    let fog = fog_along(direction, distance);
    if view.counts.z == 10u {
        return fog.rgb;
    }
    return mix(colour, fog.rgb, fog.a);
}
"#;

const LIGHTING: &str = r#"
@group(0) @binding(0) var<uniform> view: View;
@group(0) @binding(1) var depth: texture_depth_2d;
@group(0) @binding(2) var albedo_metal: texture_2d<f32>;
@group(0) @binding(3) var normal_rough: texture_2d<f32>;
@group(0) @binding(4) var emissive: texture_2d<f32>;
@group(0) @binding(5) var<storage, read> lights: array<Light>;
@group(0) @binding(6) var<uniform> post: PostFx;
@group(0) @binding(7) var occlusion: texture_2d<f32>;
@group(0) @binding(8) var hdr: texture_storage_2d<rgba16float, write>;


@compute @workgroup_size(8, 8)
fn lighting(@builtin(global_invocation_id) gid: vec3u) {
    let size = textureDimensions(depth);
    if gid.x >= size.x || gid.y >= size.y {
        return;
    }
    let z = textureLoad(depth, gid.xy, 0);
    if view.counts.z == 8u {
        // Depth is reverse-Z, the near plane over the distance, which is a few 255ths from a meter
        // on. Shown as its fourth root, so the image is brightest where the geometry is closest,
        // a surface a hundred meters away is still a grey apart from the sky, and what was not
        // drawn is black.
        let shown = sqrt(sqrt(z));
        textureStore(hdr, gid.xy, vec4f(shown, shown, shown, 1.0));
        return;
    }
    if z <= 0.0 {
        // Sky: its colour in the pixel's direction, and the sun's disc.
        let ndc = vec2f(
            (f32(gid.x) + 0.5) / f32(size.x) * 2.0 - 1.0,
            1.0 - (f32(gid.y) + 0.5) / f32(size.y) * 2.0,
        );
        let far = view.world_from_clip * vec4f(ndc, 0.5, 1.0);
        let direction = normalize(far.xyz / far.w - view.eye.xyz);
        // Alpha is the tonemap's marker for "nothing was drawn here": a pixel with geometry keeps
        // 1.0, so the sun's own screen spot tells it whether the sun is covered. Sky is 0. The
        // ray meets nothing, so it holds all the fog there is along it.
        let sky = fogged(sky_colour(direction) + sun_disc(direction), direction, FOG_ENDLESS);
        textureStore(hdr, gid.xy, vec4f(sky, 0.0));
        return;
    }
    let ndc = vec2f(
        (f32(gid.x) + 0.5) / f32(size.x) * 2.0 - 1.0,
        1.0 - (f32(gid.y) + 0.5) / f32(size.y) * 2.0,
    );
    let h = view.world_from_clip * vec4f(ndc, z, 1.0);
    let position = h.xyz / h.w;
    // The cascades view: which cascade shades this pixel, and how far into its fade it is. It is
    // drawn here because this is the pass that knows the world position; the tonemap only sees the
    // buffers this one leaves behind.
    if view.counts.z == 7u {
        let chosen = cascade_of(position);
        // A quarter of red a cascade, so the nearest one is not the black of an unlit pixel.
        let red = f32(chosen.index + 1u) / 4.0;
        textureStore(hdr, gid.xy, vec4f(red, chosen.fade, 0.0, 1.0));
        return;
    }
    let am = textureLoad(albedo_metal, gid.xy, 0);
    let nr = textureLoad(normal_rough, gid.xy, 0);
    let n = normalize(nr.xyz);
    let v = normalize(view.eye.xyz - position);
    let glow = textureLoad(emissive, gid.xy, 0);
    // 0 lit, 1 unlit, 2 transmitting, as the resolve wrote it.
    let shading = u32(glow.a);
    // An unlit surface shows what it is made of and walks no light.
    var color = am.rgb + glow.rgb;
    var lights_walked = 0u;
    // Only the lights that reach this pixel's cluster, which is what stops the loop paying for
    // every light in the frame. A cluster the list had no room for says so, and walking every light
    // is still correct.
    let run = light_run(position);
    if shading != 1u {
        // Occlusion removes indirect light, never the emissive the surface gives off itself. With
        // occlusion off the target is a placeholder nothing wrote.
        var open = 1.0;
        if post.shadows_end.z > 0.0 {
            open = textureLoad(occlusion, gid.xy, 0).r;
        }
        color = environment_light(position, n, v, am.rgb, am.a, nr.a) * open + glow.rgb;
        lights_walked = light_count(run);
    }
    // How many lights reach this pixel, of the ones the loop below visits: the lights it is shaded
    // by, which the light complexity view shows beside the ones the loop walked.
    var reaching = 0u;
    for (var k = 0u; k < lights_walked; k++) {
        let i = light_at(run, k);
        let light = lights[i];
        if light.position.w == 0.0 {
            let towards = -normalize(light.position.xyz);
            var visible = 1.0;
            // A transmitting surface also shows what reached its far side, by that side's shadow.
            var visible_far = 1.0;
            if i == 0u {
                visible = light_visibility(position, n);
                if shading == 2u {
                    visible_far = light_visibility(position, -n);
                }
            }
            reaching += 1u;
            color += visible * shade(n, v, towards, light.color.rgb, am.rgb, am.a, nr.a);
            if shading == 2u {
                color += visible_far * transmitted(n, towards, light.color.rgb, am.rgb);
            }
        } else {
            let arriving = local_light(light, position);
            // A light whose range or cone does not cover this surface contributes nothing, and its
            // radiance is exactly zero, so the shading below is skipped rather than multiplied by
            // that zero: the BRDF is the most expensive thing this loop does.
            if all(arriving.radiance <= vec3f(0.0)) {
                continue;
            }
            reaching += 1u;
            color += shade(n, v, arriving.towards, arriving.radiance, am.rgb, am.a, nr.a)
                * local_visibility(position, n, i);
            if shading == 2u {
                color += transmitted(n, arriving.towards, arriving.radiance, am.rgb)
                    * local_visibility(position, -n, i);
            }
        }
    }
    let towards = position - view.eye.xyz;
    color = fogged(color, normalize(towards), length(towards));
    // A pixel that pays for lights that do not reach it is red; one shaded by every light it
    // walked is yellow.
    if view.counts.z == 11u {
        color = light_complexity(lights_walked, reaching);
    }
    textureStore(hdr, gid.xy, vec4f(color, 1.0));
}
"#;

/// Lighting without shadows.
// The prefiltered sky. It sits after the maps each lighting variant declares, so its binding
// number is per variant: 9 with none, 10 with the overlay's one map, 13 after the four cascades.
// The lookup a cube in a flat array needs: the dominant axis picks the face and the other two give
// the texel. It reads `sky_cube`, which each shader that uses it declares for itself.
const SKY_LOOKUP: &str = r#"// One mip of the prefiltered sky at a place on a face, mixed from the four texels around it.
// shortcut: the four texels stop at the face's edge, so a faint seam is left where two faces meet;
// read the neighbouring face there when a reflection shows it.
fn sky_face(face: u32, st: vec2f, mip: u32) -> vec3f {
    let last = vec2i(textureDimensions(sky_cube, mip)) - vec2i(1);
    let f = (st * 0.5 + 0.5) * vec2f(last + vec2i(1)) - vec2f(0.5);
    let base = vec2i(floor(f));
    let t = fract(f);
    let a = textureLoad(sky_cube, clamp(base, vec2i(0), last), face, mip).rgb;
    let b = textureLoad(sky_cube, clamp(base + vec2i(1, 0), vec2i(0), last), face, mip).rgb;
    let c = textureLoad(sky_cube, clamp(base + vec2i(0, 1), vec2i(0), last), face, mip).rgb;
    let d = textureLoad(sky_cube, clamp(base + vec2i(1, 1), vec2i(0), last), face, mip).rgb;
    return mix(mix(a, b, t.x), mix(c, d, t.x), t.y);
}

// The sky's irradiance over pi around a unit normal. The last mip is one texel a face, each the
// hemisphere around its own axis, and the three the normal leans towards are mixed by the squares
// of its components, which sum to one. Reading the one texel of the nearest face instead would give
// a ball six flat tones, with a step where the normal passes from one face to the next.
fn sky_irradiance(n: vec3f) -> vec3f {
    let last = SKY_MIPS - 1u;
    let x = textureLoad(sky_cube, vec2i(0), select(1u, 0u, n.x > 0.0), last).rgb;
    let y = textureLoad(sky_cube, vec2i(0), select(3u, 2u, n.y > 0.0), last).rgb;
    let z = textureLoad(sky_cube, vec2i(0), select(5u, 4u, n.z > 0.0), last).rgb;
    let w = n * n;
    return x * w.x + y * w.y + z * w.z;
}

// The prefiltered sky in a direction at a place along the mip chain: the face is the dominant
// axis and the place on it comes from the other two, which is the cube lookup a `D2Array` needs,
// and `level` mixes the two mips it lies between, so the blur grows with it and never steps.
fn sky_radiance(n: vec3f, level: f32) -> vec3f {
    let texel = cube_texel(n);
    let face = texel.face;
    let st = texel.st;
    let last = SKY_MIPS - 1u;
    let at = clamp(level, 0.0, f32(last));
    let fine = min(u32(at), last - 1u);
    // The last mip is one texel a face: read as the irradiance is, mixed over three faces.
    var coarse = sky_irradiance(n);
    if fine + 1u < last {
        coarse = sky_face(face, st, fine + 1u);
    }
    return mix(sky_face(face, st, fine), coarse, at - f32(fine));
}
"#;

/// A probe's captured faces in the probe array, read as the sky's are: each probe's six layers
/// start at its first, and its chain has the same faces the prefilter writes.
const PROBE_FACES: &str = r#"// A probe's face size in texels and how many mips its chain has.
const PROBE_FACE_SIZE: f32 = 128.0;
const PROBE_MIPS: u32 = 8u;

// One mip of a probe's face at a place on it, mixed from the four texels around it.
// shortcut: the four texels stop at the face's edge, as the sky's do; read the neighbouring face
// there when a reflection shows the seam.
fn probe_face(layer: u32, st: vec2f, mip: u32) -> vec3f {
    let last = vec2i(textureDimensions(probe_cube, mip)) - vec2i(1);
    let f = (st * 0.5 + 0.5) * vec2f(last + vec2i(1)) - vec2f(0.5);
    let base = vec2i(floor(f));
    let t = fract(f);
    let a = textureLoad(probe_cube, clamp(base, vec2i(0), last), layer, mip).rgb;
    let b = textureLoad(probe_cube, clamp(base + vec2i(1, 0), vec2i(0), last), layer, mip).rgb;
    let c = textureLoad(probe_cube, clamp(base + vec2i(0, 1), vec2i(0), last), layer, mip).rgb;
    let d = textureLoad(probe_cube, clamp(base + vec2i(1, 1), vec2i(0), last), layer, mip).rgb;
    return mix(mix(a, b, t.x), mix(c, d, t.x), t.y);
}

// A probe's irradiance over pi around a unit normal, from its last mip, as `sky_irradiance` reads
// the sky's.
fn probe_irradiance(first: u32, n: vec3f) -> vec3f {
    let last = PROBE_MIPS - 1u;
    let x = textureLoad(probe_cube, vec2i(0), first + select(1u, 0u, n.x > 0.0), last).rgb;
    let y = textureLoad(probe_cube, vec2i(0), first + select(3u, 2u, n.y > 0.0), last).rgb;
    let z = textureLoad(probe_cube, vec2i(0), first + select(5u, 4u, n.z > 0.0), last).rgb;
    let w = n * n;
    return x * w.x + y * w.y + z * w.z;
}

// A probe's prefiltered light from its centre along `d`, at `level` along its mips, which mixes the
// two mips it lies between as `sky_radiance` does.
fn probe_radiance(first: u32, d: vec3f, level: f32) -> vec3f {
    let texel = cube_texel(d);
    let layer = first + texel.face;
    let last = PROBE_MIPS - 1u;
    let at = clamp(level, 0.0, f32(last));
    let fine = min(u32(at), last - 1u);
    var coarse = probe_irradiance(first, d);
    if fine + 1u < last {
        coarse = probe_face(layer, texel.st, fine + 1u);
    }
    return mix(probe_face(layer, texel.st, fine), coarse, at - f32(fine));
}
"#;

/// Which probes reach a surface and what they send it: the one rule every pass that lights a
/// surface reads probes by.
const PROBE_LOOKUP: &str = r#"// How many probes reach a pixel at most: the first that many in the list, which puts small
// probes first; `render.stats` counts the probes that may be left out.
const PROBES_PER_PIXEL: u32 = 4u;
// A probe's layer while it holds no capture.
const NO_PROBE_LAYER: u32 = 0xffffffffu;

// A sphere or a box that captured its surroundings from its centre.
struct Probe {
    // xyz the centre, w the share of the volume that blends into a neighbour
    centre: vec4f,
    // xyz the half extents (a sphere's radius in all three), w what its light is multiplied by
    extent: vec4f,
    // how the volume is turned, a quaternion
    rotation: vec4f,
    // rgb what it shows before its capture lands, a how much of that covers the sky
    color: vec4f,
    // x the first of its six layers in the probe array, NO_PROBE_LAYER without a capture; y its
    // shape, 0 a sphere and 1 a box
    faces: vec4u,
}

// `v` turned by the quaternion `q`.
fn turned(q: vec4f, v: vec3f) -> vec3f {
    return v + 2.0 * cross(q.xyz, cross(q.xyz, v) + q.w * v);
}

// How much a probe weighs at a point `local` in its own space, where it is the unit sphere or the
// unit cube: full at its centre, nothing at its edge, and `blend` narrows the outer part where it
// falls. `ProbeGpu::weight` in the renderer is the same rule, which its unit tests measure.
fn probe_weight(p: Probe, local: vec3f) -> f32 {
    var d = length(local);
    if p.faces.y == 1u {
        d = max(max(abs(local.x), abs(local.y)), abs(local.z));
    }
    if d >= 1.0 {
        return 0.0;
    }
    let edge = clamp((1.0 - d) / max(p.centre.w, 1e-4), 0.0, 1.0);
    return edge * edge;
}

// Where a ray from `local` along `dir`, both in the probe's own space, leaves the volume: what a
// reflection along `dir` sees of the walls the probe captured, which the capture holds in the
// direction from its centre to there, not in `dir` itself.
fn probe_exit(p: Probe, local: vec3f, dir: vec3f) -> vec3f {
    var t = 0.0;
    if p.faces.y == 1u {
        let d = select(dir, vec3f(1e-6), abs(dir) < vec3f(1e-6));
        let planes = (select(vec3f(-1.0), vec3f(1.0), d > vec3f(0.0)) - local) / d;
        t = min(min(planes.x, planes.y), planes.z);
    } else {
        let a = max(dot(dir, dir), 1e-12);
        let b = dot(local, dir);
        let c = dot(local, local) - 1.0;
        t = (-b + sqrt(max(b * b - a * c, 0.0))) / a;
    }
    return local + dir * max(t, 0.0);
}

// What the probes reaching a surface send it: the light it scatters, by its normal `n`, the light
// along its mirror direction blurred by its roughness, both averaged over the probes by weight,
// and how much of that there is against the sky, the largest weight (0 outside every probe). A
// probe without a capture sends its colour both ways, weighed by its alpha.
struct Around {
    diffuse: vec3f,
    specular: vec3f,
    coverage: f32,
}

fn probes_around(position: vec3f, n: vec3f, mirror: vec3f, roughness: f32) -> Around {
    var around = Around(vec3f(0.0), vec3f(0.0), 0.0);
    var total = 0.0;
    var found = 0u;
    for (var i = 0u; i < view.probe_count && found < PROBES_PER_PIXEL; i++) {
        let p = probes[i];
        let back = vec4f(-p.rotation.xyz, p.rotation.w);
        let local = turned(back, position - p.centre.xyz) / p.extent.xyz;
        var weight = probe_weight(p, local);
        if weight <= 0.0 {
            continue;
        }
        found += 1u;
        var diffuse = p.color.rgb;
        var specular = p.color.rgb;
        if p.faces.x == NO_PROBE_LAYER {
            weight *= p.color.a;
        } else {
            diffuse = probe_irradiance(p.faces.x, n);
            let exit = probe_exit(p, local, turned(back, mirror) / p.extent.xyz);
            let seen = turned(p.rotation, exit * p.extent.xyz);
            specular = probe_radiance(p.faces.x, seen, roughness * f32(PROBE_MIPS - 1u));
        }
        around.diffuse += diffuse * (weight * p.extent.w);
        around.specular += specular * (weight * p.extent.w);
        total += weight;
        around.coverage = max(around.coverage, weight);
    }
    if total > 0.0 {
        around.diffuse /= total;
        around.specular /= total;
    }
    return around;
}
"#;

/// The environment a surface reflects, which the lighting pass adds to every surface and the
/// reflection pass replaces where it finds something on screen: one copy for both.
const ENVIRONMENT: &str = r#"// The share of the environment a surface reflects towards the eye: the specular half of its
// BRDF integrated over the hemisphere, for a reflectance `f0` head on. Karis's analytic fit of that
// integral for mobile, so there is no table to bake or bind. A smooth surface reflects f0 head on
// and nearly all of it at a grazing angle; a rough one less at a grazing angle.
fn environment_brdf(f0: vec3f, roughness: f32, nv: f32) -> vec3f {
    let r = roughness * vec4f(-1.0, -0.0275, -0.572, 0.022) + vec4f(1.0, 0.0425, 1.04, -0.04);
    let a = min(r.x * r.x, exp2(-9.28 * nv)) * r.x + r.y;
    let ab = vec2f(-1.04, 1.04) * a + r.zw;
    return f0 * ab.x + ab.y;
}

// The light the sky sends a surface along its mirror direction, at the radiance the sky is drawn
// with. The sky is a function of direction, so it needs no capture. A mirror sees the sky itself,
// which is exact where the prefiltered copy is a few texels a face, and a rough surface sees it
// blurred: the roughness is a place along the mip chain, whose first mip stands for a roughness of
// one mip's share and whose last for 1. Below the first mip the sky itself is mixed in, so the blur
// grows with the roughness from a mirror on and never steps. That blur is the lobe already, so it
// is read along the mirror direction.
fn sky_environment(mirror: vec3f, roughness: f32) -> vec3f {
    let level = roughness * f32(SKY_MIPS);
    var sky = sky_radiance(mirror, level - 1.0);
    if level < 1.0 {
        sky = mix(sky_colour(mirror), sky, level);
    }
    return sky;
}

// The light the environment sends a surface at `position` along its mirror direction: the sky's,
// and where the surface stands in a probe, what the probe measured around it, which the sky cannot
// know, mixed by how much of it there is.
fn environment(position: vec3f, mirror: vec3f, roughness: f32) -> vec3f {
    let around = probes_around(position, mirror, mirror, roughness);
    return mix(sky_environment(mirror, roughness), around.specular, around.coverage);
}
"#;

/// The light a surface takes from what is around it, by one rule for the lighting pass's opaque
/// surfaces and the forward pass's see-through ones. It needs `indirect` and the environment.
const ENVIRONMENT_LIGHT: &str = r#"// The light of everything around a surface at `position`, facing `n`, seen along `v`
// towards the eye. The probes the surface stands in have measured what is around it, which the
// sky's terms cannot know: theirs replace the sky's, mixed by how much of them there is. That light
// splits as direct light does: what the surface reflects along its mirror direction, and what it
// does not reflect scattered, which a metal does not do.
fn environment_light(
    position: vec3f,
    n: vec3f,
    v: vec3f,
    albedo: vec3f,
    metallic: f32,
    roughness: f32,
) -> vec3f {
    let mirror = reflect(-v, n);
    let probe = probes_around(position, n, mirror, roughness);
    let around = mix(indirect(n), probe.diffuse, probe.coverage);
    let f0 = mix(vec3f(0.04), albedo, metallic);
    let reflects = environment_brdf(f0, roughness, max(dot(n, v), 0.0));
    let sky = sky_environment(mirror, roughness);
    let specular = reflects * mix(sky, probe.specular, probe.coverage);
    let diffuse = albedo * around * (1.0 - reflects) * (1.0 - metallic);
    return diffuse + specular;
}
"#;

const PROBE_AT_10: &str = r#"@group(0) @binding(10) var<storage, read> probes: array<Probe>;
"#;

const PROBE_AT_14: &str = r#"@group(0) @binding(14) var<storage, read> probes: array<Probe>;
"#;

// The probe array's binding in the reflection pass, after the probes'.
const PROBE_CUBE_AT_10: &str = r#"@group(0) @binding(10) var probe_cube: texture_2d_array<f32>;
"#;

/// The probe array at `binding`.
fn probe_cube(binding: usize) -> String {
    format!("@group(0) @binding({binding}) var probe_cube: texture_2d_array<f32>;\n")
}

const SKY_AT_8: &str = r#"@group(0) @binding(8) var sky_cube: texture_2d_array<f32>;
"#;

const SKY_AT_9: &str = r#"@group(0) @binding(9) var sky_cube: texture_2d_array<f32>;
"#;

const SKY_AT_13: &str = r#"@group(0) @binding(13) var sky_cube: texture_2d_array<f32>;
"#;

const UNSHADOWED: &str = r#"
fn light_visibility(position: vec3f, n: vec3f) -> f32 {
    return 1.0;
}

// A view with no shadow map bound has one cascade and no fade, which is what the debug view then
// shows.
fn cascade_of(position: vec3f) -> Cascade {
    return Cascade(0u, 0.0);
}
"#;

/// The four cascade maps, at the bindings the lighting and forward passes give them.
const SCENE_SHADOW_MAPS: &str = r#"
@group(0) @binding(9) var scene_shadow_map: texture_depth_2d;
@group(0) @binding(10) var scene_shadow_map_c1: texture_depth_2d;
@group(0) @binding(11) var scene_shadow_map_c2: texture_depth_2d;
@group(0) @binding(12) var scene_shadow_map_c3: texture_depth_2d;
"#;

/// Reading those maps: `cascade_of`, the cascade test, and the visibility a surface takes from it.
/// No declarations, so a pass can put the maps wherever its own bindings leave room.
const CASCADE_BODIES: &str = r#"
// The share of the sun reaching `position`: a bilinear-weighted 4 x 4 filter of
// the shadow map, mixed by the effect's strength so a low strength only darkens.
//
// The bias has to grow where the surface grazes the light, or the surface shadows itself in stripes;
// `scene_shadow_from_world`'s third row is linear in world space, so one world unit of offset along
// it is `length` of the row, and the offset a texel needs is divided by the cosine.
// One cascade's shadow test: `index` picks which of the four maps and their parameters, and the map
// is the one that index was fitted to, so a pixel past a split is never tested with a transform that
// does not cover it. A point the map does not hold has no answer here, which is -1.
fn cascade_visibility(position: vec3f, n: vec3f, index: u32) -> f32 {
    var settings = view.scene_shadow_c3;
    var m = view.scene_shadow_c3_from_world;
    if index == 0u {
        settings = view.scene_shadow;
        m = view.scene_shadow_from_world;
    } else if index == 1u {
        settings = view.scene_shadow_far;
        m = view.scene_shadow_far_from_world;
    } else if index == 2u {
        settings = view.scene_shadow_c2;
        m = view.scene_shadow_c2_from_world;
    }
    let strength = clamp(settings.x, 0.0, 1.0);
    if strength <= 0.0 {
        return 1.0;
    }

    let gradient = vec3f(m[0].z, m[1].z, m[2].z);
    let depth_per_meter = length(gradient);
    if depth_per_meter <= 0.0 {
        return 1.0;
    }
    // Depth grows away from the light, so the gradient is the way the light travels.
    let away = gradient / depth_per_meter;
    let texel = settings.z;
    // Held above a twentieth, not higher: nothing constant is added to the bias, so a higher
    // floor leaves the last degrees before the light's horizon shadowing themselves.
    let cosine = clamp(abs(dot(n, away)), 0.05, 1.0);
    let bias = (settings.w + 2.0 * texel / cosine) * depth_per_meter;
    let p = m * vec4f(position + 1.5 * texel * n, 1.0);
    let uv = vec2f(p.x * 0.5 + 0.5, 0.5 - p.y * 0.5);
    if any(uv < vec2f(0.0)) || any(uv >= vec2f(1.0)) {
        return -1.0;
    }
    var size = vec2i(textureDimensions(scene_shadow_map));
    if index == 1u {
        size = vec2i(textureDimensions(scene_shadow_map_c1));
    } else if index == 2u {
        size = vec2i(textureDimensions(scene_shadow_map_c2));
    } else if index == 3u {
        size = vec2i(textureDimensions(scene_shadow_map_c3));
    }
    let f = uv * vec2f(size) - 0.5;
    let base = vec2i(floor(f)) - 1;
    let t = fract(f);
    var wx = array<f32, 4>(1.0 - t.x, 1.0, 1.0, t.x);
    var wy = array<f32, 4>(1.0 - t.y, 1.0, 1.0, t.y);
    var lit = 0.0;
    for (var y = 0; y < 4; y++) {
        for (var x = 0; x < 4; x++) {
            let texel_at = clamp(base + vec2i(x, y), vec2i(0), size - 1);
            var caster = textureLoad(scene_shadow_map, texel_at, 0);
            if index == 1u {
                caster = textureLoad(scene_shadow_map_c1, texel_at, 0);
            } else if index == 2u {
                caster = textureLoad(scene_shadow_map_c2, texel_at, 0);
            } else if index == 3u {
                caster = textureLoad(scene_shadow_map_c3, texel_at, 0);
            }
            if caster >= 1.0 || p.z <= caster + bias {
                lit += wx[x] * wy[y];
            }
        }
    }
    return mix(1.0, lit / 9.0, strength);
}

// The share of the sun reaching `position`: the cascade whose range holds the
// pixel, which is the one fitted to that distance and so the sharpest that reaches it.
// Which cascade shades a point, by its distance from the eye, and where in the last share of that
// cascade's range it sits: 0 nowhere near the next one, rising to 1 at the split.
fn cascade_of(position: vec3f) -> Cascade {
    if view.scene_shadow_split.x <= 0.0 {
        return Cascade(0u, 0.0);
    }
    let from_eye = length(position - view.eye.xyz);
    var index = 3u;
    var starts = view.scene_shadow_split.z;
    if from_eye <= view.scene_shadow_split.x {
        index = 0u;
        starts = 0.0;
    } else if from_eye <= view.scene_shadow_split.y {
        index = 1u;
        starts = view.scene_shadow_split.x;
    } else if from_eye <= view.scene_shadow_split.z {
        index = 2u;
        starts = view.scene_shadow_split.y;
    }
    // The last share of a cascade's range -- `scene_shadow.y` of its own length -- fades into the
    // next one.
    var ends = view.scene_shadow_split.x;
    if index == 1u {
        ends = view.scene_shadow_split.y;
    } else if index == 2u {
        ends = view.scene_shadow_split.z;
    }
    let share = clamp(view.scene_shadow.y, 0.0, 0.9);
    if index >= 3u || share <= 0.0 {
        return Cascade(index, 0.0);
    }
    let band = ends - (ends - starts) * share;
    return Cascade(
        index,
        clamp((from_eye - band) / max(ends - band, 0.0001), 0.0, 1.0),
    );
}

// The share of the sun reaching `position`. Shadows end where the sun sets them to: over the last
// share of the range it names they fade out, and past it nothing is tested, though the last
// cascade's map reaches further than the range it was fitted to.
fn light_visibility(position: vec3f, n: vec3f) -> f32 {
    let range = view.scene_shadow_split.w;
    // A fade of nothing ends the shadows at the range without a ramp.
    let left = (range - length(position - view.eye.xyz)) / max(view.sun_colour.w * range, 1e-6);
    // Written this way round so a view with no range, where the division has no answer, is lit.
    if !(left > 0.0) {
        return 1.0;
    }
    return mix(1.0, cascaded_visibility(position, n), min(left, 1.0));
}

fn cascaded_visibility(position: vec3f, n: vec3f) -> f32 {
    let chosen = cascade_of(position);
    // A point its own cascade's map does not hold is answered by the next one that holds it, and
    // is lit only when none does.
    var index = chosen.index;
    var own = cascade_visibility(position, n, index);
    while own < 0.0 && index < 3u {
        index++;
        own = cascade_visibility(position, n, index);
    }
    if own < 0.0 {
        return 1.0;
    }
    if chosen.fade <= 0.0 || index >= 3u {
        return own;
    }
    let next = cascade_visibility(position, n, index + 1u);
    if next < 0.0 {
        return own;
    }
    return mix(own, next, chosen.fade);
}
"#;

// sRGB transfer functions: the frame output holds encoded values.
const SRGB: &str = r#"
fn srgb_to_linear(c: vec3f) -> vec3f {
    return select(pow((c + 0.055) / 1.055, vec3f(2.4)), c / 12.92, c <= vec3f(0.04045));
}

fn linear_to_srgb(c: vec3f) -> vec3f {
    return select(1.055 * pow(c, vec3f(1.0 / 2.4)) - 0.055, c * 12.92, c <= vec3f(0.0031308));
}
"#;

const FULLSCREEN: &str = r#"
@vertex
fn fullscreen(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
    let uv = vec2f(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4f(uv * 2.0 - 1.0, 0.0, 1.0);
}
"#;

const EXPOSURE_MEASURE: &str = r#"
@group(0) @binding(0) var hdr: texture_2d<f32>;
// The view's eye adaptation: words 2 and 3 are where the frame's sum collects, a 64-bit count of
// 1/256 stops.
@group(0) @binding(1) var<storage, read_write> adapted: array<atomic<u32>>;

var<workgroup> tile_sum: atomic<u32>;

// One workgroup per 64 x 64 tile, each invocation summing the log2 luminance of 16 of its pixels
// in 1/256 stops above -14, so every term is positive; the group's sum then joins the frame's.
// The luminance is held between 1e-4, so a black pixel is not minus infinity, and the largest
// half float, so a pixel the image cannot hold (infinite, or not a number) cannot spoil the sum.
// Workgroup memory is a single word: naga gives every array type a stride, which Vulkan forbids in
// workgroup memory.
@compute @workgroup_size(16, 16, 1)
fn main(
    @builtin(workgroup_id) tile: vec3u,
    @builtin(local_invocation_id) local: vec3u,
    @builtin(local_invocation_index) i: u32,
) {
    if i == 0u {
        atomicStore(&tile_sum, 0u);
    }
    workgroupBarrier();
    let size = textureDimensions(hdr);
    let origin = tile.xy * 64u;
    var sum = 0.0;
    for (var y = 0u; y < 4u; y++) {
        for (var x = 0u; x < 4u; x++) {
            let p = origin + local.xy + vec2u(x, y) * 16u;
            if all(p < size) {
                let l = luminance(textureLoad(hdr, p, 0).rgb);
                sum += log2(select(1e-4, min(l, 65504.0), l > 1e-4)) + 14.0;
            }
        }
    }
    atomicAdd(&tile_sum, u32(round(sum * 256.0)));
    workgroupBarrier();
    if i == 0u {
        let add = atomicLoad(&tile_sum);
        let low = atomicAdd(&adapted[2], add);
        if low > 0xffffffffu - add {
            atomicAdd(&adapted[3], 1u);
        }
    }
}
"#;

const EXPOSURE_ADAPT: &str = r#"
@group(0) @binding(0) var<uniform> post: PostFx;
@group(0) @binding(1) var hdr: texture_2d<f32>;
// The view's eye adaptation: its exposure in EV, as bits; 1 once a frame has been measured; and
// the frame's sum of log2 luminance, which this pass empties for the next frame.
@group(0) @binding(2) var<storage, read_write> adapted: array<u32>;

// The frame's mean log2 luminance, and the exposure that puts middle grey (0.18) on it is the
// target. The adapted exposure steps towards it, or starts there on the view's first measured
// frame.
@compute @workgroup_size(1, 1, 1)
fn main() {
    let size = textureDimensions(hdr);
    let sum = (f32(adapted[3]) * 4294967296.0 + f32(adapted[2])) / 256.0;
    let mean = sum / f32(size.x * size.y) - 14.0;
    let goal = clamp(log2(0.18) - mean, post.adaptation.x, post.adaptation.y);
    var ev = bitcast<f32>(adapted[0]);
    if adapted[1] == 0u {
        ev = goal;
    }
    // An exponential approach, at the speed of the way it travels: the exposure falls while the
    // scene got brighter and rises while it got darker.
    let rate = select(post.adaptation.z, post.adaptation.w, goal > ev);
    ev += (goal - ev) * (1.0 - exp(-max(rate, 0.0)));
    adapted[0] = bitcast<u32>(ev);
    adapted[1] = 1u;
    adapted[2] = 0u;
    adapted[3] = 0u;
}
"#;

const SSR: &str = r#"
@group(0) @binding(0) var<uniform> view: View;
@group(0) @binding(1) var<uniform> post: PostFx;
@group(0) @binding(2) var scene_depth: texture_depth_2d;
@group(0) @binding(3) var normal_rough: texture_2d<f32>;
@group(0) @binding(4) var albedo_metal: texture_2d<f32>;
@group(0) @binding(5) var lit: texture_2d<f32>;
@group(0) @binding(6) var reflected: texture_storage_2d<rgba16float, write>;
@group(0) @binding(7) var<storage, read> lights: array<Light>;
@group(0) @binding(9) var<storage, read> probes: array<Probe>;

const SSR_STEPS: u32 = 24u;
// How many times the stretch between two steps is halved once the ray has gone behind something.
const SSR_REFINEMENTS: u32 = 5u;
// How thick a surface is taken to be, in meters: the depth buffer holds its front and nothing of
// what is behind it, so a ray that goes behind it by less than this has met it.
// shortcut: one thickness for every surface, a setting when a scene's scale needs another.
const SSR_THICKNESS: f32 = 0.25;

// A cheap integer hash: the pixel and the frame number seed this sample's direction, so successive
// frames explore different parts of the lobe and their average is the reflection.
fn noise(u: u32) -> u32 {
    var x = u * 747796405u + 2891336453u;
    x = ((x >> ((x >> 28u) + 4u)) ^ x) * 277803737u;
    return (x >> 22u) ^ x;
}

fn noise2(seed: u32) -> vec2f {
    return vec2f(
        f32(noise(seed)) * (1.0 / 4294967296.0),
        f32(noise(seed ^ 0x9e3779b9u)) * (1.0 / 4294967296.0),
    );
}

// A half-vector drawn from the surface's GGX lobe: a smooth surface reflects along the mirror
// direction, a rough one spreads out, which is what the reflection of a rough surface is.
fn ggx_half(n: vec3f, roughness: f32, u: vec2f) -> vec3f {
    let a = max(roughness * roughness, 1e-3);
    let phi = 2.0 * PI * u.x;
    let cos_theta = sqrt(max((1.0 - u.y) / (1.0 + (a * a - 1.0) * u.y), 0.0));
    let sin_theta = sqrt(max(1.0 - cos_theta * cos_theta, 0.0));
    // A tangent frame around the normal, from whichever axis it is least parallel to.
    let up = select(vec3f(0.0, 0.0, 1.0), vec3f(1.0, 0.0, 0.0), abs(n.z) > 0.9);
    let t = normalize(cross(up, n));
    let b = cross(n, t);
    let local = vec3f(sin_theta * cos(phi), sin_theta * sin(phi), cos_theta);
    return normalize(t * local.x + b * local.y + n * local.z);
}

fn world_at(uv: vec2f, z: f32) -> vec3f {
    let h = view.world_from_clip * vec4f(vec2f(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0), z, 1.0);
    return h.xyz / h.w;
}

// Where `p` shows on screen. A point behind the eye shows nowhere: dividing by its negative w would
// mirror it back into the frame, so it is put outside instead.
fn screen_uv(p: vec3f) -> vec2f {
    let c = view.clip_from_world * vec4f(p, 1.0);
    if c.w <= 0.0 {
        return vec2f(-1.0);
    }
    return vec2f(c.x / c.w * 0.5 + 0.5, 0.5 - c.y / c.w * 0.5);
}

// Where a point of the ray stands against what the depth buffer holds at its place on screen.
struct Against {
    uv: vec2f,
    // How far past the surface there the point is along the eye's own ray through it, in meters:
    // negative in front of it.
    behind: f32,
    // 0 off the screen, 1 the sky, 2 a surface.
    kind: u32,
}

fn against(p: vec3f) -> Against {
    var a = Against(screen_uv(p), 0.0, 0u);
    if any(a.uv < vec2f(0.0)) || any(a.uv >= vec2f(1.0)) {
        return a;
    }
    let z = textureLoad(scene_depth, vec2i(a.uv * vec2f(textureDimensions(scene_depth))), 0);
    a.kind = 1u;
    if z > 0.0 {
        a.kind = 2u;
        a.behind = length(p - view.eye.xyz) - length(world_at(a.uv, z) - view.eye.xyz);
    }
    return a;
}

fn lit_texel(p: vec2i) -> vec3f {
    let size = vec2i(textureDimensions(lit));
    return textureLoad(lit, clamp(p, vec2i(0), size - vec2i(1)), 0).rgb;
}

// The lit image where the ray landed, which is between texels: a bilinear fetch, made of four loads.
fn fetch_lit(uv: vec2f) -> vec3f {
    let f = uv * vec2f(textureDimensions(lit)) - vec2f(0.5);
    let base = vec2i(floor(f));
    let t = fract(f);
    let top = mix(lit_texel(base), lit_texel(base + vec2i(1, 0)), t.x);
    let bottom = mix(lit_texel(base + vec2i(0, 1)), lit_texel(base + vec2i(1, 1)), t.x);
    return mix(top, bottom, t.y);
}

// Screen-space reflections: march the reflected view ray through the depth buffer and take what it
// hits, where it hits it: the step that goes behind a surface is narrowed down to the crossing.
// What a hit shows replaces the environment the lighting pass reflected there, by how confident
// the hit is, so the pass writes the difference: the hit less the environment, times the share
// the surface reflects and the confidence. A ray that leaves the screen, or finds nothing within
// its reach, changes nothing. The alpha says the pixel was marched, so a miss is averaged over
// frames with the hits around it. The reflections view shows what a surface reflects on its own,
// so there the pass writes the environment as well, before ambient occlusion.
@compute @workgroup_size(8, 8)
fn ssr(@builtin(global_invocation_id) gid: vec3u) {
    let size = textureDimensions(scene_depth);
    if gid.x >= size.x || gid.y >= size.y {
        return;
    }
    let uv = (vec2f(gid.xy) + vec2f(0.5)) / vec2f(size);
    let strength = post.reflections.x;
    let z = textureLoad(scene_depth, gid.xy, 0);
    let rough = textureLoad(normal_rough, gid.xy, 0).a;
    // The sky reflects nothing.
    if z <= 0.0 {
        textureStore(reflected, gid.xy, vec4f(0.0, 0.0, 0.0, 0.0));
        return;
    }
    let position = world_at(uv, z);
    let n = normalize(textureLoad(normal_rough, gid.xy, 0).xyz);
    let v = normalize(position - view.eye.xyz);
    // The share of the environment the surface reflects, as the lighting pass weighs it.
    // shortcut: the albedo is the one before decals repaint the surface, and the environment the
    // one before ambient occlusion, so a confident hit on a decal or under occlusion lands off by
    // what they change; read both here once the occlusion has a target of its own.
    let am = textureLoad(albedo_metal, gid.xy, 0);
    let f0 = mix(vec3f(0.04), am.rgb, am.a);
    let reflects = environment_brdf(f0, rough, clamp(dot(-v, n), 0.0, 1.0));
    var shown = vec3f(0.0);
    if view.counts.z == 6u {
        shown = reflects * environment(position, reflect(v, n), rough);
    }
    // A surface rougher than the limit, or no reflections asked for: nothing to march.
    if strength <= 0.0 || rough > post.reflections.z {
        textureStore(reflected, gid.xy, vec4f(shown, 0.0));
        return;
    }
    // One sample of the GGX lobe per pixel per frame, seeded by where the pixel is and which frame
    // this is: the temporal resolve averages the frames into the lobe's reflection.
    let seed = noise(gid.x * 1973u + gid.y * 9277u + u32(post.lens.w) * 26699u);
    let u = noise2(seed);
    // With no frames to average, one sample of the lobe is noise that never settles: the ray then
    // follows the mirror direction, the same one every frame. A sample that dips below the surface
    // does too.
    var ray = reflect(v, n);
    if post.lens.w > 0.0 {
        let sampled = reflect(v, ggx_half(n, rough, u));
        if dot(sampled, n) > 0.0 {
            ray = sampled;
        }
    }
    let reach = post.reflections.y;
    let stride = reach / f32(SSR_STEPS);
    var hit = vec3f(0.0);
    var found = false;
    var travelled = 0.0;
    // What one pixel spans at the surface, in meters. The ray starts that far off the surface:
    // the depth buffer holds one depth a pixel, so a point nearer the surface than a pixel's span
    // cannot be told from one behind it.
    let pixel = length(position - view.eye.xyz) / view.viewport.z;
    let origin = position + n * pixel;
    // While frames average, each pixel starts at a different point of the first step every frame,
    // so what a step is too long to see is found by another frame's. With nothing to average
    // every pixel takes the same steps: a still reflection then carries no grain, and an object
    // thinner than a step is stepped over along whole bands of the reflector.
    var offset = 0.5;
    if post.lens.w > 0.0 {
        offset = u.x;
    }
    // The last place the ray was in front of what the depth buffer holds, and whether it still is.
    var before = 0.0;
    var in_front = true;
    for (var i = 1u; i <= SSR_STEPS; i++) {
        // Even steps in world space: a fixed count covering the whole reach.
        let t = stride * (f32(i) - 1.0 + offset);
        let step = against(origin + ray * t);
        if step.kind == 0u {
            break;
        }
        if step.kind == 1u || step.behind <= 0.0 {
            before = t;
            in_front = true;
            continue;
        }
        // Behind something it was already behind a step ago: it says nothing new.
        if !in_front {
            continue;
        }
        in_front = false;
        // The ray went behind something between `before` and here. Halving that stretch finds
        // where: the last point in front and the first behind, a 32nd of a step apart.
        var front = before;
        var back = t;
        var at = step;
        for (var r = 0u; r < SSR_REFINEMENTS; r++) {
            let middle = (front + back) * 0.5;
            let m = against(origin + ray * middle);
            if m.kind == 2u && m.behind > 0.0 {
                back = middle;
                at = m;
            } else {
                front = middle;
            }
        }
        // A ray that crossed the surface's front is behind it there by no more than the stretch
        // it was narrowed to, and one that came in past the surface's edge is behind it by
        // however far it passes: within the surface's thickness it has met it too. Further
        // behind than that it went behind something nearer the eye, which says nothing about
        // what the ray meets, and the march goes on.
        if at.behind < SSR_THICKNESS + (back - front) {
            hit = fetch_lit(at.uv);
            found = true;
            travelled = back;
            break;
        }
    }
    if !found {
        textureStore(reflected, gid.xy, vec4f(shown, 1.0));
        return;
    }
    // How far the hit can be trusted: less the further the ray went, nothing at its reach, where a
    // ray that went further finds nothing and shows the environment; and less over the last quarter
    // of the roughness below the limit, nothing at the limit, where the march stops.
    let limit = post.reflections.z;
    let fade = clamp((limit - rough) / max(limit * 0.25, 1e-4), 0.0, 1.0);
    let confidence = strength * fade * (1.0 - clamp(travelled / reach, 0.0, 1.0));
    let replaced = hit - environment(position, reflect(v, n), rough);
    textureStore(reflected, gid.xy, vec4f(shown + confidence * reflects * replaced, 1.0));
}
"#;

const SSR_ADD: &str = r#"
@group(0) @binding(0) var lit: texture_2d<f32>;
@group(0) @binding(1) var reflected: texture_2d<f32>;
@group(0) @binding(2) var combined: texture_storage_2d<rgba16float, write>;

// What the reflection pass puts in the environment's place, added to what the pixel already shows:
// a difference, so it darkens where the hit is darker than the environment.
@compute @workgroup_size(8, 8)
fn ssr_add(@builtin(global_invocation_id) gid: vec3u) {
    let size = textureDimensions(combined);
    if gid.x >= size.x || gid.y >= size.y {
        return;
    }
    // The alpha is kept: it is 0 on the sky, which is how the lens flare finds the sun uncovered.
    let base = textureLoad(lit, gid.xy, 0);
    let found = textureLoad(reflected, gid.xy, 0);
    textureStore(combined, gid.xy, vec4f(base.rgb + found.rgb, base.a));
}
"#;

/// What every pass that reprojects with the velocity buffer shares.
const MOTION: &str = r#"
// How far a surface moved since the previous frame, in pixels of an image `size` big. The velocity
// buffer holds that motion in NDC, whose y points up where a pixel's points down, and whose whole
// width is two units: the pixel this one's surface was at is this pixel minus the result.
fn motion_pixels(ndc: vec2f, size: vec2f) -> vec2f {
    return vec2f(ndc.x, -ndc.y) * size * 0.5;
}

// How much a pixel that moved `pixels` in one frame trusts where it came from: wholly up to a
// fiftieth of the view's height, not at all past a fifth of it, which is 22 and 216 pixels at 1080
// rows. A pan moves every pixel a few dozen pixels a frame and has to keep its history; what a
// wrong reprojection brings in is for the consumer's neighbourhood clamp to keep out.
fn motion_trust(pixels: vec2f, size: vec2f) -> f32 {
    return 1.0 - clamp((length(pixels) / size.y - 0.02) / 0.18, 0.0, 1.0);
}
"#;

const SSR_RESOLVE: &str = r#"
@group(0) @binding(0) var<uniform> view: View;
@group(0) @binding(1) var<uniform> post: PostFx;
@group(0) @binding(2) var velocity: texture_2d<f32>;
@group(0) @binding(3) var sample_now: texture_2d<f32>;
@group(0) @binding(4) var history: texture_2d<f32>;
@group(0) @binding(5) var resolved: texture_storage_2d<rgba16float, write>;
@group(0) @binding(6) var scene_depth: texture_depth_2d;
@group(0) @binding(7) var normal_rough: texture_2d<f32>;

// One sample per frame is noise; the frames together are the reflection. The last frame's value is
// taken where this pixel's surface was, which the velocity buffer gives, and loses its weight as
// that motion grows past what a pan gives. A still reflector keeps its place in the history while
// what it reflects moves on, so the history is also held to what this frame's neighbourhood
// shows: the image of something that has left is not among it. Where there is no history to use,
// a rough surface's sample is mixed with its neighbours' on the same surface, so a pixel that has
// just come into view is not left at one sample of noise.
@compute @workgroup_size(8, 8)
fn ssr_resolve(@builtin(global_invocation_id) gid: vec3u) {
    let size = textureDimensions(resolved);
    if gid.x >= size.x || gid.y >= size.y {
        return;
    }
    let now = textureLoad(sample_now, gid.xy, 0);
    // A pixel the reflection pass did not march, the sky or a surface rougher than the limit, has
    // no reflection to keep: its alpha is zero.
    if now.a <= 0.0 {
        textureStore(resolved, gid.xy, now);
        return;
    }
    let motion = motion_pixels(textureLoad(velocity, gid.xy, 0).xy, vec2f(size));
    // Where this pixel's surface was last frame: the reflection there is the one to keep. How
    // much of it this pixel has: none where the surface came in from outside the frame, where it
    // moved too far, or in the frame that starts the history.
    let previous = vec2i(floor(vec2f(gid.xy) + vec2f(0.5) - motion));
    var held = 0.0;
    if all(previous >= vec2i(0)) && all(previous < vec2i(size)) && post.reflections.w > 0.0 {
        held = motion_trust(motion, vec2f(size));
    }
    // What this frame allows the last one to be: the reflections of its own 3 x 3
    // neighbourhood, channel by channel. They are differences from the environment, negative
    // where a hit is darker, and the bounds are their least and greatest, signs and all. A
    // neighbour that was not marched says nothing about it. Where the history
    // is not all there, the same neighbours stand in for it: those on this pixel's own surface,
    // about as far from the eye and facing about the same way, are other samples of the
    // reflection this pixel has one sample of.
    let depth = textureLoad(scene_depth, gid.xy, 0);
    let surface = textureLoad(normal_rough, gid.xy, 0);
    var low = now;
    var high = now;
    var sum = now;
    var weight = 1.0;
    for (var y = -1; y <= 1; y++) {
        for (var x = -1; x <= 1; x++) {
            let p = clamp(vec2i(gid.xy) + vec2i(x, y), vec2i(0), vec2i(size) - vec2i(1));
            let c = textureLoad(sample_now, p, 0);
            if c.a <= 0.0 || (x == 0 && y == 0) {
                continue;
            }
            low = min(low, c);
            high = max(high, c);
            if held < 1.0 {
                // Depth is the near plane over the distance, so its ratio is the distances': a
                // neighbour a tenth nearer or further is another surface.
                let apart = abs(textureLoad(scene_depth, p, 0) / depth - 1.0);
                let normal = normalize(textureLoad(normal_rough, p, 0).xyz);
                let facing = max(dot(normal, normalize(surface.xyz)), 0.0);
                let same = clamp(1.0 - apart * 10.0, 0.0, 1.0) * pow(facing, 16.0);
                sum += c * same;
                weight += same;
            }
        }
    }
    // A mirror's neighbours show other things, not other samples: the filter opens with the lobe.
    let filtered = mix(now, sum / weight, (1.0 - held) * clamp(surface.a * 4.0, 0.0, 1.0));
    var kept = filtered;
    if held > 0.0 {
        let past = clamp(textureLoad(history, previous, 0), low, high);
        kept = mix(filtered, past, held * post.reflections.w);
    }
    textureStore(resolved, gid.xy, kept);
}
"#;

const TAA: &str = r#"
@group(0) @binding(0) var<uniform> view: View;
@group(0) @binding(1) var<uniform> post: PostFx;
@group(0) @binding(2) var velocity: texture_2d<f32>;
@group(0) @binding(3) var current: texture_2d<f32>;
@group(0) @binding(4) var history: texture_2d<f32>;
@group(0) @binding(5) var resolved: texture_storage_2d<rgba16float, write>;
@group(0) @binding(6) var scene_depth: texture_depth_2d;

fn fetch(view: texture_2d<f32>, uv: vec2f) -> vec3f {
    let size = vec2i(textureDimensions(view));
    let p = clamp(vec2i(uv * vec2f(size) - vec2f(0.5)), vec2i(0), size - vec2i(1));
    return textureLoad(view, p, 0).rgb;
}

// Bilinear fetch of the previous frame, so a reprojection that lands between texels does not step.
fn fetch_bilinear(uv: vec2f) -> vec3f {
    let size = vec2f(textureDimensions(history));
    let f = uv * size - vec2f(0.5);
    let base = vec2i(floor(f));
    let t = fract(f);
    let last = vec2i(size) - vec2i(1);
    let a = textureLoad(history, clamp(base, vec2i(0), last), 0).rgb;
    let b = textureLoad(history, clamp(base + vec2i(1, 0), vec2i(0), last), 0).rgb;
    let c = textureLoad(history, clamp(base + vec2i(0, 1), vec2i(0), last), 0).rgb;
    let d = textureLoad(history, clamp(base + vec2i(1, 1), vec2i(0), last), 0).rgb;
    return mix(mix(a, b, t.x), mix(c, d, t.x), t.y);
}

// Resolves one frame into the history: the previous frame, moved to where this pixel's surface was,
// clamped to what this frame's neighbourhood allows so a wrong reprojection cannot smear a ghost
// across the screen, blended with the new sample.
//
// The history is as large as the image being written. A frame drawn smaller is scaled up here:
// each frame's samples fall in other places of the history's texels, since the jitter moves them,
// and a texel takes each one in by how near its centre the sample was taken, so over the frames
// the history holds detail finer than one frame's texels.
@compute @workgroup_size(8, 8)
fn taa(@builtin(global_invocation_id) gid: vec3u) {
    let size = textureDimensions(resolved);
    if gid.x >= size.x || gid.y >= size.y {
        return;
    }
    let frame = textureDimensions(current);
    let scaled = any(frame != size);
    let uv = (vec2f(gid.xy) + vec2f(0.5)) / vec2f(size);
    // Where this texel's centre lies in the frame, in the frame's texels. A frame as large as the
    // history is taken texel for texel: the jitter moves each sample inside its own texel, and
    // the frames average it out. A smaller frame is read where its samples were taken: the jitter
    // moved the whole image, so the frame's texel `k` holds the scene at `k + 0.5` less the
    // jitter.
    var at = vec2f(gid.xy) + vec2f(0.5);
    if scaled {
        at = (uv + vec2f(view.jitter.x, -view.jitter.y) * 0.5) * vec2f(frame);
    }
    let base = vec2i(floor(at));
    let last = vec2i(frame) - vec2i(1);
    // The frame's sample nearest this texel's centre. Its alpha passes through untouched: it
    // marks the sky for the lens flare.
    let here = clamp(base, vec2i(0), last);
    let sample = textureLoad(current, here, 0);
    // What this frame allows the previous one to be: the 3 x 3 neighbourhood of that sample. The
    // same nine texels say whose motion this pixel follows: the surface nearest the eye among
    // them, since the ramp along a silhouette lies a pixel outside the surface that makes it and
    // has to move with it. Depth is reverse-Z, so the nearest is the largest. And they hold this
    // frame alone at this texel's centre: the four around it, each by how near it is, which is
    // the sample itself where the frame is as large as the history.
    var fresh = vec3f(0.0);
    var low = sample.rgb;
    var high = sample.rgb;
    var nearest = here;
    var nearest_z = textureLoad(scene_depth, here, 0);
    for (var y = -1; y <= 1; y++) {
        for (var x = -1; x <= 1; x++) {
            let p = clamp(base + vec2i(x, y), vec2i(0), last);
            let c = textureLoad(current, p, 0).rgb;
            low = min(low, c);
            high = max(high, c);
            let apart = abs(vec2f(base + vec2i(x, y)) + vec2f(0.5) - at);
            let share = max(1.0 - apart.x, 0.0) * max(1.0 - apart.y, 0.0);
            if share > 0.0 {
                fresh += c * share;
            }
            let z = textureLoad(scene_depth, p, 0);
            if z > nearest_z {
                nearest_z = z;
                nearest = p;
            }
        }
    }
    // History is off for the frame after a camera cut or a resize; `post.motion.z` says so. Such
    // a frame is its own samples, mixed up to the history's size.
    if post.motion.z <= 0.0 {
        textureStore(resolved, gid.xy, vec4f(fresh, sample.a));
        return;
    }
    // Where this pixel's surface was in the previous frame.
    let motion = motion_pixels(textureLoad(velocity, nearest, 0).xy, vec2f(size));
    let past = uv - motion / vec2f(size);
    if any(past < vec2f(0.0)) || any(past >= vec2f(1.0)) {
        textureStore(resolved, gid.xy, vec4f(fresh, sample.a));
        return;
    }
    var previous = clamp(fetch_bilinear(past), low, high);
    let trust = motion_trust(motion, vec2f(size));
    var weight = clamp(post.motion.w, 0.0, 0.95) * trust;
    if scaled {
        // A texel of the history has a sample of its own only in some frames: one in as many as
        // the frame's texel covers of the history's. So the history takes the nearest sample in
        // by how far from this texel's centre it was taken, in the history's texels -- wholly on
        // the centre, a tenth of that one texel away -- and by as much more as the samples are
        // rarer, which keeps the history as long, counted in frames, as it is at full size. What
        // is left where the history cannot be trusted is this frame mixed up to size.
        let texels = vec2f(size) / vec2f(frame);
        let off = (vec2f(here) + vec2f(0.5) - at) * texels;
        let near = exp(-2.29 * dot(off, off));
        let rarer = texels.x * texels.y;
        let taken = (1.0 - pow(clamp(post.motion.w, 0.0, 0.95), rarer)) * near;
        previous = mix(previous, sample.rgb, taken);
        weight = trust;
    }
    textureStore(resolved, gid.xy, vec4f(mix(fresh, previous, weight), sample.a));
}
"#;

const MOTION_BLUR: &str = r#"
@group(0) @binding(0) var<uniform> view: View;
@group(0) @binding(1) var<uniform> post: PostFx;
@group(0) @binding(2) var velocity: texture_2d<f32>;
@group(0) @binding(3) var scene_depth: texture_depth_2d;
@group(0) @binding(4) var source: texture_2d<f32>;
@group(0) @binding(5) var blurred: texture_storage_2d<rgba16float, write>;

// Nine taps along the pixel's motion, weighted toward the middle so the smear fades out instead of
// ending in a hard edge. A tap whose surface is much closer to the eye than this pixel's is the
// foreground crossing the smear, and is skipped rather than dragged over the background.
const MOTION_TAPS: u32 = 9u;

@compute @workgroup_size(8, 8)
fn motion_blur(@builtin(global_invocation_id) gid: vec3u) {
    let size = textureDimensions(scene_depth);
    if gid.x >= size.x || gid.y >= size.y {
        return;
    }
    // The alpha passes through untouched: it marks the sky for the lens flare.
    let alpha = textureLoad(source, gid.xy, 0).a;
    let color = textureLoad(source, gid.xy, 0).rgb;
    let strength = post.motion.x;
    let z = textureLoad(scene_depth, gid.xy, 0);
    if strength <= 0.0 || z <= 0.0 {
        textureStore(blurred, gid.xy, vec4f(color, alpha));
        return;
    }
    // The way this pixel's surface travelled since the last frame, and how much of that the
    // shutter saw.
    let v = motion_pixels(textureLoad(velocity, gid.xy, 0).xy, vec2f(size));
    let length_px = length(v);
    let smear = min(length_px * strength, post.motion.y * f32(size.y));
    if smear < 0.5 {
        textureStore(blurred, gid.xy, vec4f(color, alpha));
        return;
    }
    let step = -v / max(length_px, 1e-4) * (smear / f32(MOTION_TAPS - 1u));
    let limit = (f32(MOTION_TAPS) - 1.0) * 0.5;
    let eye = textureLoad(scene_depth, gid.xy, 0);
    var sum = vec3f(0.0);
    var weight = 0.0;
    for (var i = 0u; i < MOTION_TAPS; i++) {
        let t = f32(i) - limit;
        let p = vec2i(clamp(
            vec2f(gid.xy) + step * t,
            vec2f(0.0),
            vec2f(size) - vec2f(1.0),
        ));
        let tap_depth = textureLoad(scene_depth, p, 0);
        // A tap with no surface, or one behind this pixel, is not part of the smear.
        if tap_depth <= 0.0 || tap_depth > eye {
            continue;
        }
        let w = 1.0 - abs(t) / (limit + 1.0);
        sum += textureLoad(source, p, 0).rgb * w;
        weight += w;
    }
    textureStore(blurred, gid.xy, vec4f(sum / max(weight, 1e-4), alpha));
}
"#;

const DOF: &str = r#"
@group(0) @binding(0) var<uniform> view: View;
@group(0) @binding(1) var<uniform> post: PostFx;
@group(0) @binding(2) var depth: texture_depth_2d;
@group(0) @binding(3) var hdr: texture_2d<f32>;
@group(0) @binding(4) var out: texture_storage_2d<rgba16float, write>;

const TAPS: i32 = 12;

// How blurred a pixel at `distance` meters is, in pixels of blur radius: 0 inside the sharp
// region, growing over the near or the far transition outside it, and the whole radius past either.
fn blur_of(distance: f32) -> f32 {
    let near = (post.dof.x - distance) / max(post.dof.z, 1e-3);
    let far = (distance - post.dof.y) / max(post.dof.w, 1e-3);
    let radius = post.dof_blur.x * f32(textureDimensions(out).y);
    return clamp(max(near, far), 0.0, 1.0) * radius;
}

fn distance_at(p: vec2u) -> f32 {
    let z = textureLoad(depth, p, 0);
    // The far plane (no geometry) is as far as the blur goes.
    if z <= 0.0 {
        return 1e6;
    }
    let size = textureDimensions(depth);
    let ndc = vec2f(
        (f32(p.x) + 0.5) / f32(size.x) * 2.0 - 1.0,
        1.0 - (f32(p.y) + 0.5) / f32(size.y) * 2.0,
    );
    let h = view.world_from_clip * vec4f(ndc, z, 1.0);
    return length(h.xyz / h.w - view.eye.xyz);
}

// A disc blur whose radius is this pixel's circle of confusion, sampled on a golden-angle spiral
// so a dozen taps cover the disc evenly.
@compute @workgroup_size(8, 8, 1)
fn dof(@builtin(global_invocation_id) gid: vec3u) {
    let size = textureDimensions(out);
    if gid.x >= size.x || gid.y >= size.y {
        return;
    }
    let radius = blur_of(distance_at(gid.xy));
    // The alpha passes through untouched: it marks the sky for the lens flare.
    let alpha = textureLoad(hdr, gid.xy, 0).a;
    let centre = textureLoad(hdr, gid.xy, 0).rgb;
    if radius < 0.5 {
        textureStore(out, gid.xy, vec4f(centre, alpha));
        return;
    }
    var sum = centre;
    var weight = 1.0;
    let scale = radius / f32(TAPS);
    for (var i = 0; i < TAPS; i++) {
        let fi = f32(i);
        let angle = fi * 2.39996323;
        let r = sqrt((fi + 0.5) / f32(TAPS)) * radius;
        let offset = vec2i(round(vec2f(cos(angle), sin(angle)) * r));
        let p = vec2i(clamp(vec2i(gid.xy) + offset, vec2i(0), vec2i(size) - vec2i(1)));
        // A tap is only trusted if it is at least as blurry as this pixel: a sharp neighbour would
        // otherwise bleed into the defocused background.
        let tap_radius = blur_of(distance_at(vec2u(p)));
        let w = select(0.0, 1.0, tap_radius >= r || tap_radius >= scale);
        sum += textureLoad(hdr, vec2u(p), 0).rgb * w;
        weight += w;
    }
    textureStore(out, gid.xy, vec4f(sum / max(weight, 1e-4), alpha));
}
"#;

const UPSCALE: &str = r#"
@group(0) @binding(0) var<uniform> view: View;
@group(0) @binding(1) var src: texture_2d<f32>;

// The frame reached the tonemap smaller than the image it goes into, or is to be sharpened. The
// tonemap reads its sources by pixel index, so it has to write at their size; this pass is the seam
// where that size becomes the target's, and the one place a frame is sharpened whatever its size.
// The filter is made of plain loads, so the pass needs no sampler and is the same on both paths.
fn texel(p: vec2i) -> vec3f {
    let size = vec2i(textureDimensions(src));
    return textureLoad(src, vec2u(clamp(p, vec2i(0), size - vec2i(1))), 0).rgb;
}

// Catmull-Rom through four texels: the weights for the ones before and after the span. A bilinear
// filter is the two-tap case of this and leaves a ramp where a cubic reconstructs the edge, which
// is what a frame drawn below the target's size needs.
fn cubic(t: f32) -> vec4f {
    let t2 = t * t;
    let t3 = t2 * t;
    return vec4f(
        -0.5 * t3 + t2 - 0.5 * t,
        1.5 * t3 - 2.5 * t2 + 1.0,
        -1.5 * t3 + 2.0 * t2 + 0.5 * t,
        0.5 * t3 - 0.5 * t2,
    );
}

@fragment
fn upscale(@builtin(position) frag: vec4f) -> @location(0) vec4f {
    let size = vec2f(textureDimensions(src));
    // The pixel's centre, which is what `frag` already is, in the source's own texel grid, and
    // where it falls inside the span between two texels.
    let f = frag.xy * size / view.output.xy - vec2f(0.5);
    let base = vec2i(floor(f));
    let t = fract(f);
    // The texel nearest the pixel's centre.
    let near = vec2i(floor(f + vec2f(0.5)));
    var colour = vec3f(0.0);
    if all(size == view.output.xy) || view.counts.z != 0u {
        // A frame drawn at the target's own size is here only to be sharpened: a pixel is its
        // texel. A debug view shows data, and takes the nearest texel too: a filter would put a
        // value between two that stands for neither.
        colour = texel(near);
    } else {
        let wx = cubic(t.x);
        let wy = cubic(t.y);
        for (var j = 0; j < 4; j++) {
            for (var i = 0; i < 4; i++) {
                let at = base + vec2i(i - 1, j - 1);
                let weight = wx[i] * wy[j];
                colour += texel(at) * weight;
            }
        }
    }
    // Contrast-adaptive sharpening, after the scale-up rather than before the tonemap: the amount
    // is the view's own fourth slot. The correction is limited to a fraction of the local contrast,
    // so a flat area gains nothing and a strong edge gains only so much -- that limit is what keeps
    // a sharpener from ringing, and it is why this is not simply "add the difference". It is the
    // same filter at every render scale, so the image does not change character as the scale
    // crosses one.
    let amount = view.output.w;
    if amount > 0.0 {
        // The nearest texel and the cross around it. The contrast is the spread of those five, not
        // the distance between the filtered colour and the nearest texel: that is zero for a pixel
        // on a texel's centre, which would then never be sharpened.
        let here = texel(near);
        let right = texel(near + vec2i(1, 0));
        let left = texel(near - vec2i(1, 0));
        let down = texel(near + vec2i(0, 1));
        let up = texel(near - vec2i(0, 1));
        let lo = min(here, min(min(left, right), min(up, down)));
        let hi = max(here, max(max(left, right), max(up, down)));
        let limit = (hi - lo) * 0.25;
        let correction = colour * 4.0 - right - left - down - up;
        colour += clamp(correction, -limit, limit) * amount;
    }
    return vec4f(colour, 1.0);
}
"#;

const OVERLAY_DEPTH: &str = r#"
@group(0) @binding(0) var<uniform> view: View;
@group(0) @binding(1) var scene_depth: texture_depth_2d;

// The scene's depth at the size of the image being written, for what is drawn over a frame the
// temporal resolve scaled up: a pass's attachments are one size, and the scene's depth is the
// frame's. Each pixel takes the depth of the frame's texel it lies in, with the jitter still in
// it, as what is drawn over it is projected.
@fragment
fn overlay_depth(@builtin(position) frag: vec4f) -> @builtin(frag_depth) f32 {
    let size = vec2f(textureDimensions(scene_depth));
    let texel = vec2i(frag.xy * size / view.output.xy);
    return textureLoad(scene_depth, clamp(texel, vec2i(0), vec2i(size) - vec2i(1)), 0);
}
"#;

const FXAA: &str = r#"
@group(0) @binding(0) var src: texture_2d<f32>;

// Lottes' FXAA: the luma gradient across the pixel decides the direction of the edge, and the
// colour is blended along it. The fetches land between texels, so they are bilinear, made from
// four loads here: the pass needs no sampler and is the same on both paths.
fn texel(p: vec2i) -> vec3f {
    let size = vec2i(textureDimensions(src));
    return textureLoad(src, vec2u(clamp(p, vec2i(0), size - vec2i(1))), 0).rgb;
}

fn fetch(p: vec2f) -> vec3f {
    let f = p - vec2f(0.5);
    let base = vec2i(floor(f));
    let t = fract(f);
    let top = mix(texel(base), texel(base + vec2i(1, 0)), t.x);
    let bottom = mix(texel(base + vec2i(0, 1)), texel(base + vec2i(1, 1)), t.x);
    return mix(top, bottom, t.y);
}

fn luma(p: vec2f) -> f32 {
    return luminance(fetch(p));
}

@fragment
fn fxaa(@builtin(position) frag: vec4f) -> @location(0) vec4f {
    let p = vec2f(frag.xy);
    let m = luma(p);
    let l_nw = luma(p + vec2f(-1.0, -1.0));
    let l_ne = luma(p + vec2f(1.0, -1.0));
    let l_sw = luma(p + vec2f(-1.0, 1.0));
    let l_se = luma(p + vec2f(1.0, 1.0));
    let lowest = min(m, min(min(l_nw, l_ne), min(l_sw, l_se)));
    let highest = max(m, max(max(l_nw, l_ne), max(l_sw, l_se)));
    // A flat neighbourhood has no edge to smooth.
    if (highest - lowest) < max(0.0312, highest * 0.125) {
        return vec4f(fetch(p), 1.0);
    }
    var dir = vec2f(
        -((l_nw + l_ne) - (l_sw + l_se)),
        (l_nw + l_sw) - (l_ne + l_se),
    );
    let reduce = max((l_nw + l_ne + l_sw + l_se) * 0.125, 0.0078125);
    let scale = 1.0 / (min(abs(dir.x), abs(dir.y)) + reduce);
    dir = clamp(dir * scale, vec2f(-8.0), vec2f(8.0));
    let a = 0.5 * (fetch(p + dir * (1.0 / 3.0 - 0.5)) + fetch(p + dir * (2.0 / 3.0 - 0.5)));
    let b = a * 0.5 + 0.25 * (fetch(p + dir * -0.5) + fetch(p + dir * 0.5));
    let blended = luminance(b);
    // Outside the neighbourhood's range the wider blend overshot: keep the tighter one.
    if (blended < lowest || blended > highest) {
        return vec4f(a, 1.0);
    }
    return vec4f(b, 1.0);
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
@group(0) @binding(8) var<uniform> post: PostFx;
@group(0) @binding(9) var bloom: texture_2d<f32>;
// Where each pixel was in the previous frame, for the motion debug view.
@group(0) @binding(10) var velocity: texture_2d<f32>;
// What each pixel reflects, for the reflection debug view.
@group(0) @binding(11) var reflected: texture_2d<f32>;
// The prefiltered sky, six layers of a mip chain: read with `textureLoad`, so no sampler.
@group(0) @binding(12) var sky_cube: texture_2d_array<f32>;
// The view's adapted exposure in EV, which eye adaptation keeps.
@group(0) @binding(13) var<storage, read> adapted: array<f32>;
// The grading table: N slices of N x N side by side, or one texel when the view applies none.
@group(0) @binding(14) var grading_lut: texture_2d<f32>;

// Narkowicz's ACES filmic fit.
fn aces(x: vec3f) -> vec3f {
    return clamp((x * (2.51 * x + 0.03)) / (x * (2.43 * x + 0.59) + 0.14), vec3f(0.0), vec3f(1.0));
}

// Hable's curve with the constants the neutral tone mapping mode uses.
fn neutral_curve(x: vec3f) -> vec3f {
    let a = 0.2;
    let b = 0.29;
    let c = 0.24;
    let d = 0.272;
    let e = 0.02;
    let f = 0.3;
    return ((x * (a * x + c * b) + d * e) / (x * (a * x + b) + d * f)) - e / f;
}

fn neutral(x: vec3f) -> vec3f {
    let white_scale = vec3f(1.0) / neutral_curve(vec3f(5.3));
    return saturate(neutral_curve(x * white_scale) * white_scale);
}

fn tone_map(x: vec3f, mode: u32) -> vec3f {
    switch mode {
        case 1u: { return neutral(x); }
        case 2u: { return saturate(x); }
        default: { return aces(x); }
    }
}

// One tonal range's colour correction in linear light: saturation about the luma `l`, contrast
// about middle grey, then gamma, gain and offset. `range` holds the first four.
fn correct(c: vec3f, l: f32, range: vec4f, offset: f32) -> vec3f {
    var x = max(mix(vec3f(l), c, range.x), vec3f(0.0));
    x = pow(x * (1.0 / 0.18), vec3f(range.y)) * 0.18;
    x = pow(max(x, vec3f(0.0)), vec3f(1.0 / max(range.z, 1e-4)));
    return x * range.w + offset;
}

// The shadow, midtone and highlight ranges, blended by the luma of the image as it arrives, as
// Flax does. The grade of the whole image is already folded into each range, so it changes what a
// range does and never which range does it.
fn grade(c: vec3f) -> vec3f {
    let l = luminance(c);
    let w_shadows = 1.0 - smoothstep(0.0, max(post.shadows_end.y, 1e-3), l);
    // Kept below 1: a smoothstep between two equal edges is undefined.
    let w_highlights = smoothstep(min(post.highlights_start.y, 1.0 - 1e-3), 1.0, l);
    let w_midtones = max(1.0 - w_shadows - w_highlights, 0.0);
    let shadows = correct(c, l, post.shadows, post.shadows_end.x);
    let midtones = correct(c, l, post.midtones, post.midtones_extra.x);
    let highlights = correct(c, l, post.highlights, post.highlights_start.x);
    return shadows * w_shadows + midtones * w_midtones + highlights * w_highlights;
}

// Slice `slice` of the grading table at `rg`, counted in texels from the centre of its first and
// clamped inside the slice, so its neighbour never bleeds in: a bilinear fetch, made of four loads
// so that it needs no sampler on either path.
fn grading_slice(rg: vec2f, slice: u32, n: u32) -> vec3f {
    let base = vec2u(floor(rg));
    let next = min(base + vec2u(1u), vec2u(n - 1u));
    let t = fract(rg);
    let x = slice * n;
    let a = textureLoad(grading_lut, vec2u(x + base.x, base.y), 0).rgb;
    let b = textureLoad(grading_lut, vec2u(x + next.x, base.y), 0).rgb;
    let c = textureLoad(grading_lut, vec2u(x + base.x, next.y), 0).rgb;
    let d = textureLoad(grading_lut, vec2u(x + next.x, next.y), 0).rgb;
    return mix(mix(a, b, t.x), mix(c, d, t.x), t.y);
}

// The grading table applied to a tone-mapped colour: looked up by the colour encoded for the
// screen, as an image editor makes a table, in the two slices of blue around it and mixed between
// them, then mixed in by the weight.
fn grading_table(c: vec3f) -> vec3f {
    let n = textureDimensions(grading_lut).y;
    if post.grading_lut.x <= 0.0 || n < 2u {
        return c;
    }
    let encoded = linear_to_srgb(saturate(c));
    let at = encoded * f32(n - 1u);
    let slice = min(u32(at.b), n - 2u);
    let looked = mix(
        grading_slice(at.rg, slice, n),
        grading_slice(at.rg, slice + 1u, n),
        at.b - f32(slice),
    );
    return srgb_to_linear(mix(encoded, looked, post.grading_lut.x));
}

fn hash21(p: vec2f) -> f32 {
    return fract(sin(dot(p, vec2f(12.9898, 78.233))) * 43758.5453);
}

// Film grain: noise on an animated grid whose cells are the grain's size across, a share of the
// image's `height` in pixels, faded out where the image is already bright.
fn grain(c: vec3f, px: vec2f, height: f32) -> vec3f {
    if post.artifacts.y <= 0.0 {
        return c;
    }
    let t = post.lens.z * post.artifacts.w;
    let size = max(post.artifacts.z * height, 0.01);
    let n = hash21(floor(px / size) + vec2f(t, -t)) - 0.5;
    return c + n * post.artifacts.y * saturate(1.0 - luminance(c));
}

// Darkens towards the corners: 1 in the middle, `1 - intensity` in the corners.
fn vignette(uv: vec2f) -> f32 {
    let c = uv * (vec2f(1.0) - uv);
    let shape = pow(max(c.x * c.y * 16.0, 0.0), max(post.artifacts.x, 1e-3));
    return mix(1.0, shape, clamp(post.white.w, 0.0, 1.0));
}

fn hash_color(x: u32) -> vec3f {
    var h = x * 747796405u + 2891336453u;
    h = ((h >> ((h >> 28u) + 4u)) ^ h) * 277803737u;
    h = (h >> 22u) ^ h;
    return vec3f(f32(h & 255u), f32((h >> 8u) & 255u), f32((h >> 16u) & 255u)) / 255.0;
}

// The HDR image at `at`, counted in texels from the centre of texel 0 and so between texels: a
// bilinear fetch, made of four loads.
fn hdr_between(at: vec2f) -> vec3f {
    let last = vec2i(textureDimensions(hdr)) - vec2i(1);
    let base = vec2i(floor(at));
    let t = fract(at);
    let a = textureLoad(hdr, vec2u(clamp(base, vec2i(0), last)), 0).rgb;
    let b = textureLoad(hdr, vec2u(clamp(base + vec2i(1, 0), vec2i(0), last)), 0).rgb;
    let c = textureLoad(hdr, vec2u(clamp(base + vec2i(0, 1), vec2i(0), last)), 0).rgb;
    let d = textureLoad(hdr, vec2u(clamp(base + vec2i(1, 1), vec2i(0), last)), 0).rgb;
    return mix(mix(a, b, t.x), mix(c, d, t.x), t.y);
}

// The output holds sRGB-encoded values. Bloom, exposure, grading and the vignette apply to the
// lit view only: a debug view shows data, not a look.
@fragment
fn tonemap(@builtin(position) frag: vec4f) -> @location(0) vec4f {
    let p = vec2u(frag.xy);
    // The size of the image being tonemapped: the frame's, or the target's when the temporal
    // resolve scaled the frame up, which `view.viewport` does not say.
    let size = vec2f(textureDimensions(hdr));
    let here = textureLoad(hdr, p, 0).rgb;
    var color = here;
    // Chromatic aberration: the red and blue channels are read slightly apart, growing with the
    // distance from the middle of the image to the setting's share of its height at its edges. It
    // reads the scene, so it comes before what the lens adds to it.
    if view.counts.z == 0u && post.lens.x > 0.0 {
        let uv = (vec2f(p) + vec2f(0.5)) / size - vec2f(0.5);
        // A fraction of a pixel near the middle, so the fetches are between texels.
        let offset = uv * 2.0 * post.lens.x * size.y;
        color = vec3f(hdr_between(vec2f(p) + offset).r, here.g, hdr_between(vec2f(p) - offset).b);
    }
    // Lens flares: what the sun does inside the glass. Five ghosts are strung along the line from
    // the sun through the middle of the frame, each a soft disc of the sun's own colour on screen,
    // tinted, larger and weaker than the last. Nothing is drawn while the sun is off the frame or
    // covered -- the sky's pixels are the only ones whose alpha is zero, so the sun's own screen
    // spot says whether it can be seen.
    let flare = view.output.z;
    if flare > 0.0 && view.counts.z == 0u && view.sun_direction.w > 0.0 {
        let to_sun = -normalize(view.sun_direction.xyz);
        let far = view.eye.xyz + to_sun * 4096.0;
        let clip = view.clip_from_world * vec4f(far, 1.0);
        if clip.w > 0.0 {
            let sun_uv = vec2f(clip.x, -clip.y) / clip.w * 0.5 + vec2f(0.5);
            if all(sun_uv > vec2f(0.0)) && all(sun_uv < vec2f(1.0)) {
                let spot = textureLoad(hdr, vec2u(sun_uv * size), 0);
                if spot.a < 0.5 {
                    let centre = vec2f(0.5);
                    let uv = (vec2f(p) + vec2f(0.5)) / size;
                    // Distances in frame heights, so a ghost is round whatever the frame's shape.
                    let aspect = vec2f(size.x / size.y, 1.0);
                    var ghosts = 0.0;
                    for (var i = 1u; i <= 5u; i++) {
                        let at = centre + (sun_uv - centre) * (-f32(i) * 0.35);
                        let radius = 0.03 + 0.025 * f32(i);
                        let d = length((uv - at) * aspect);
                        ghosts += (0.5 / f32(i)) * (1.0 - smoothstep(0.6 * radius, radius, d));
                    }
                    color += ghosts * vec3f(0.8, 1.0, 1.2) * flare * spot.rgb;
                }
            }
        }
    }
    // A debug view of the prefiltered sky: the left half is its finest mip and the right half its
    // irradiance, read around each direction as the lighting reads it around a normal. A sky with
    // the sun in frame varies across the left and turns slowly across the right, which is what a
    // lobe widening with the mip produces.
    if view.counts.z == 9u {
        let ndc = vec2f(p) / view.viewport.xy * 2.0 - 1.0;
        // Reverse-Z with an infinite far plane: at z 0 the point is at infinity, so the matrix
        // product already is the direction and its w is 0 -- dividing by it collapses every ray.
        let h = view.world_from_clip * vec4f(ndc.x, -ndc.y, 0.0, 1.0);
        let direction = normalize(h.xyz);
        if ndc.x > 0.0 {
            color = sky_irradiance(direction);
        } else {
            color = sky_radiance(direction, 0.0);
        }
    }
    if view.counts.z == 0u {
        // The eye's adaptation comes before the bloom, which was collected from the adapted
        // scene, and the artist's exposure after it.
        color *= exp2(adapted[0] * post.tone.z);
        if post.bloom.x > 0.0 {
            let half_size = textureDimensions(bloom);
            color += textureLoad(bloom, min(p / 2u, half_size - 1u), 0).rgb * post.bloom.x;
        }
        color *= exp2(post.tone.x);
        // A neutral look is no pass over the image, rather than one that multiplies it by one.
        if post.tone.w != 0.0 {
            color = grade(color * post.white.rgb);
        }
        color = tone_map(color, u32(post.tone.y));
        color = grading_table(color);
        if post.white.w > 0.0 {
            color *= vignette((vec2f(p) + vec2f(0.5)) / size);
        }
        color = grain(color, vec2f(p), size.y);
        // Screen fade, for transitions: everything to black.
        color = mix(color, vec3f(0.0), post.lens.y);
    } else if view.counts.z == 6u {
        // What each pixel reflects, on its own: black is "nothing reflected".
        color = textureLoad(reflected, p, 0).rgb;
    } else if view.counts.z == 5u {
        // Motion: grey is still, red and green are motion to the right and upward. The sky moves
        // with a camera that turns, so this view covers every pixel and not only the ones a
        // triangle hit.
        let v = textureLoad(velocity, p, 0);
        let shown = clamp(v.xy * 8.0, vec2f(-0.5), vec2f(0.5));
        color = vec3f(vec2f(0.5) + shown, 0.5);
    } else {
        color = aces(color);
        // A debug view is never scaled up before this pass, so the G-buffer is this image's size
        // and is read by the same pixel.
        let id = textureLoad(vis, p, 0).r;
        if view.counts.z == 7u || view.counts.z == 8u || view.counts.z == 11u {
            // These views are data, so they are shown as written rather than tonemapped.
            color = textureLoad(hdr, p, 0).rgb;
        } else if id != NO_TRIANGLE {
            switch view.counts.z {
                case 1u: { color = textureLoad(albedo_metal, p, 0).rgb; }
                case 2u: { color = textureLoad(normal_rough, p, 0).xyz * 0.5 + 0.5; }
                case 3u, 4u: {
                    if id >= DYNAMIC_MESH {
                        color = textureLoad(albedo_metal, p, 0).rgb;
                    } else if view.counts.z == 3u {
                        color = hash_color(visible[id >> 7u].y);
                    } else {
                        color = hash_color(groups[clusters[visible[id >> 7u].y].group].depth + 7u);
                    }
                }
                default: {}
            }
        }
    }
    return vec4f(linear_to_srgb(saturate(color)), 1.0);
}
"#;

const BLOOM: &str = r#"
@group(0) @binding(0) var<uniform> post: PostFx;
"#;

// The bloom passes read their textures as module-scope globals, never as function parameters: a
// texture parameter makes the bindless variant's SPIR-V call types disagree (spirv-val rejects
// `OpFunctionCall` there), so the filters below are per-pass helpers over the globals.

const BLOOM_BRIGHT: &str = r#"
@group(0) @binding(1) var hdr: texture_2d<f32>;
@group(0) @binding(2) var bloom: texture_storage_2d<rgba16float, write>;
// The view's adapted exposure in EV, which eye adaptation keeps.
@group(0) @binding(3) var<storage, read> adapted: array<f32>;

// The scene as the adapted eye sees it: the threshold and the clamp are levels of that image, so a
// scene the eye has adapted to blooms the same however bright its light is.
fn tap_hdr(p: vec2i) -> vec3f {
    let size = vec2i(textureDimensions(hdr));
    let exposure = exp2(adapted[0] * post.tone.z);
    return textureLoad(hdr, vec2u(clamp(p, vec2i(0), size - vec2i(1))), 0).rgb * exposure;
}

// Bright pass into mip 0 at half the view's resolution: a 13-tap average weighted by the inverse
// luminance, so one very bright pixel cannot dominate the mip chain, then Flax's soft-knee
// threshold.
@compute @workgroup_size(8, 8, 1)
fn main(@builtin(global_invocation_id) gid: vec3u) {
    let size = textureDimensions(bloom);
    if (gid.x >= size.x || gid.y >= size.y) { return; }
    let offsets = array<vec2i, 13>(
        vec2i(0, 0),
        vec2i(-1, 0), vec2i(1, 0), vec2i(0, -1), vec2i(0, 1),
        vec2i(-2, 0), vec2i(2, 0), vec2i(0, -2), vec2i(0, 2),
        vec2i(-1, -1), vec2i(1, -1), vec2i(-1, 1), vec2i(1, 1),
    );
    let weights = array<f32, 13>(
        4.0, 2.0, 2.0, 2.0, 2.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0,
    );
    let center = vec2i(gid.xy) * 2;
    var sum = vec3f(0.0);
    var weight = 0.0;
    for (var i = 0; i < 13; i++) {
        let c = tap_hdr(center + offsets[i]);
        let w = weights[i] / (1.0 + luminance(c));
        sum += c * w;
        weight += w;
    }
    let color = sum / max(weight, 1e-6);
    let threshold = max(post.bloom.y, 0.0);
    let knee = threshold * max(post.bloom.z, 0.0);
    let l = luminance(color);
    var contribution = 0.0;
    if (l > threshold) {
        if (knee > 0.0 && l < threshold + knee) {
            let x = (l - threshold) / knee;
            contribution = x * x * 0.5;
        } else {
            contribution = l - threshold;
        }
    }
    let clamped = min(color * contribution, vec3f(max(post.bloom.w, 0.0)));
    textureStore(bloom, gid.xy, vec4f(clamped, 1.0));
}
"#;

const BLOOM_DOWN: &str = r#"
@group(0) @binding(1) var src: texture_2d<f32>;
@group(0) @binding(2) var dst: texture_storage_2d<rgba16float, write>;

fn tap_src(p: vec2i) -> vec3f {
    let size = vec2i(textureDimensions(src));
    return textureLoad(src, vec2u(clamp(p, vec2i(0), size - vec2i(1))), 0).rgb;
}

// A 4 x 4 tent filter (weights 1, 3, 3, 1 per axis) around the 2 x 2 block of `src` that starts at
// `p`: that block is what one texel of the next mip covers, so the filter is centred on it.
fn tent_src(p: vec2i) -> vec3f {
    let weights = array<f32, 4>(1.0, 3.0, 3.0, 1.0);
    var sum = vec3f(0.0);
    var weight = 0.0;
    for (var y = -1; y <= 2; y++) {
        for (var x = -1; x <= 2; x++) {
            let w = weights[x + 1] * weights[y + 1];
            sum += tap_src(p + vec2i(x, y)) * w;
            weight += w;
        }
    }
    return sum / weight;
}

@compute @workgroup_size(8, 8, 1)
fn main(@builtin(global_invocation_id) gid: vec3u) {
    let size = textureDimensions(dst);
    if (gid.x >= size.x || gid.y >= size.y) { return; }
    // `src` is twice the size of `dst`.
    textureStore(dst, gid.xy, vec4f(tent_src(vec2i(gid.xy) * 2), 1.0));
}
"#;

const BLOOM_UP: &str = r#"
@group(0) @binding(1) var fine: texture_2d<f32>;
@group(0) @binding(2) var coarse: texture_2d<f32>;
@group(0) @binding(3) var dst: texture_storage_2d<rgba16float, write>;

fn tap_fine(p: vec2i) -> vec3f {
    let size = vec2i(textureDimensions(fine));
    return textureLoad(fine, vec2u(clamp(p, vec2i(0), size - vec2i(1))), 0).rgb;
}

fn tent_fine(p: vec2i) -> vec3f {
    var sum = vec3f(0.0);
    var weight = 0.0;
    for (var y = -1; y <= 1; y++) {
        for (var x = -1; x <= 1; x++) {
            let w = f32((2 - abs(x)) * (2 - abs(y)));
            sum += tap_fine(p + vec2i(x, y)) * w;
            weight += w;
        }
    }
    return sum / weight;
}

fn tap_coarse(p: vec2i) -> vec3f {
    let size = vec2i(textureDimensions(coarse));
    return textureLoad(coarse, vec2u(clamp(p, vec2i(0), size - vec2i(1))), 0).rgb;
}

// `coarse` is half the size of `dst`: the bilinear fetch of it at the centre of `dst`'s texel `p`.
fn upsampled_coarse(p: vec2i) -> vec3f {
    let f = (vec2f(p) + vec2f(0.5)) * 0.5 - vec2f(0.5);
    let base = vec2i(floor(f));
    let t = fract(f);
    let top = mix(tap_coarse(base), tap_coarse(base + vec2i(1, 0)), t.x);
    let bottom = mix(tap_coarse(base + vec2i(0, 1)), tap_coarse(base + vec2i(1, 1)), t.x);
    return mix(top, bottom, t.y);
}

// Upsamples the coarser bloom into `dst`, mixed by how high in the chain the mip sits: the base
// mix reaches wide, the high mix keeps the tight core.
@compute @workgroup_size(8, 8, 1)
fn main(@builtin(global_invocation_id) gid: vec3u) {
    let size = textureDimensions(dst);
    if (gid.x >= size.x || gid.y >= size.y) { return; }
    let mip = round(log2(max(post.bloom_mips.z, 1.0) / f32(size.x)));
    let mips = max(post.bloom_mips.w, 1.0);
    let fade = select(0.0, mip / (mips - 1.0), mips > 1.0);
    let mip_weight = mix(post.bloom_mips.x, post.bloom_mips.y, fade);
    let color = tent_fine(vec2i(gid.xy)) * mip_weight + upsampled_coarse(vec2i(gid.xy));
    textureStore(dst, gid.xy, vec4f(color, 1.0));
}
"#;

const PRESENT: &str = r#"
@group(0) @binding(0) var image: texture_2d<f32>;

// The image holds encoded values; an sRGB target encodes them again.
@fragment
fn present_srgb(@builtin(position) frag: vec4f) -> @location(0) vec4f {
    let c = textureLoad(image, vec2u(frag.xy), 0);
    return vec4f(srgb_to_linear(c.rgb), c.a);
}

// For targets without hardware sRGB encoding.
@fragment
fn present_linear(@builtin(position) frag: vec4f) -> @location(0) vec4f {
    return textureLoad(image, vec2u(frag.xy), 0);
}
"#;

const DEBUG_DRAW: &str = r#"
@group(0) @binding(0) var<uniform> view: View;
// Batch vertices: xyz position bits, w RGBA8 color.
@group(0) @binding(1) var<storage, read> debug_vertices: array<vec4u>;
// Batch triangle and line indices, relative to the batch's first vertex.
@group(0) @binding(2) var<storage, read> debug_indices: array<u32>;
// Five per draw: the model matrix columns as float bits, then (color, first index or
// NO_INDEX, first vertex, unlit).
@group(0) @binding(3) var<storage, read> debug_items: array<vec4u>;
// Immediate vertices, already in world space.
@group(0) @binding(4) var<storage, read> debug_immediate: array<vec4u>;

const NO_INDEX: u32 = 0xffffffffu;

struct DebugOut {
    @builtin(position) position: vec4f,
    @location(0) color: vec4f,
    @location(1) world: vec3f,
    @location(2) @interpolate(flat) unlit: u32,
}

struct DebugVertex {
    world: vec3f,
    color: vec4f,
    unlit: u32,
}

fn debug_vertex(index: u32, item: u32) -> DebugVertex {
    let base = 5u * item;
    let m = mat4x4f(
        bitcast<vec4f>(debug_items[base]),
        bitcast<vec4f>(debug_items[base + 1u]),
        bitcast<vec4f>(debug_items[base + 2u]),
        bitcast<vec4f>(debug_items[base + 3u]),
    );
    let params = debug_items[base + 4u];
    var v: vec4u;
    if params.y == NO_INDEX {
        v = debug_immediate[params.z + index];
    } else {
        v = debug_vertices[params.z + debug_indices[params.y + index]];
    }
    let c = unpack4x8unorm(v.w) * unpack4x8unorm(params.x);
    return DebugVertex(
        (m * vec4f(bitcast<vec3f>(v.xyz), 1.0)).xyz,
        vec4f(srgb_to_linear(c.rgb), c.a),
        params.w,
    );
}

@vertex
fn debug_vs(@builtin(vertex_index) index: u32, @builtin(instance_index) item: u32) -> DebugOut {
    let v = debug_vertex(index, item);
    return DebugOut(view.clip_from_world * vec4f(v.world, 1.0), v.color, v.world, v.unlit);
}

// A shadow map takes the casters as they are, whichever way the light comes from.
fn debug_shadow_world(index: u32, item: u32, light: vec4f) -> vec3f {
    return debug_vertex(index, item).world;
}

@fragment
fn debug_line_fs(in: DebugOut) -> @location(0) vec4f {
    return vec4f(linear_to_srgb(in.color.rgb), in.color.a);
}

// Flat shading from the face normal against the view direction, so solids read as 3D.
@fragment
fn debug_triangle_fs(in: DebugOut) -> @location(0) vec4f {
    let face = cross(dpdx(in.world), dpdy(in.world));
    let to_eye = view.eye.xyz - in.world;
    var shade = 1.0;
    if in.unlit == 0u && dot(face, face) > 0.0 && dot(to_eye, to_eye) > 0.0 {
        shade = 0.45 + 0.55 * abs(dot(normalize(face), normalize(to_eye)));
    }
    return vec4f(linear_to_srgb(in.color.rgb * shade), in.color.a);
}
"#;

// UI primitives (`ui.rs`): 6 vertices per order list entry; the instance index is the batch.
const UI: &str = r#"
// Six vec4u per primitive: rect, p0, p1 (float bits), (c0, c1), (c2, kind_flags, texture),
// (clip, xform, extra, extra2).
@group(0) @binding(0) var<storage, read> ui_prims: array<vec4u>;
@group(0) @binding(1) var<storage, read> ui_order: array<u32>;
// Three vec4u per transform entry: axes, (origin, flags, clip), modulate.
@group(0) @binding(2) var<storage, read> ui_xforms: array<vec4u>;
// Four vec4u per clip entry: axes, (origin, size), radii, (parent, pixels per unit, -, -).
@group(0) @binding(3) var<storage, read> ui_clips: array<vec4u>;
// Three vec4u per batch: its texture ids, then (root scale bits, target width, height, flags:
// 1 blends in linear space; bits 8.. are one more than the slot of the layer it shows).
@group(0) @binding(4) var<storage, read> ui_batches: array<vec4u>;
@group(0) @binding(5) var ui_t0: texture_2d<f32>;
@group(0) @binding(6) var ui_t1: texture_2d<f32>;
@group(0) @binding(7) var ui_t2: texture_2d<f32>;
@group(0) @binding(8) var ui_t3: texture_2d<f32>;
@group(0) @binding(9) var ui_t4: texture_2d<f32>;
@group(0) @binding(10) var ui_t5: texture_2d<f32>;
@group(0) @binding(11) var ui_t6: texture_2d<f32>;
@group(0) @binding(12) var ui_t7: texture_2d<f32>;

const UI_BOX: u32 = 0u;
const UI_SHADOW: u32 = 1u;
const UI_NINE_PATCH: u32 = 2u;
const UI_IMAGE: u32 = 3u;
const UI_GLYPH_GRAY: u32 = 4u;
const UI_GLYPH_MSDF: u32 = 5u;
const UI_GLYPH_LCD: u32 = 6u;
const UI_TRIANGLE: u32 = 7u;
const UI_LINE: u32 = 8u;
const UI_GRADIENT_LINEAR: u32 = 9u;
const UI_GRADIENT_RADIAL: u32 = 10u;
const UI_GRADIENT_CONIC: u32 = 11u;

const UI_AA: u32 = 256u;
const UI_DRAW_CENTER: u32 = 512u;
const UI_TILE: u32 = 1024u;
const UI_TRANSPOSE: u32 = 2048u;
const UI_FLIP_H: u32 = 4096u;
const UI_FLIP_V: u32 = 8192u;
const UI_CLIP_UV: u32 = 16384u;

const UI_NO_TEXTURE: u32 = 0xffffffffu;
const UI_BLEND_MULTIPLY: u32 = 3u;
const UI_BLEND_PREMULTIPLIED: u32 = 4u;
const UI_BLEND_DISABLED: u32 = 5u;

struct UiPrim {
    rect: vec4f,
    p0: vec4f,
    p1: vec4f,
    c0: vec4f,
    c1: vec4f,
    c2: vec4f,
    kind: u32,
    flags: u32,
    texture: u32,
    clip: u32,
    xform: u32,
    extra: u32,
    extra2: u32,
}

// What a material's fragment function `ui_material` reads.
struct UiFragment {
    // what the default material draws: premultiplied, modulated, not yet clipped
    color: vec4f,
    // 0..1 across the primitive's rect
    uv: vec2f,
    // the primitive's space, root logical units, target pixels
    local: vec2f,
    root: vec2f,
    pixel: vec2f,
}

struct UiXform {
    axes: vec4f,
    origin: vec2f,
    flags: u32,
    clip: u32,
    modulate: vec4f,
}

// An IEEE binary16 (unpack2x16float needs a capability not every backend validates with).
fn ui_half(h: u32) -> f32 {
    let s = select(1.0, -1.0, (h & 0x8000u) != 0u);
    let e = (h >> 10u) & 0x1fu;
    let m = f32(h & 0x3ffu);
    if e == 0u {
        return s * m * 5.9604645e-8;
    }
    if e == 31u {
        return s * 3.4e38;
    }
    return s * ldexp(1.0 + m / 1024.0, i32(e) - 15);
}

fn ui_halves(v: u32) -> vec2f {
    return vec2f(ui_half(v & 0xffffu), ui_half(v >> 16u));
}

fn ui_color(v: vec2u) -> vec4f {
    return vec4f(ui_halves(v.x), ui_halves(v.y));
}

fn ui_prim(i: u32) -> UiPrim {
    let b = 6u * i;
    let a3 = ui_prims[b + 3u];
    let a4 = ui_prims[b + 4u];
    let a5 = ui_prims[b + 5u];
    return UiPrim(
        bitcast<vec4f>(ui_prims[b]),
        bitcast<vec4f>(ui_prims[b + 1u]),
        bitcast<vec4f>(ui_prims[b + 2u]),
        ui_color(a3.xy),
        ui_color(a3.zw),
        ui_color(a4.xy),
        a4.z & 0xffu,
        a4.z,
        a4.w,
        a5.x,
        a5.y,
        a5.z,
        a5.w,
    );
}

fn ui_xform(i: u32) -> UiXform {
    let a = ui_xforms[3u * i];
    let b = ui_xforms[3u * i + 1u];
    return UiXform(bitcast<vec4f>(a), bitcast<vec2f>(b.xy), b.z, b.w, bitcast<vec4f>(ui_xforms[3u * i + 2u]));
}

struct UiOut {
    @builtin(position) position: vec4f,
    // the primitive's space, and root logical units
    @location(0) local: vec2f,
    @location(1) root: vec2f,
    // triangles: interpolated colour and texture coordinates
    @location(2) color: vec4f,
    @location(3) uv: vec2f,
    @location(4) @interpolate(flat) prim: u32,
    // the batch-local index of the primitive's texture
    @location(5) @interpolate(flat) slot: u32,
    // physical pixels per unit of the primitive's space
    @location(6) @interpolate(flat) ppu: f32,
    @location(7) @interpolate(flat) batch: u32,
}

// Corners of the quad of two triangles a primitive draws.
fn ui_corner(i: u32) -> vec2f {
    let c = array<vec2f, 6>(vec2f(0.0, 0.0), vec2f(1.0, 0.0), vec2f(0.0, 1.0), vec2f(0.0, 1.0), vec2f(1.0, 0.0), vec2f(1.0, 1.0));
    return c[i];
}

@vertex
fn ui_vs(@builtin(vertex_index) vi: u32, @builtin(instance_index) batch: u32) -> UiOut {
    let index = ui_order[vi / 6u];
    let p = ui_prim(index);
    let x = ui_xform(p.xform);
    let params = ui_batches[3u * batch + 2u];
    let scale = bitcast<f32>(params.x);
    let target_size = vec2f(f32(params.y), f32(params.z));
    let ppu = scale * sqrt(abs(x.axes.x * x.axes.w - x.axes.y * x.axes.z));
    let corner = vi % 6u;
    var local: vec2f;
    var color = p.c0;
    var uv = vec2f(0.0);
    if p.kind == UI_TRIANGLE {
        // Corners 3..5 collapse onto the third vertex.
        if corner == 0u {
            local = p.rect.xy;
            uv = ui_halves(p.extra);
        } else if corner == 1u {
            local = p.rect.zw;
            color = p.c1;
            uv = ui_halves(p.extra2);
        } else {
            local = p.p0.xy;
            color = p.c2;
            uv = p.p0.zw;
        }
    } else if p.kind == UI_LINE {
        // An oriented quad around the segment, one pixel wider on every side.
        let d = p.rect.zw - p.rect.xy;
        let len = length(d);
        let t = select(vec2f(1.0, 0.0), d / len, len > 0.0);
        let n = vec2f(-t.y, t.x);
        let pad = 1.0 / max(ppu, 1e-6);
        let half_width = select(abs(p.p0.x) * 0.5, 0.5 / max(ppu, 1e-6), p.p0.x < 0.0) + pad;
        let c = ui_corner(corner);
        local = p.rect.xy + t * (c.x * (len + 2.0 * pad) - pad) + n * (c.y * 2.0 - 1.0) * half_width;
    } else {
        var pad = 0.0;
        if p.kind == UI_SHADOW {
            pad = bitcast<f32>(p.extra) + 1.0 / max(ppu, 1e-6);
        } else if p.kind == UI_BOX && (p.flags & UI_AA) != 0u {
            pad = 1.0 / max(ppu, 1e-6);
        } else if p.kind == UI_STYLE_BOX {
            pad = ui_style_pad(p, ppu);
        }
        local = p.rect.xy - pad + ui_corner(corner) * (p.rect.zw + 2.0 * pad);
    }
    let root = x.axes.xy * local.x + x.axes.zw * local.y + x.origin;
    let ndc = root * scale / target_size * 2.0 - 1.0;
    var slot = 0u;
    let t0 = ui_batches[3u * batch];
    let t1 = ui_batches[3u * batch + 1u];
    let ids = array<u32, 8>(t0.x, t0.y, t0.z, t0.w, t1.x, t1.y, t1.z, t1.w);
    for (var i = 0u; i < 8u; i++) {
        if ids[i] == p.texture {
            slot = i;
        }
    }
    return UiOut(vec4f(ndc.x, -ndc.y, 0.0, 1.0), local, root, color, uv, index, slot, ppu, batch);
}

fn ui_texel(slot: u32, p: vec2i) -> vec4f {
    switch slot {
        case 1u: { return textureLoad(ui_t1, p, 0); }
        case 2u: { return textureLoad(ui_t2, p, 0); }
        case 3u: { return textureLoad(ui_t3, p, 0); }
        case 4u: { return textureLoad(ui_t4, p, 0); }
        case 5u: { return textureLoad(ui_t5, p, 0); }
        case 6u: { return textureLoad(ui_t6, p, 0); }
        case 7u: { return textureLoad(ui_t7, p, 0); }
        default: { return textureLoad(ui_t0, p, 0); }
    }
}

// A texel index wrapped into 0..size: 0 clamps, 1 repeats, 2 mirrors.
fn ui_wrap(i: i32, size: i32, mode: u32) -> i32 {
    if mode == 1u {
        return ((i % size) + size) % size;
    }
    if mode == 2u {
        let m = ((i % (2 * size)) + 2 * size) % (2 * size);
        return select(m, 2 * size - 1 - m, m >= size);
    }
    return clamp(i, 0, size - 1);
}

fn ui_fetch(slot: u32, atlas: vec4f, i: vec2i, mode: u32, premultiply: bool) -> vec4f {
    let size = max(vec2i(atlas.zw), vec2i(1));
    let at = vec2i(atlas.xy) + vec2i(ui_wrap(i.x, size.x, mode), ui_wrap(i.y, size.y, mode));
    let t = ui_texel(slot, at);
    return select(t, vec4f(t.rgb * t.a, t.a), premultiply);
}

// Samples the image at atlas rect `atlas` at `p` (texels), filtering by hand: textures are read
// with textureLoad on both paths, so they wrap inside their atlas rect and never bleed.
fn ui_sample(slot: u32, atlas: vec4f, p: vec2f, nearest: bool, mode: u32, premultiply: bool) -> vec4f {
    if nearest {
        return ui_fetch(slot, atlas, vec2i(floor(p)), mode, premultiply);
    }
    let q = p - 0.5;
    let i = vec2i(floor(q));
    let f = q - floor(q);
    let a = ui_fetch(slot, atlas, i, mode, premultiply);
    let b = ui_fetch(slot, atlas, i + vec2i(1, 0), mode, premultiply);
    let c = ui_fetch(slot, atlas, i + vec2i(0, 1), mode, premultiply);
    let d = ui_fetch(slot, atlas, i + vec2i(1, 1), mode, premultiply);
    return mix(mix(a, b, f.x), mix(c, d, f.x), f.y);
}

// Signed distance to a box of half size `half` around the origin with per-corner radii
// (top-left, top-right, bottom-right, bottom-left).
fn ui_rbox(p: vec2f, half: vec2f, radii: vec4f) -> f32 {
    let r = select(radii.xw, radii.yz, p.x > 0.0);
    let rr = min(select(r.x, r.y, p.y > 0.0), min(half.x, half.y));
    let q = abs(p) - half + rr;
    return length(max(q, vec2f(0.0))) + min(max(q.x, q.y), 0.0) - rr;
}

fn ui_coverage(sdf: f32, ppu: f32, aa: bool) -> f32 {
    if aa {
        return clamp(0.5 - sdf * ppu, 0.0, 1.0);
    }
    return select(0.0, 1.0, sdf < 0.0);
}

fn ui_premul(c: vec4f) -> vec4f {
    return vec4f(c.rgb * c.a, c.a);
}

fn ui_clip(first: u32, root: vec2f) -> f32 {
    var i = first;
    var coverage = 1.0;
    // Nested axis-aligned clips are merged on the CPU; other chains are cut at four levels.
    for (var level = 0u; level < 4u && i != 0u; level++) {
        let axes = bitcast<vec4f>(ui_clips[4u * i]);
        let o = bitcast<vec4f>(ui_clips[4u * i + 1u]);
        let radii = bitcast<vec4f>(ui_clips[4u * i + 2u]);
        let q = ui_clips[4u * i + 3u];
        let local = axes.xy * root.x + axes.zw * root.y + o.xy;
        let sdf = ui_rbox(local - o.zw * 0.5, o.zw * 0.5, radii);
        coverage *= clamp(0.5 - sdf * bitcast<f32>(q.y), 0.0, 1.0);
        i = q.x;
    }
    return coverage;
}

// Godot's nine-patch axis mapping, in texels of the region.
fn ui_nine_axis(pixel: f32, draw_size: f32, tex_size: f32, begin: f32, end: f32, mode: u32, center: ptr<function, bool>) -> f32 {
    if pixel < begin {
        return pixel;
    }
    if pixel >= draw_size - end {
        return tex_size - (draw_size - pixel);
    }
    *center = true;
    let src = draw_size - begin - end;
    let dst = tex_size - begin - end;
    if mode == 1u {
        return begin + (pixel - begin) % max(dst, 1e-6);
    }
    if mode == 2u {
        let s = max(1.0, floor(src / max(dst, 1e-7) + 0.5));
        return begin + fract((pixel - begin) / src * s) * dst;
    }
    return begin + (pixel - begin) / src * dst;
}

fn ui_msdf_median(c: vec3f) -> f32 {
    return max(min(c.r, c.g), min(max(c.r, c.g), c.b));
}

@fragment
fn ui_fs(in: UiOut) -> @location(0) vec4f {
    let p = ui_prim(in.prim);
    let x = ui_xform(p.xform);
    let aa = (p.flags & UI_AA) != 0u;
    let blend = (x.flags >> 4u) & 15u;
    let nearest = (x.flags & 1u) != 0u;
    let repeat = select((x.flags >> 1u) & 3u, 1u, (p.flags & UI_TILE) != 0u);
    let uv = (in.local - p.rect.xy) / max(p.rect.zw, vec2f(1e-6));
    // Texture coordinates of the rect kinds: 0..1 across the rect, flipped and transposed.
    var t = uv;
    if (p.flags & UI_TRANSPOSE) != 0u {
        t = t.yx;
    }
    if (p.flags & UI_FLIP_H) != 0u {
        t.x = 1.0 - t.x;
    }
    if (p.flags & UI_FLIP_V) != 0u {
        t.y = 1.0 - t.y;
    }
    var texel = p.p0.xy + t * p.p0.zw;
    if (p.flags & UI_CLIP_UV) != 0u {
        texel = clamp(texel, p.p0.xy + 0.5, p.p0.xy + p.p0.zw - 0.5);
    }
    // Images whose texels are premultiplied are read as they are.
    let premultiply = blend != UI_BLEND_PREMULTIPLIED;
    var c = vec4f(0.0);
    switch p.kind {
        case UI_BOX: {
            let half = p.rect.zw * 0.5;
            let outer = ui_coverage(ui_rbox(in.local - p.rect.xy - half, half, p.p0), in.ppu, aa);
            let one = 1.0 / max(in.ppu, 1e-6);
            let b = select(p.p1, vec4f(one), p.p1 < vec4f(0.0));
            let lo = p.rect.xy + b.xy;
            let size = p.rect.zw - b.xy - b.zw;
            var inner = 0.0;
            if size.x > 0.0 && size.y > 0.0 {
                let radii = max(p.p0 - vec4f(max(b.x, b.y), max(b.z, b.y), max(b.z, b.w), max(b.x, b.w)), vec4f(0.0));
                inner = ui_coverage(ui_rbox(in.local - lo - size * 0.5, size * 0.5, radii), in.ppu, aa);
            }
            let center = select(0.0, inner, (p.flags & UI_DRAW_CENTER) != 0u);
            c = ui_premul(p.c1) * max(outer - inner, 0.0) + ui_premul(p.c0) * center;
        }
        case UI_SHADOW: {
            let half = p.rect.zw * 0.5;
            let sdf = ui_rbox(in.local - p.rect.xy - half, half, p.p0);
            let size = bitcast<f32>(p.extra);
            var a = ui_coverage(sdf, in.ppu, true);
            if size > 0.0 {
                a = clamp(1.0 - sdf / size, 0.0, 1.0);
            }
            c = ui_premul(p.c0) * a;
        }
        case UI_NINE_PATCH: {
            // left, top, right, bottom
            let margins = p.c1;
            let pixel = in.local - p.rect.xy;
            var center = false;
            var center_y = false;
            let u = ui_nine_axis(pixel.x, p.rect.z, p.p0.z, margins.x, margins.z, (p.flags >> 16u) & 3u, &center);
            let v = ui_nine_axis(pixel.y, p.rect.w, p.p0.w, margins.y, margins.w, (p.flags >> 18u) & 3u, &center_y);
            let s = ui_sample(in.slot, p.p1, p.p0.xy + vec2f(u, v), nearest, 0u, premultiply);
            let hidden = center && center_y && (p.flags & UI_DRAW_CENTER) == 0u;
            c = select(s * ui_premul(p.c0), vec4f(0.0), hidden);
        }
        case UI_IMAGE: {
            c = ui_sample(in.slot, p.p1, texel, nearest, repeat, premultiply) * ui_premul(p.c0);
        }
        case UI_GLYPH_GRAY: {
            c = ui_premul(p.c0) * ui_sample(in.slot, p.p1, texel, nearest, repeat, false).a;
        }
        case UI_GLYPH_MSDF: {
            let s = ui_sample(in.slot, p.p1, texel, false, 0u, false);
            let px_range = bitcast<f32>(p.extra);
            let outline = bitcast<f32>(p.extra2);
            let per_texel = in.ppu * p.rect.zw / max(p.p0.zw, vec2f(1e-6));
            let px_size = max(0.5 * px_range * (per_texel.x + per_texel.y), 1.0);
            var d = ui_msdf_median(s.rgb);
            var a: f32;
            if outline > 0.0 {
                let cr = clamp(outline, 0.0, px_range / 2.0 - 1.0) / px_range;
                d = min(d, s.a);
                a = clamp((d - 0.5 + cr) * px_size, 0.0, 1.0);
            } else {
                a = clamp((d - 0.5) * px_size + 0.5, 0.0, 1.0);
            }
            c = ui_premul(p.c0) * a;
        }
        case UI_GLYPH_LCD: {
            // Per-channel coverage; the batch's blend constant carries the text colour.
            let s = ui_sample(in.slot, p.p1, texel, nearest, repeat, false);
            let m = p.c0.a * x.modulate.a * ui_clip(select(x.clip, p.clip, p.clip != 0u), in.root);
            return select(vec4f(0.0), vec4f(s.rgb * m, m), s.a == 1.0);
        }
        case UI_TRIANGLE: {
            c = ui_premul(in.color);
            if p.texture != UI_NO_TEXTURE {
                let size = p.p1.zw;
                c *= ui_sample(in.slot, p.p1, in.uv * size, nearest, repeat, premultiply);
            }
        }
        case UI_LINE: {
            let d = p.rect.zw - p.rect.xy;
            let len = length(d);
            let dir = select(vec2f(1.0, 0.0), d / len, len > 0.0);
            let r = in.local - p.rect.xy;
            let along = dot(r, dir);
            let across = abs(dot(r, vec2f(-dir.y, dir.x)));
            let thin = p.p0.x < 0.0;
            let half_width = select(p.p0.x * 0.5, 0.5 / max(in.ppu, 1e-6), thin);
            let sdf = max(across - half_width, max(-along, along - len));
            c = ui_premul(p.c0) * ui_coverage(sdf, in.ppu, aa && !thin);
        }
        case UI_GRADIENT_LINEAR, UI_GRADIENT_RADIAL, UI_GRADIENT_CONIC: {
            let r = in.local - p.p0.xy;
            var f: f32;
            if p.kind == UI_GRADIENT_LINEAR {
                let d = p.p0.zw - p.p0.xy;
                f = clamp(dot(r, d) / max(dot(d, d), 1e-12), 0.0, 1.0);
            } else if p.kind == UI_GRADIENT_RADIAL {
                f = clamp(length(r) / max(p.p0.z, 1e-6), 0.0, 1.0);
            } else {
                f = fract((atan2(r.y, r.x) - p.p0.z) / (2.0 * PI));
            }
            c = ui_premul(mix(p.c0, p.c1, f));
        }
        case UI_STYLE_BOX: {
            c = ui_style_box(p, in.local, in.ppu);
        }
        default: {}
    }
    c *= vec4f(x.modulate.rgb * x.modulate.a, x.modulate.a);
    c = ui_material(UiFragment(c, uv, in.local, in.root, in.position.xy));
    c *= ui_clip(select(x.clip, p.clip, p.clip != 0u), in.root);
    let flags = ui_batches[3u * in.batch + 2u].w;
    if (flags & 1u) != 0u {
        c = vec4f(srgb_to_linear(c.rgb / max(c.a, 1e-6)) * c.a, c.a);
    }
    // A layer shown through the primitive: its colours where the primitive covers.
    let layer = flags >> 8u;
    if layer != 0u {
        c = ui_texel(layer - 1u, vec2i(in.position.xy)) * c.a;
    }
    if blend == UI_BLEND_MULTIPLY {
        return vec4f(1.0 - c.a + c.rgb, 1.0);
    }
    if blend == UI_BLEND_DISABLED {
        return vec4f(c.rgb / max(c.a, 1e-6), c.a);
    }
    return c;
}

// ---- linear roots: their image (texture 0, premultiplied linear) encoded over the output ----

@vertex
fn ui_composite_vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
    let uv = vec2f(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4f(uv * 2.0 - 1.0, 0.0, 1.0);
}

@fragment
fn ui_composite_fs(@builtin(position) frag: vec4f) -> @location(0) vec4f {
    let c = textureLoad(ui_t0, vec2i(frag.xy), 0);
    return vec4f(linear_to_srgb(max(c.rgb / max(c.a, 1e-6), vec3f(0.0))) * c.a, c.a);
}

// ---- style boxes ----

const UI_STYLE_BOX: u32 = 12u;
const UI_STYLE_BLEND: u32 = 32768u;
const UI_STYLE_SHADOW: u32 = 2097152u;

// A contour of a style box as Godot derives it from the reference rect `rf` and its corner
// radii: rect (x, y, w, h), then radii and ellipse scales per corner (top-left, top-right,
// bottom-right, bottom-left).
struct UiContour {
    rect: vec4f,
    radii: vec4f,
    sx: vec4f,
    sy: vec4f,
}

fn ui_contour(rf: vec4f, radii: vec4f, c: vec4f) -> UiContour {
    let l = c.x - rf.x;
    let t = c.y - rf.y;
    let r = rf.z - c.z - l;
    let b = rf.w - c.w - t;
    let rad = max(radii - vec4f(min(t, l), min(t, r), min(b, r), min(b, l)), vec4f(0.0));
    // Where adjacent arcs overlap along the left, top, right and bottom sides, they shrink into
    // ellipses, each corner by its sides' share of the borders.
    let over = max(vec4f(rad.x + rad.w - c.w, rad.x + rad.y - c.z, rad.y + rad.z - c.w, rad.w + rad.z - c.z), vec4f(0.0));
    let hb = l + r;
    let vb = t + b;
    let rl = select(0.0, l / hb, hb > 0.0);
    let rr = select(0.0, r / hb, hb > 0.0);
    let rt = select(0.0, t / vb, vb > 0.0);
    let rb = select(0.0, b / vb, vb > 0.0);
    let red_x = vec4f(over.y * rl, over.y * rr, over.w * rr, over.w * rl);
    let red_y = vec4f(over.x * rt, over.z * rt, over.z * rb, over.x * rb);
    // What a corner cannot shrink, its neighbours (.wxyz before, .yzwx after) take.
    let left_x = max(red_x - rad, vec4f(0.0));
    let left_y = max(red_y - rad, vec4f(0.0));
    let dist_x = max(rad - red_x - left_x.wxyz - left_x.yzwx, vec4f(0.0));
    let dist_y = max(rad - red_y - left_y.wxyz - left_y.yzwx, vec4f(0.0));
    let stuck_x = max(left_x.yzwx + left_x.wxyz - dist_x, vec4f(0.0));
    let stuck_y = max(left_y.yzwx + left_y.wxyz - dist_y, vec4f(0.0));
    let eps = vec4f(1.1920929e-7);
    return UiContour(c, rad, dist_x / max(rad - stuck_x, eps), dist_y / max(rad - stuck_y, eps));
}

// Signed distance from `p` to the contour: straight sides joined by corner arcs cut into
// `detail` chords at Godot's vertex angles.
fn ui_contour_sdf(p: vec2f, k: UiContour, detail: u32) -> f32 {
    let mid = k.rect.xy + k.rect.zw * 0.5;
    let right = p.x > mid.x;
    let below = p.y > mid.y;
    // How far inside the two nearest sides.
    let a = select(p.x - k.rect.x, k.rect.x + k.rect.z - p.x, right);
    let b = select(p.y - k.rect.y, k.rect.y + k.rect.w - p.y, below);
    var i = select(0u, 1u, right);
    if below {
        i = select(3u, 2u, right);
    }
    let e = k.radii[i] * vec2f(k.sx[i], k.sy[i]);
    if a >= e.x || b >= e.y || e.x <= 0.0 || e.y <= 0.0 {
        return -min(a, b);
    }
    // From the arc's centre towards the corner; chord ends at j / detail of a quarter turn.
    let w = e - vec2f(a, b);
    let step = 1.5707964 / f32(detail);
    let j = clamp(floor(atan2(w.y / e.y, w.x / e.x) / step), 0.0, f32(detail) - 1.0);
    let p0 = e * vec2f(cos(j * step), sin(j * step));
    let p1 = e * vec2f(cos((j + 1.0) * step), sin((j + 1.0) * step));
    return dot(w - p0, normalize(vec2f(p1.y - p0.y, p0.x - p1.x)));
}

// Coverage inside an edge at signed distance `d`, ramped over `width` (0: a hard edge).
fn ui_style_cover(d: f32, width: f32) -> f32 {
    if width > 0.0 {
        return clamp(0.5 - d / width, 0.0, 1.0);
    }
    return select(0.0, 1.0, d < 0.0);
}

fn ui_style_pad(p: UiPrim, ppu: f32) -> f32 {
    let one = 1.0 / max(ppu, 1e-6);
    let size = bitcast<f32>(p.extra);
    return select(size * one, size, (p.flags & UI_STYLE_SHADOW) != 0u) + one;
}

fn ui_style_box(p: UiPrim, at: vec2f, ppu: f32) -> vec4f {
    let detail = select(1u, clamp((p.flags >> 24u) & 31u, 1u, 20u), any(p.p0 > vec4f(0.0)));
    let center = (p.flags & UI_DRAW_CENTER) != 0u;
    if (p.flags & UI_STYLE_SHADOW) != 0u {
        // From the shadow's colour at the box to nothing `s` outside it; no edge is smoothed.
        let s = bitcast<f32>(p.extra);
        let d_i = ui_contour_sdf(at, ui_contour(p.rect, p.p0, p.rect), detail);
        let d_o = ui_contour_sdf(at, ui_contour(p.rect, p.p0, p.rect + vec4f(-s, -s, 2.0 * s, 2.0 * s)), detail);
        var a = select(0.0, 1.0, center);
        if d_i >= 0.0 {
            a = select(0.0, 1.0 - d_i / max(d_i - d_o, 1e-6), d_o < 0.0);
        }
        return ui_premul(p.c0) * a;
    }
    // Smoothed edges straddle the box's edge and the centre's; Godot takes the corner radii
    // of both from the box less the smoothed width on its bordered sides.
    let aa = select(0.0, bitcast<f32>(p.extra) / max(ppu, 1e-6), (p.flags & UI_AA) != 0u);
    let b = p.p1;
    let inset = select(vec4f(0.0), vec4f(aa), b > vec4f(0.0));
    let rf = vec4f(p.rect.xy + inset.xy, p.rect.zw - inset.xy - inset.zw);
    let infill = vec4f(p.rect.xy + b.xy, p.rect.zw - b.xy - b.zw);
    let d_o = ui_contour_sdf(at, ui_contour(rf, p.p0, p.rect), detail);
    let d_i = ui_contour_sdf(at, ui_contour(rf, p.p0, infill), detail);
    let blend = (p.flags & UI_STYLE_BLEND) != 0u;
    let k_o = ui_style_cover(d_o, aa);
    // A blended border meets the centre with no edge to smooth.
    let k_i = ui_style_cover(d_i, select(aa, 0.0, blend));
    var border = p.c1;
    if blend {
        let start = select(vec4f(p.c1.rgb, 0.0), p.c0, center);
        border = mix(start, p.c1, clamp(d_i / max(d_i - d_o - 0.5 * aa, 1e-6), 0.0, 1.0));
    }
    return ui_premul(p.c0) * k_i * select(0.0, 1.0, center) + ui_premul(border) * max(k_o - k_i, 0.0);
}
"#;

const STRANDS: &str = r#"
@group(0) @binding(0) var<uniform> view: View;
// Nine per draw: the model matrix columns, then (linear rgb color, width in meters), then the
// model matrix columns of the frame before.
@group(0) @binding(1) var<storage, read> strand_items: array<vec4f>;
// Packed xyz per vertex, local space.
@group(0) @binding(2) var<storage, read> strand_positions: array<f32>;
// Per segment, the first of its two vertices. The shadow passes bind these four and nothing after
// them.
@group(0) @binding(3) var<storage, read> strand_segments: array<u32>;
// The positions as the frame before left them. The motion pass binds these five.
@group(0) @binding(4) var<storage, read> strand_previous: array<f32>;
@group(0) @binding(5) var<storage, read> lights: array<Light>;
// The prefiltered sky, after the light grid's two at 6 and 7, then the sun's four cascades; the
// local lights' atlas follows them at 13.
@group(0) @binding(8) var sky_cube: texture_2d_array<f32>;
@group(0) @binding(9) var scene_shadow_map: texture_depth_2d;
@group(0) @binding(10) var scene_shadow_map_c1: texture_depth_2d;
@group(0) @binding(11) var scene_shadow_map_c2: texture_depth_2d;
@group(0) @binding(12) var scene_shadow_map_c3: texture_depth_2d;

struct StrandOut {
    // The motion pass draws the ribbons again and keeps the fragments the depth already holds, so
    // both passes have to put each one at the same depth.
    @builtin(position) @invariant position: vec4f,
    @location(0) world: vec3f,
    @location(1) tangent: vec3f,
    @location(2) @interpolate(flat) item: u32,
}

// Item `item`'s model matrix: this frame's at `at` 0, the frame before's at 5.
fn strand_model(item: u32, at: u32) -> mat4x4f {
    let i = 9u * item + at;
    return mat4x4f(strand_items[i], strand_items[i + 1u], strand_items[i + 2u], strand_items[i + 3u]);
}

fn strand_point(m: mat4x4f, v: u32) -> vec3f {
    let p = vec3f(strand_positions[3u * v], strand_positions[3u * v + 1u], strand_positions[3u * v + 2u]);
    return (m * vec4f(p, 1.0)).xyz;
}

struct StrandCorner {
    world: vec3f,
    tangent: vec3f,
}

// Corner `index` of item `item`'s ribbons, six per segment: two triangles of a ribbon turned to
// face `towards`, a place (w 1) or a way (w 0), and never narrower than `least` times the distance
// from that place.
fn strand_corner(index: u32, item: u32, towards: vec4f, least: f32) -> StrandCorner {
    let m = strand_model(item, 0u);
    let width = strand_items[9u * item + 4u].w;
    let first = strand_segments[index / 6u];
    let corner = index % 6u;
    // Corners 1, 2 and 4 sit at the segment's end; 2, 4 and 5 on its positive side.
    let at_end = ((22u >> corner) & 1u) == 1u;
    let side = select(-1.0, 1.0, ((52u >> corner) & 1u) == 1u);
    let a = strand_point(m, first);
    let b = strand_point(m, first + 1u);
    let p = select(a, b, at_end);
    let along = b - a;
    let tangent = select(vec3f(0.0, 1.0, 0.0), normalize(along), dot(along, along) > 0.0);
    let to = towards.xyz - p * towards.w;
    let across = cross(tangent, to);
    let dir = select(vec3f(0.0), normalize(across), dot(across, across) > 0.0);
    let half_width = 0.5 * max(width, least * length(to));
    return StrandCorner(p + side * half_width * dir, tangent);
}

@vertex
fn strand_vs(@builtin(vertex_index) index: u32, @builtin(instance_index) item: u32) -> StrandOut {
    // view.viewport.z is pixels per meter at distance 1: never thinner than a pixel and a half.
    let c = strand_corner(index, item, vec4f(view.eye.xyz, 1.0), 1.5 / view.viewport.z);
    return StrandOut(view.clip_from_world * vec4f(c.world, 1.0), c.world, c.tangent, item);
}

struct StrandMotionOut {
    @builtin(position) @invariant position: vec4f,
    @location(0) world: vec3f,
    // Where the point was a frame ago.
    @location(1) before: vec3f,
}

// The ribbons as `strand_vs` places them, each corner with where it was a frame ago: moved as the
// point of the strand it stands beside moved, by its positions and its transform.
@vertex
fn strand_motion_vs(@builtin(vertex_index) index: u32, @builtin(instance_index) item: u32) -> StrandMotionOut {
    let c = strand_corner(index, item, vec4f(view.eye.xyz, 1.0), 1.5 / view.viewport.z);
    let first = strand_segments[index / 6u];
    let v = select(first, first + 1u, ((22u >> (index % 6u)) & 1u) == 1u);
    let now = strand_point(strand_model(item, 0u), v);
    let p = vec3f(strand_previous[3u * v], strand_previous[3u * v + 1u], strand_previous[3u * v + 2u]);
    let then = (strand_model(item, 5u) * vec4f(p, 1.0)).xyz;
    return StrandMotionOut(view.clip_from_world * vec4f(c.world, 1.0), c.world, c.world + then - now);
}

// The strand's own motion, written over what the motion pass wrote for its pixels, which is what
// lies behind it: as that pass writes it, this frame's place less last frame's, without the
// frames' jitter.
@fragment
fn strand_motion_fs(in: StrandMotionOut) -> @location(0) vec4f {
    let now = view.clip_from_world * vec4f(in.world, 1.0);
    let prev = view.prev_clip_from_world * vec4f(in.before, 1.0);
    var v = vec2f(0.0);
    if prev.w > 0.0 && now.w > 0.0 {
        v = now.xy / now.w - prev.xy / prev.w - view.jitter.zw;
    }
    return vec4f(v, 0.0, 1.0);
}

// A shadow map takes the ribbons turned to its light, as wide as they are.
fn strand_shadow_world(index: u32, item: u32, light: vec4f) -> vec3f {
    return strand_corner(index, item, light, 0.0).world;
}

const HAIR_SHININESS: f32 = 80.0;
const HAIR_SPECULAR: f32 = 0.08;

// Kajiya-Kay: diffuse from the sine between strand and light, specular from the sine between
// strand and half vector.
fn kajiya_kay(t: vec3f, v: vec3f, l: vec3f, radiance: vec3f, albedo: vec3f) -> vec3f {
    let tl = dot(t, l);
    let diffuse = sqrt(max(1.0 - tl * tl, 0.0));
    let th = dot(t, normalize(l + v));
    let specular = pow(sqrt(max(1.0 - th * th, 0.0)), HAIR_SHININESS);
    return (albedo * diffuse / PI + HAIR_SPECULAR * specular) * radiance;
}

// The side of a strand a light falls on: across the strand towards the light. A shadow is looked
// up from there, so the ribbon the strand casts into the map does not shadow the strand itself.
fn strand_facing(t: vec3f, l: vec3f, otherwise: vec3f) -> vec3f {
    let across = l - t * dot(l, t);
    return select(otherwise, normalize(across), dot(across, across) > 1e-8);
}

@fragment
fn strand_fs(in: StrandOut) -> @location(0) vec4f {
    let albedo = strand_items[9u * in.item + 4u].rgb;
    let t = normalize(in.tangent);
    let v = normalize(view.eye.xyz - in.world);
    // A strand has no normal of its own: the sky's light reaches it as it reaches a surface facing
    // the eye across the strand.
    let n = strand_facing(t, v, v);
    var color = albedo * indirect(n);
    // The lights of the strand's cluster, as the lighting pass walks them, the sun and each local
    // light that holds a tile of the atlas blocked by its shadow as a surface is.
    let run = light_run(in.world);
    var reaching = 0u;
    for (var k = 0u; k < light_count(run); k++) {
        let i = light_at(run, k);
        let light = lights[i];
        if light.position.w == 0.0 {
            reaching += 1u;
            let l = -normalize(light.position.xyz);
            var visible = 1.0;
            // The light at the head of the list is the sun, the one the cascades are drawn from.
            if i == 0u {
                visible = light_visibility(in.world, strand_facing(t, l, n));
            }
            color += kajiya_kay(t, v, l, light.color.rgb, albedo) * visible;
        } else {
            let arriving = local_light(light, in.world);
            if all(arriving.radiance <= vec3f(0.0)) {
                continue;
            }
            reaching += 1u;
            let visible = local_visibility(in.world, strand_facing(t, arriving.towards, n), i);
            color += kajiya_kay(t, v, arriving.towards, arriving.radiance, albedo) * visible;
        }
    }
    if view.counts.z == 11u {
        return vec4f(light_complexity(light_count(run), reaching), 1.0);
    }
    let to_strand = in.world - view.eye.xyz;
    return vec4f(fogged(color, normalize(to_strand), length(to_strand)), 1.0);
}
"#;

const DYNAMIC_MESHES: &str = r#"
@group(0) @binding(0) var<uniform> view: View;
// Six per vertex: world position xyz, then normal xyz.
@group(0) @binding(1) var<storage, read> dynamic_vertices: array<f32>;
// Three per triangle, into the vertices of every dynamic mesh. The shadow passes bind these three
// and nothing after them.
@group(0) @binding(2) var<storage, read> dynamic_indices: array<u32>;
@group(0) @binding(3) var<storage, read> materials: array<Material>;
// The vertices of the frame before, packed as that frame packed them.
@group(0) @binding(4) var<storage, read> dynamic_previous: array<f32>;
// Six per draw: its material, its signed vertex offset from the previous frame (NO_PREVIOUS
// if that frame didn't draw it), and its outline color.
@group(0) @binding(5) var<storage, read> dynamic_draws: array<u32>;

const NO_PREVIOUS: u32 = 0x80000000u;

struct DynamicOut {
    // The motion pass draws the meshes again and keeps the fragments the depth already holds, so
    // both passes have to put each one at the same depth.
    @builtin(position) @invariant position: vec4f,
    @location(0) world: vec3f,
    @location(1) normal: vec3f,
    @location(2) @interpolate(flat) material: u32,
    // Where the point was a frame ago: where it is for a mesh with no frame before.
    @location(3) before: vec3f,
    @location(4) @interpolate(flat) draw: u32,
}

struct GBuffer {
    @location(0) albedo_metal: vec4f,
    @location(1) normal_rough: vec4f,
    @location(2) emissive: vec4f,
    @location(3) vis: u32,
}

// The draw's first instance is its place in `dynamic_draws`.
@vertex
fn dynamic_vs(@builtin(vertex_index) index: u32, @builtin(instance_index) draw: u32) -> DynamicOut {
    let vertex = dynamic_indices[index];
    let v = 6u * vertex;
    let p = vec3f(dynamic_vertices[v], dynamic_vertices[v + 1u], dynamic_vertices[v + 2u]);
    let n = vec3f(dynamic_vertices[v + 3u], dynamic_vertices[v + 4u], dynamic_vertices[v + 5u]);
    let back = dynamic_draws[6u * draw + 1u];
    var before = p;
    if back != NO_PREVIOUS {
        let w = 6u * u32(i32(vertex) + bitcast<i32>(back));
        before = vec3f(dynamic_previous[w], dynamic_previous[w + 1u], dynamic_previous[w + 2u]);
    }
    let material = dynamic_draws[6u * draw];
    return DynamicOut(view.clip_from_world * vec4f(p, 1.0), p, n, material, before, draw);
}

// A shadow map takes the meshes as they are, whichever way the light comes from.
fn dynamic_shadow_world(index: u32, draw: u32, light: vec4f) -> vec3f {
    let v = 6u * dynamic_indices[index];
    return vec3f(dynamic_vertices[v], dynamic_vertices[v + 1u], dynamic_vertices[v + 2u]);
}

// The mesh's own motion, written over what the motion pass wrote for its pixels, which is the
// camera's alone: as that pass writes it, this frame's place less last frame's, without the
// frames' jitter.
@fragment
fn dynamic_motion_fs(in: DynamicOut) -> @location(0) vec4f {
    let now = view.clip_from_world * vec4f(in.world, 1.0);
    let prev = view.prev_clip_from_world * vec4f(in.before, 1.0);
    var v = vec2f(0.0);
    if prev.w > 0.0 && now.w > 0.0 {
        v = now.xy / now.w - prev.xy / prev.w - view.jitter.zw;
    }
    return vec4f(v, 0.0, 1.0);
}

@fragment
fn dynamic_fs(in: DynamicOut) -> GBuffer {
    // Both sides are lit: the normal turns to the side of the triangle the eye sees.
    let face = cross(dpdx(in.world), dpdy(in.world));
    var n = normalize(in.normal);
    if dot(n, face) * dot(face, view.eye.xyz - in.world) < 0.0 {
        n = -n;
    }
    var material = in.material;
    if material >= view.extra.x {
        material = 0u;
    }
    let m = materials[material];
    // The shading in the emission's alpha, and an unlit surface fully rough, as the material
    // resolve writes them.
    var roughness = m.roughness;
    if shading_mode(m) == 1u {
        roughness = 1.0;
    }
    return GBuffer(
        vec4f(m.base_color.rgb, m.metallic),
        vec4f(n, roughness),
        vec4f(m.emissive, f32(shading_mode(m))),
        DYNAMIC_MESH + in.draw,
    );
}
"#;

/// The decal pass: each decal's box drawn twice into the G-buffer, by `decal_keep_fs` and then by
/// `decal_add_fs`.
const DECALS: &str = r#"
// A box that paints a material onto the opaque surfaces inside it. `local_from_world` maps a world
// point into the box's own space, where the box is the unit cube, so the test is three comparisons.
struct Decal {
    local_from_world: mat4x4f,
    // the unit cube placed in the world: the box the pass draws
    world_from_local: mat4x4f,
    // xyz the box's +Z in world space, w how far a surface may face away from it and still take
    // the decal: at 0 only surfaces facing the axis do, which is what stops paint landing on the
    // back of a wall, and at 1 everything inside the box does
    axis: vec4f,
    // x the share of the box's depth that fades out towards each end, then unused
    fade: vec4f,
    // x the material's row, y the channels the decal writes, then unused
    material: vec4u,
}

@group(0) @binding(0) var<uniform> view: View;
@group(0) @binding(1) var<storage, read> decals: array<Decal>;
@group(0) @binding(2) var depth: texture_depth_2d;
@group(0) @binding(3) var vis: texture_2d<u32>;
@group(0) @binding(4) var<storage, read> visible: array<vec4u>;
@group(0) @binding(5) var<storage, read> clusters: array<Cluster>;
@group(0) @binding(6) var<storage, read> instances: array<Instance>;
@group(0) @binding(7) var<storage, read> materials: array<Material>;

// The channels a decal writes.
const DECAL_ALBEDO: u32 = 1u;
const DECAL_NORMAL: u32 = 2u;
const DECAL_ROUGHNESS_METALNESS: u32 = 4u;
const DECAL_EMISSION: u32 = 8u;

// The unit cube's twelve triangles, wound counter-clockwise seen from outside, as corner numbers
// whose bits 0, 1 and 2 are x, y and z.
const DECAL_BOX = array<u32, 36>(
    1u, 3u, 7u, 1u, 7u, 5u,
    0u, 6u, 2u, 0u, 4u, 6u,
    2u, 6u, 7u, 2u, 7u, 3u,
    0u, 1u, 5u, 0u, 5u, 4u,
    4u, 5u, 7u, 4u, 7u, 6u,
    0u, 2u, 3u, 0u, 3u, 1u,
);

struct DecalOut {
    @builtin(position) position: vec4f,
    @location(0) @interpolate(flat) decal: u32,
}

struct DecalTargets {
    @location(0) albedo_metal: vec4f,
    @location(1) normal_rough: vec4f,
    @location(2) emissive: vec4f,
}

// What a decal leaves where it lands: how much of the surface becomes the decal, and what the
// decal is made of there. A weight of 0 paints nothing.
struct Painted {
    weight: f32,
    albedo: vec3f,
    metallic: f32,
    normal: vec3f,
    roughness: f32,
    emission: vec3f,
}

// The draw's first instance is the decal's place in `decals`.
@vertex
fn decal_vs(@builtin(vertex_index) index: u32, @builtin(instance_index) decal: u32) -> DecalOut {
    var corners = DECAL_BOX;
    let c = corners[index];
    let corner = vec3f(f32(c & 1u), f32((c >> 1u) & 1u), f32((c >> 2u) & 1u)) * 2.0 - 1.0;
    let world = decals[decal].world_from_local * vec4f(corner, 1.0);
    return DecalOut(view.clip_from_world * world, decal);
}

// The surface point the depth holds at `pixel`, w 1, or w 0 where it holds the sky.
fn decal_surface(pixel: vec2i, size: vec2i) -> vec4f {
    let p = clamp(pixel, vec2i(0), size - vec2i(1));
    let z = textureLoad(depth, p, 0);
    if z <= 0.0 {
        return vec4f(0.0);
    }
    let ndc = vec2f(
        (f32(p.x) + 0.5) / f32(size.x) * 2.0 - 1.0,
        1.0 - (f32(p.y) + 0.5) / f32(size.y) * 2.0,
    );
    let h = view.world_from_clip * vec4f(ndc, z, 1.0);
    return vec4f(h.xyz / h.w, 1.0);
}

// The step along the surface from `here` to the next pixel along one axis, from whichever
// neighbour lies nearer: an edge where the depth jumps on one side is not taken for the slope.
fn decal_step(here: vec3f, before: vec4f, after: vec4f) -> vec3f {
    let back = here - before.xyz;
    let forward = after.xyz - here;
    if after.w == 0.0 || (before.w != 0.0 && dot(back, back) < dot(forward, forward)) {
        return back;
    }
    return forward;
}

// What decal `index` paints at the pixel `position` stands on.
fn decal_paint(position: vec4f, index: u32) -> Painted {
    var none: Painted;
    let pixel = vec2i(position.xy);
    let size = vec2i(textureDimensions(depth));
    let here = decal_surface(pixel, size);
    if here.w == 0.0 {
        return none;
    }
    // The surface the pixel shows: an instance that opts out takes no decal, nor does an unlit
    // surface, which keeps the roughness that marks it, nor a dynamic mesh, whose material and
    // instance the pixel cannot reach.
    let id = textureLoad(vis, pixel, 0).r;
    if id >= DYNAMIC_MESH {
        return none;
    }
    let v = visible[id >> 7u];
    let inst = instances[v.x];
    if (inst.flags & TAKES_NO_DECAL) != 0u {
        return none;
    }
    var row = inst.material + material_slot(clusters[v.y]);
    if row >= view.extra.x {
        row = inst.material;
    }
    if shading_mode(materials[row]) == 1u {
        return none;
    }
    let d = decals[index];
    let l = (d.local_from_world * vec4f(here.xyz, 1.0)).xyz;
    if any(abs(l) > vec3f(1.0)) {
        return none;
    }
    // The surface's slope from the neighbouring pixels' depths: its facing, and how far the
    // image moves from one pixel to the next.
    let dx = decal_step(
        here.xyz,
        decal_surface(pixel - vec2i(1, 0), size),
        decal_surface(pixel + vec2i(1, 0), size),
    );
    let dy = decal_step(
        here.xyz,
        decal_surface(pixel - vec2i(0, 1), size),
        decal_surface(pixel + vec2i(0, 1), size),
    );
    var facing = normalize(cross(dx, dy));
    if dot(facing, view.eye.xyz - here.xyz) < 0.0 {
        facing = -facing;
    }
    // The box is a projector, not paint: a surface facing further away from its axis than the
    // decal allows keeps its own, or the decal would show through onto the back of whatever it
    // covers. The slack keeps a surface that faces straight away inside a threshold of 1.
    if dot(facing, d.axis.xyz) + d.axis.w < -1e-4 {
        return none;
    }
    // The images lie over the box's XY, u along +X and v along -Y.
    let uv = vec2f(l.x * 0.5 + 0.5, 0.5 - l.y * 0.5);
    let ddx = (d.local_from_world * vec4f(dx, 0.0)).xy * vec2f(0.5, -0.5);
    let ddy = (d.local_from_world * vec4f(dy, 0.0)).xy * vec2f(0.5, -0.5);
    var material = d.material.x;
    if material >= view.extra.x {
        material = 0u;
    }
    let m = materials[material];
    var base = m.base_color;
    if m.base_color_tex != NO_TEXTURE {
        let t = sample_material(m.base_color_tex, uv, ddx, ddy);
        base *= vec4f(srgb_to_linear(t.rgb), t.a);
    }
    var p: Painted;
    p.weight = clamp(base.a, 0.0, 1.0);
    if d.fade.x > 0.0 {
        p.weight *= clamp((1.0 - abs(l.z)) / d.fade.x, 0.0, 1.0);
    }
    p.albedo = base.rgb;
    p.metallic = m.metallic;
    p.roughness = m.roughness;
    if m.metal_rough_tex != NO_TEXTURE {
        // glTF channels: roughness in green, metalness in blue.
        let mr = sample_material(m.metal_rough_tex, uv, ddx, ddy);
        p.roughness *= mr.g;
        p.metallic *= mr.b;
    }
    // The normal image's tangent frame is the box's own: +X along u and -Y along v, around +Z.
    p.normal = d.axis.xyz;
    if m.normal_tex != NO_TEXTURE {
        let t = sample_material(m.normal_tex, uv, ddx, ddy).xyz * 2.0 - 1.0;
        let tangent = normalize(d.world_from_local[0].xyz);
        let bitangent = -normalize(d.world_from_local[1].xyz);
        p.normal = normalize(tangent * t.x + bitangent * t.y + d.axis.xyz * t.z);
    }
    p.emission = m.emissive;
    if m.emissive_tex != NO_TEXTURE {
        p.emission *= srgb_to_linear(sample_material(m.emissive_tex, uv, ddx, ddy).rgb);
    }
    return p;
}

// How much of a channel decal `index` writes: its weight where it names the channel, else none.
fn decal_share(index: u32, channel: u32, weight: f32) -> f32 {
    return select(0.0, weight, (decals[index].material.y & channel) != 0u);
}

// The first draw: what the decal writes is scaled by the share of the surface that stays.
@fragment
fn decal_keep_fs(in: DecalOut) -> DecalTargets {
    let p = decal_paint(in.position, in.decal);
    if p.weight <= 0.0 {
        discard;
    }
    let albedo = 1.0 - decal_share(in.decal, DECAL_ALBEDO, p.weight);
    let normal = 1.0 - decal_share(in.decal, DECAL_NORMAL, p.weight);
    let rm = 1.0 - decal_share(in.decal, DECAL_ROUGHNESS_METALNESS, p.weight);
    // Emission only adds, and the emission's alpha carries the surface's shading.
    return DecalTargets(vec4f(vec3f(albedo), rm), vec4f(vec3f(normal), rm), vec4f(1.0));
}

// The second draw adds the decal's own share.
@fragment
fn decal_add_fs(in: DecalOut) -> DecalTargets {
    let p = decal_paint(in.position, in.decal);
    if p.weight <= 0.0 {
        discard;
    }
    let albedo = decal_share(in.decal, DECAL_ALBEDO, p.weight);
    let normal = decal_share(in.decal, DECAL_NORMAL, p.weight);
    let rm = decal_share(in.decal, DECAL_ROUGHNESS_METALNESS, p.weight);
    let emission = decal_share(in.decal, DECAL_EMISSION, p.weight);
    return DecalTargets(
        vec4f(p.albedo * albedo, p.metallic * rm),
        vec4f(p.normal * normal, p.roughness * rm),
        vec4f(p.emission * emission, 0.0),
    );
}
"#;

/// Which resource binding model a shader is written for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Variant {
    /// Per-pass bind groups at group 0; core WebGPU only.
    Portable,
    /// Every resource in a global binding array of group 0, addressed by slot; group 1 holds
    /// the view and the pass's slot table.
    Bindless,
}

/// A shader of one variant.
pub(crate) struct Shader {
    pub source: String,
    /// Bindless: for each binding of the portable form, the global array it moved to (`None`
    /// for the view, which moved to group 1). Empty for the portable variant.
    pub arrays: Vec<Option<u32>>,
}

/// Slots of each storage buffer array.
pub(crate) const BUFFER_SLOTS: u32 = 128;
/// Slots of each sampled or storage texture array.
pub(crate) const TEXTURE_SLOTS: u32 = 128;
/// Material textures, addressed by the texture index the renderer gives each `Texture` entity.
pub(crate) const MATERIAL_SLOTS: u32 = 1024;
/// Entries of a pass's slot table: one per portable binding.
pub(crate) const PASS_SLOTS: usize = 24;

fn variant(v: Variant, parts: &[&str]) -> Shader {
    let portable = parts.concat();
    match v {
        Variant::Portable => Shader {
            source: portable,
            arrays: vec![],
        },
        Variant::Bindless => bindless(&portable),
    }
}

const INSTANCE_CULL: &[&str] = &[PRELUDE, CULL_COMMON, INSTANCES];
const TRAVERSE_PARTS: &[&str] = &[PRELUDE, CULL_COMMON, TRAVERSE];
const CULL_PARTS: &[&str] = &[PRELUDE, CULL_COMMON, CULL];
const FINALIZE_PARTS: &[&str] = &[PRELUDE, FINALIZE];
const EXPAND_PARTS: &[&str] = &[PRELUDE, EXPAND];
const TRANSPARENT_PARTS: &[&str] = &[PRELUDE, TRANSPARENT_SLICES, GEOMETRY, TRANSPARENT];
const HZB_DEPTH_PARTS: &[&str] = &[HZB_FROM_DEPTH, HZB];
const HZB_MIP_PARTS: &[&str] = &[HZB_FROM_MIP, HZB];
const EXPOSURE_MEASURE_PARTS: &[&str] = &[PRELUDE, EXPOSURE_MEASURE];
const EXPOSURE_ADAPT_PARTS: &[&str] = &[PRELUDE, EXPOSURE_ADAPT];
const FXAA_PARTS: &[&str] = &[PRELUDE, FULLSCREEN, FXAA];
const UPSCALE_PARTS: &[&str] = &[PRELUDE, FULLSCREEN, UPSCALE];
const OVERLAY_DEPTH_PARTS: &[&str] = &[PRELUDE, FULLSCREEN, OVERLAY_DEPTH];
const SKY_PREFILTER_PARTS: &[&str] = &[PRELUDE, SHADE, SKY, CUBE, LOBE, SKY_PREFILTER];
const PROBE_PREFILTER_PARTS: &[&str] = &[PRELUDE, CUBE, LOBE, PROBE_FACES, PROBE_PREFILTER];
const DOF_PARTS: &[&str] = &[PRELUDE, DOF];
const MOTION_BLUR_PARTS: &[&str] = &[PRELUDE, MOTION, MOTION_BLUR];
const TAA_PARTS: &[&str] = &[PRELUDE, MOTION, TAA];
const SSR_PARTS: &[&str] = &[
    PRELUDE,
    SKY,
    SSR,
    SKY_AT_8,
    CUBE,
    SKY_LOOKUP,
    PROBE_CUBE_AT_10,
    PROBE_FACES,
    PROBE_LOOKUP,
    ENVIRONMENT,
];
const SSR_ADD_PARTS: &[&str] = &[PRELUDE, SSR_ADD];
const SSR_RESOLVE_PARTS: &[&str] = &[PRELUDE, MOTION, SSR_RESOLVE];
const BLOOM_BRIGHT_PARTS: &[&str] = &[PRELUDE, BLOOM, BLOOM_BRIGHT];
const BLOOM_DOWN_PARTS: &[&str] = &[PRELUDE, BLOOM, BLOOM_DOWN];
const BLOOM_UP_PARTS: &[&str] = &[PRELUDE, BLOOM, BLOOM_UP];
const RASTER_PARTS: &[&str] = &[PRELUDE, GEOMETRY, RASTER, CUTOUT];
const FORWARD_PARTS: &[&str] = &[
    PRELUDE,
    SRGB,
    SHADE,
    SHADING,
    GEOMETRY,
    FORWARD_CLUSTERS,
    FORWARD,
    FOG,
    SCENE_SHADOW_MAPS,
    CASCADE_BODIES,
    CUBE,
    SKY_LOOKUP,
    SKY,
    PROBE_FACES,
    PROBE_LOOKUP,
    ENVIRONMENT,
    ENVIRONMENT_LIGHT,
];
const FORWARD_DYNAMIC_PARTS: &[&str] = &[
    PRELUDE,
    SRGB,
    SHADE,
    SHADING,
    FORWARD_DYNAMIC,
    FORWARD,
    FOG,
    SCENE_SHADOW_MAPS,
    CASCADE_BODIES,
    CUBE,
    SKY_LOOKUP,
    SKY,
    PROBE_FACES,
    PROBE_LOOKUP,
    ENVIRONMENT,
    ENVIRONMENT_LIGHT,
];
const SHADOW_PARTS: &[&str] = &[PRELUDE, GEOMETRY, SHADOW_CLIP, SHADOW, CUTOUT];
const VELOCITY_PARTS: &[&str] = &[PRELUDE, VELOCITY];
const AO_PARTS: &[&str] = &[PRELUDE, AO, PIXEL_WORLD];
const AO_BLUR_PARTS: &[&str] = &[PRELUDE, AO_BLUR, PIXEL_WORLD];
const RESOLVE_PARTS: &[&str] = &[PRELUDE, SRGB, GEOMETRY, RESOLVE];
const LIGHTING_PARTS: &[&str] = &[
    PRELUDE,
    SHADE,
    SKY,
    SHADING,
    LIGHTING,
    FOG,
    UNSHADOWED,
    SKY_AT_9,
    CUBE,
    SKY_LOOKUP,
    PROBE_AT_10,
    PROBE_FACES,
    PROBE_LOOKUP,
    ENVIRONMENT,
    ENVIRONMENT_LIGHT,
    UNSHADOWED_LOCAL,
];
const LIGHTING_SCENE_SHADOWED_PARTS: &[&str] = &[
    PRELUDE,
    SHADE,
    SKY,
    SHADING,
    LIGHTING,
    FOG,
    SCENE_SHADOW_MAPS,
    CASCADE_BODIES,
    SKY_AT_13,
    CUBE,
    SKY_LOOKUP,
    PROBE_AT_14,
    PROBE_FACES,
    PROBE_LOOKUP,
    ENVIRONMENT,
    ENVIRONMENT_LIGHT,
];
/// A lighting variant that binds no shadow atlas: nothing blocks a local light.
const UNSHADOWED_LOCAL: &str = r#"
fn local_visibility(position: vec3f, n: vec3f, index: u32) -> f32 {
    return 1.0;
}
"#;

/// The side of a shadow atlas tile in texels, and how many tiles lie across and down the atlas.
pub(crate) const ATLAS_TILE: u32 = 1024;
pub(crate) const ATLAS_COLUMNS: u32 = 4;
pub(crate) const ATLAS_ROWS: u32 = 2;
/// Where a point light's six faces lie from the first tile of its block, three across and two
/// down: the faces looking down +X, -X, +Y, -Y, +Z and -Z.
pub(crate) const POINT_FACE_TILES: [usize; 6] = {
    let c = ATLAS_COLUMNS as usize;
    [0, 1, 2, c, c + 1, c + 2]
};
/// The tangent of half the field of view a point light's face is drawn with: a quarter turn and
/// `POINT_FACE_GUARD` texels more on every side, so the filter's taps around any direction the face
/// is chosen for lie inside its own tile.
pub(crate) const POINT_FACE_TAN: f32 =
    ATLAS_TILE as f32 / (ATLAS_TILE - 2 * POINT_FACE_GUARD) as f32;
/// Texels drawn past each edge of a point light's face: the filter reads two beyond the texel a
/// surface falls in.
const POINT_FACE_GUARD: u32 = 4;

/// The shadow atlas at portable binding `binding`, and the lookup of a local light in the tile it
/// holds. The pass binds the light list as `lights`.
fn local_shadows(binding: usize) -> String {
    r#"
@group(0) @binding(@BINDING@) var shadow_atlas: texture_depth_2d;

const ATLAS_TILE: i32 = @TILE@;
const ATLAS_COLUMNS: i32 = @COLUMNS@;
const POINT_FACE_TAN: f32 = @FACE_TAN@;

// The share of light `index` reaching `position`, from the texels around it in the tile the light
// holds: the cascades' 4 x 4 filter, in the light's own projection, whose field of view is a
// spot's cone or a point light's face. A light that holds no tile arrives whole.
fn local_visibility(position: vec3f, n: vec3f, index: u32) -> f32 {
    let light = lights[index];
    var tile = i32(light.shadow.w) - 1;
    let strength = clamp(light.shadow.x, 0.0, 1.0);
    if tile < 0 || strength <= 0.0 || textureDimensions(shadow_atlas).x < 2u {
        return 1.0;
    }
    // The frame the tile was drawn in, built from the record as the renderer builds it: a spot's
    // down the cone's axis, half the field of view its outer angle, never more than eighty
    // degrees; a point light's down the axis of the face the surface lies in.
    let point = light.position.w < 1.5;
    let d = position - light.position.xyz;
    var forward = light.cone.xyz;
    var tan_half = tan(clamp(acos(clamp(light.cone.w, -1.0, 1.0)), 0.005, radians(80.0)));
    // A texel of the tile is as wide as the view is where the surface stands, so the offsets that
    // keep the surface out of its own shadow are taken at its distance from the light: taken at
    // the end of the range they would hide the shadow of anything thin and near.
    var along = max(dot(d, forward), 0.0);
    if point {
        tan_half = POINT_FACE_TAN;
        along = max(max(abs(d.x), abs(d.y)), abs(d.z));
    }
    let reach = max(light.color.w, 0.1);
    let texel = 2.0 * tan_half / f32(ATLAS_TILE) * along;
    // The tile's casters are cut to the light's level of detail and this surface to the eye's,
    // which may be coarser: a coarser cut of a rounded surface lies inside the finer one by up to
    // the error the eye's cut allows here, so the surface is moved out by that much as well.
    let slack = view.viewport.w * max(length(position - view.eye.xyz), view.eye.w) / view.viewport.z;
    let p = d + (1.5 * texel + slack) * n;
    // A point light's face is the dominant axis of the moved point, its tile that face's place in
    // the block.
    if point {
        let a = abs(p);
        var axis = 2;
        if a.x >= a.y && a.x >= a.z {
            axis = 0;
        } else if a.y >= a.z {
            axis = 1;
        }
        let positive = p[axis] >= 0.0;
        forward = vec3f(0.0);
        forward[axis] = select(-1.0, 1.0, positive);
        let face = 2 * axis + select(1, 0, positive);
        tile += face % 3 + face / 3 * ATLAS_COLUMNS;
    }
    var hint = vec3f(0.0, 1.0, 0.0);
    if abs(forward.y) > 0.99 {
        hint = vec3f(0.0, 0.0, 1.0);
    }
    let right = normalize(cross(forward, hint));
    let up = cross(right, forward);
    let ahead = dot(p, forward);
    // Behind the light there is nothing to read.
    if ahead <= 0.0 {
        return 1.0;
    }
    // Where the rasteriser put it: the perspective divide, then the tile's own texels.
    let ndc = vec2f(dot(p, right), dot(p, up)) / (ahead * tan_half);
    let uv = vec2f(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
    if any(uv < vec2f(0.0)) || any(uv >= vec2f(1.0)) {
        return 1.0;
    }
    // The tile holds distance from the light over its reach, so compare on that scale.
    let distance = ahead / reach;
    // As for the cascades, the offset a texel needs grows where the surface grazes the light.
    let away = normalize(position - light.position.xyz);
    let cosine = clamp(abs(dot(n, away)), 0.05, 1.0);
    let bias = (light.shadow.y + 2.0 * texel / cosine) / reach;
    let f = uv * f32(ATLAS_TILE) - 0.5;
    let base = vec2i(floor(f)) - 1;
    let t = fract(f);
    // The filter reads inside the tile alone: past its edge lie another light's texels.
    let origin = vec2i(tile % ATLAS_COLUMNS, tile / ATLAS_COLUMNS) * ATLAS_TILE;
    var wx = array<f32, 4>(1.0 - t.x, 1.0, 1.0, t.x);
    var wy = array<f32, 4>(1.0 - t.y, 1.0, 1.0, t.y);
    var lit = 0.0;
    for (var y = 0; y < 4; y++) {
        for (var x = 0; x < 4; x++) {
            let at = origin + clamp(base + vec2i(x, y), vec2i(0), vec2i(ATLAS_TILE - 1));
            let caster = textureLoad(shadow_atlas, at, 0);
            if caster >= 1.0 || distance <= caster + bias {
                lit += wx[x] * wy[y];
            }
        }
    }
    return mix(1.0, lit / 9.0, strength);
}
"#
    .replace("@BINDING@", &binding.to_string())
    .replace("@TILE@", &ATLAS_TILE.to_string())
    .replace("@COLUMNS@", &ATLAS_COLUMNS.to_string())
    .replace("@FACE_TAN@", &format!("{POINT_FACE_TAN:?}"))
}

const ORDER_TRANSPARENT_PARTS: &[&str] = &[PRELUDE, TRANSPARENT_SLICES, ORDER_TRANSPARENT];
const SORT_TRANSPARENT_PARTS: &[&str] = &[PRELUDE, TRANSPARENT_SLICES, SORT_TRANSPARENT];
const SPLIT_TRANSPARENT_PARTS: &[&str] = &[PRELUDE, TRANSPARENT_SLICES, SPLIT_TRANSPARENT];

/// Counts the gathered triangles by slice of depth, gives each slice its room, and moves each
/// triangle into the room of its slice.
const ORDER_TRANSPARENT: &str = r#"
// Where the frame's counters keep `dropped_transparent`.
const DROPPED_TRANSPARENT: u32 = 22u;

@group(0) @binding(0) var<storage, read_write> list: array<u32>;
@group(0) @binding(1) var<storage, read_write> slices: array<atomic<u32>>;
@group(0) @binding(2) var<storage, read_write> counters: array<atomic<u32>>;

// One thread per gathered triangle: its depth becomes its key, and its slice counts it.
@compute @workgroup_size(128)
fn transparent_count(@builtin(global_invocation_id) id: vec3u) {
    let i = id.x;
    if i >= min(list[LIST_GATHERED], TRANSPARENT_TOTAL) {
        return;
    }
    // The key is computed here once, so every later pass reads the same one.
    let key = transparent_key(bitcast<f32>(list[LIST_KEYS + i]), list[LIST_FARTHEST]);
    list[LIST_KEYS + i] = key;
    atomicAdd(&slices[SLICE_COUNTS + (key >> 8u)], 1u);
}

// What ordering a slice of `n` triangles costs, in comparisons. Past the largest slice the budget
// pays for it is more than the whole budget, and the square of that still fits a word.
fn sort_cost(n: u32) -> u32 {
    let m = min(n, 16385u);
    return m * m;
}

// The largest whole number whose square is at most `x`.
fn whole_root(x: u32) -> u32 {
    var r = u32(sqrt(f32(x)));
    while r * r > x {
        r -= 1u;
    }
    while (r + 1u) * (r + 1u) <= x {
        r += 1u;
    }
    return r;
}

// Gives each slice its room, nearest first, in two passes of one workgroup, each thread taking
// 512 slices in a row. This one adds up what a thread's slices hold and what ordering them costs,
// so the next can tell where a thread's slices start without walking the nearer ones.
@compute @workgroup_size(128)
fn transparent_sum(@builtin(local_invocation_index) lane: u32) {
    let first = lane * (TRANSPARENT_BUCKETS / 128u);
    var triangles = 0u;
    var cost = 0u;
    for (var s = first; s < first + TRANSPARENT_BUCKETS / 128u; s++) {
        let n = atomicLoad(&slices[SLICE_COUNTS + s]);
        triangles += n;
        cost = min(cost + sort_cost(n), TRANSPARENT_SORT_BUDGET + 1u);
    }
    atomicStore(&slices[SLICE_SUMS + 2u * lane], triangles);
    atomicStore(&slices[SLICE_SUMS + 2u * lane + 1u], cost);
}

// A slice starts where the nearer ones end. The comparisons are paid for nearest first as well:
// a slice the budget still covers keeps every triangle, the first one it does not cover keeps as
// many as what is left pays for, and the slices behind that one keep none. What is not kept is
// counted.
@compute @workgroup_size(128)
fn transparent_place(@builtin(local_invocation_index) lane: u32) {
    let gathered = list[LIST_GATHERED];
    let first = lane * (TRANSPARENT_BUCKETS / 128u);
    // Where this thread's slices start, and what the nearer ones spent. While that is within the
    // budget every nearer slice kept all it counted, so the start is the sum of the counts.
    var begin = 0u;
    var spent = 0u;
    for (var t = 0u; t < lane; t++) {
        begin += atomicLoad(&slices[SLICE_SUMS + 2u * t]);
        let cost = atomicLoad(&slices[SLICE_SUMS + 2u * t + 1u]);
        spent = min(spent + cost, TRANSPARENT_SORT_BUDGET + 1u);
    }
    var kept = 0u;
    var dropped = 0u;
    for (var s = first; s < first + TRANSPARENT_BUCKETS / 128u; s++) {
        let n = atomicLoad(&slices[SLICE_COUNTS + s]);
        var keep = 0u;
        if spent <= TRANSPARENT_SORT_BUDGET {
            let after = spent + sort_cost(n);
            if after <= TRANSPARENT_SORT_BUDGET {
                keep = n;
            } else {
                keep = whole_root(TRANSPARENT_SORT_BUDGET - spent);
            }
            spent = min(after, TRANSPARENT_SORT_BUDGET + 1u);
        }
        atomicStore(&slices[SLICE_BEGINS + s], begin + kept);
        atomicStore(&slices[SLICE_KEPT + s], keep);
        // The count is spent; the same word now tells the next triangle moved in where it goes.
        atomicStore(&slices[SLICE_COUNTS + s], 0u);
        kept += keep;
        dropped += n - keep;
    }
    // The forward pass's draw. The ordered list ends where its region does, farthest first, so
    // the draw starts as many triangles before that end as are kept: each thread takes its own
    // off, and the first puts the end in. The word wraps on the way and ends right.
    atomicAdd(&slices[0], 3u * kept);
    atomicSub(&slices[2], 3u * kept);
    if lane == 0u {
        atomicStore(&slices[1], 1u);
        atomicAdd(&slices[2], 3u * (LIST_ENTRIES + TRANSPARENT_TOTAL));
        // What the gather met past the total was never listed.
        dropped += gathered - min(gathered, TRANSPARENT_TOTAL);
    }
    atomicAdd(&counters[DROPPED_TRANSPARENT], dropped);
}

// One thread per gathered triangle: it takes the next place in its slice's room. A triangle its
// slice does not keep goes nowhere. The place within the slice is whichever the atomic gave: the
// pass after this one puts the slice in order.
@compute @workgroup_size(128)
fn transparent_scatter(@builtin(global_invocation_id) id: vec3u) {
    let i = id.x;
    if i >= min(list[LIST_GATHERED], TRANSPARENT_TOTAL) {
        return;
    }
    let key = list[LIST_KEYS + i];
    let s = key >> 8u;
    let at = atomicAdd(&slices[SLICE_COUNTS + s], 1u);
    if at >= atomicLoad(&slices[SLICE_KEPT + s]) {
        return;
    }
    let place = atomicLoad(&slices[SLICE_BEGINS + s]) + at;
    list[LIST_PLACED + place] = list[LIST_ENTRIES + i];
    list[LIST_PLACED_KEYS + place] = key;
}
"#;

/// Puts each slice's entries in depth order.
///
/// The gather and the move into slices both place with an atomic, so an entry sits wherever the
/// atomics happened to resolve and blending is order-dependent -- which makes two runs of one
/// scene differ from each other. This gives each entry a place counted from the entries
/// themselves, so the order stops coming from the atomics.
const SORT_TRANSPARENT: &str = r#"
@group(0) @binding(0) var<storage, read_write> list: array<u32>;
@group(0) @binding(1) var<storage, read> slices: array<u32>;
// What an entry's cluster slot holds. The slot is wherever the culling pass's atomics put the
// cluster; the instance and the cluster it names are the scene's own.
@group(0) @binding(2) var<storage, read> visible: array<vec4u>;

// Whether entry `a` is drawn before entry `b` at the same depth, which the triangles either side
// of a mesh's own symmetry are: by instance, then cluster, then the triangle's place in it. None
// of the three depends on the order anything arrived in, so the order is total and the same every
// run.
fn tie_before(a: u32, b: u32) -> bool {
    let of_a = visible[a >> 7u].xy;
    let of_b = visible[b >> 7u].xy;
    if of_a.x != of_b.x {
        return of_a.x < of_b.x;
    }
    if of_a.y != of_b.y {
        return of_a.y < of_b.y;
    }
    return (a & 127u) < (b & 127u);
}

// One thread per kept triangle. Its place in the frame's order is how many are drawn after it:
// every triangle of a nearer slice, which is where its own slice begins, and those of its own
// slice with a smaller key, or the same key and a later turn. The list is written from the end of
// its region down, so the forward pass reads it farthest first.
@compute @workgroup_size(128)
fn transparent_sort(@builtin(global_invocation_id) id: vec3u) {
    let i = id.x;
    if i >= slices[0] / 3u {
        return;
    }
    let entry = list[LIST_PLACED + i];
    let key = list[LIST_PLACED_KEYS + i];
    let first = slices[SLICE_BEGINS + (key >> 8u)];
    let end = first + slices[SLICE_KEPT + (key >> 8u)];
    var after = first;
    for (var j = first; j < end; j++) {
        let other = list[LIST_PLACED_KEYS + j];
        if other < key || (other == key && tie_before(entry, list[LIST_PLACED + j])) {
            after += 1u;
        }
    }
    list[LIST_ENTRIES + TRANSPARENT_TOTAL - 1u - after] = entry;
}
"#;

/// Splits the ordered list's draw where the see-through dynamic meshes go between its triangles.
const SPLIT_TRANSPARENT: &str = r#"
@group(0) @binding(0) var<uniform> view: View;
@group(0) @binding(1) var<storage, read> list: array<u32>;
@group(0) @binding(2) var<storage, read> slices: array<u32>;
// The see-through dynamic meshes in the order they are drawn, farthest first: the x of the first
// entry is how many there are, and each entry after it the middle of one.
@group(0) @binding(3) var<storage, read> middles: array<vec4f>;
// A draw (vertex count, instance count, first vertex, first instance) of the list for each mesh
// and one more: the triangles drawn before the first mesh, then those between it and the next,
// and so on, and last those after the last mesh.
@group(0) @binding(4) var<storage, read_write> splits: array<u32>;

// How many of the `kept` triangles of the list lie nearer than the point `p`, by its key against
// theirs: a mesh is drawn after the whole of the slice its middle falls in.
fn nearer_than(p: vec3f, kept: u32) -> u32 {
    let clip = view.clip_from_world * vec4f(p, 1.0);
    let depth = clamp(clip.z / max(clip.w, 1e-6), 1e-30, 1.0);
    // Farther than the farthest triangle: every one of them lies nearer.
    if depth <= bitcast<f32>(~list[LIST_FARTHEST]) {
        return kept;
    }
    let key = transparent_key(depth, list[LIST_FARTHEST]);
    return min(slices[SLICE_BEGINS + (key >> 8u)], kept);
}

// One thread: the meshes are few, and each split is a lookup.
@compute @workgroup_size(1)
fn transparent_split() {
    // The whole list's draw, which is empty when nothing was gathered.
    let kept = slices[0] / 3u;
    let first = slices[2];
    let meshes = u32(middles[0].x);
    var drawn = 0u;
    for (var i = 0u; i <= meshes; i++) {
        var until = kept;
        if i < meshes {
            // Never before what is drawn already: a mesh listed after another is never drawn
            // before it, whatever its middle says.
            until = max(drawn, kept - nearer_than(middles[i + 1u].xyz, kept));
        }
        splits[4u * i] = 3u * (until - drawn);
        splits[4u * i + 1u] = 1u;
        splits[4u * i + 2u] = first + 3u * drawn;
        splits[4u * i + 3u] = 0u;
        drawn = until;
    }
}
"#;

/// The grid every light loop walks instead of every light in the frame. Declared here as well as
/// in the renderer because the shader source spells them.
use crate::gpu::{LIGHT_OCTAVES, LIGHT_SLICES, LIGHT_TILES};

/// The cluster grid of a pass that walks lights: two storage buffers at `first` and the binding
/// after it.
fn light_grid(first: usize) -> String {
    // Substituted rather than formatted, because the shader is full of braces.
    let source = r#"
const LIGHT_TILES: u32 = @TILES@u;
const LIGHT_SLICES: u32 = @SLICES@u;
const LIGHT_OCTAVES: f32 = @OCTAVES@;
// A cluster's count when the list had no room for its lights.
const LIGHT_SENTINEL: u32 = 0xFFFFFFFFu;
// Per cluster, where its lights start in the list and how many there are.
@group(0) @binding(@FIRST@) var<storage, read> light_runs: array<u32>;
@group(0) @binding(@COUNTS@) var<storage, read> light_indices: array<u32>;

// The lights that reach the cluster `position` falls in: where they start in the list, and how
// many there are. A cluster is a tile of the screen and a slice of the view's depth, so a light
// far behind the surface is not visited just because it lands in the same part of the screen.
// The grid was built without the frame's sub-pixel jitter, so the tile is found without it.
fn light_run(position: vec3f) -> vec2u {
    let here = view.clip_from_world * vec4f(position, 1.0);
    let ndc = here.xy / max(here.w, 1e-6) - view.jitter.xy;
    let t = floor((ndc * 0.5 + vec2f(0.5)) * f32(LIGHT_TILES));
    let tile = vec2u(clamp(t, vec2f(0.0), vec2f(f32(LIGHT_TILES) - 1.0)));
    let along = log2(max(here.w, 1.0)) / LIGHT_OCTAVES * f32(LIGHT_SLICES);
    let s = min(u32(floor(along)), LIGHT_SLICES - 1u);
    let at = (s * LIGHT_TILES + tile.y) * LIGHT_TILES + tile.x;
    return vec2u(light_runs[2u * at], light_runs[2u * at + 1u]);
}

// How many lights this pixel walks, and which one is the k-th. A cluster the list had no room
// for says so, and the answer is every light in the frame.
fn light_count(run: vec2u) -> u32 {
    return select(run.y, view.counts.y, run.y == LIGHT_SENTINEL);
}

fn light_at(run: vec2u, k: u32) -> u32 {
    if run.y == LIGHT_SENTINEL {
        return k;
    }
    return light_indices[run.x + k];
}

// What the light complexity view shows for a loop: red how many lights it walked, which is what it
// paid, and green how many of them reached the surface, which is what it is shaded by. Out of 32
// rather than out of the lights there are, so the counts read the same in every scene.
fn light_complexity(walked: u32, reaching: u32) -> vec3f {
    return vec3f(clamp(vec2f(f32(walked), f32(reaching)) / 32.0, vec2f(0.0), vec2f(1.0)), 0.0);
}
"#;
    source
        .replace("@TILES@", &LIGHT_TILES.to_string())
        .replace("@SLICES@", &LIGHT_SLICES.to_string())
        .replace("@OCTAVES@", &format!("{LIGHT_OCTAVES:?}"))
        .replace("@FIRST@", &first.to_string())
        .replace("@COUNTS@", &(first + 1).to_string())
}

const TONEMAP_PARTS: &[&str] = &[PRELUDE, SRGB, FULLSCREEN, TONEMAP, CUBE, SKY_LOOKUP];
const PRESENT_PARTS: &[&str] = &[SRGB, FULLSCREEN, PRESENT];
const DEBUG_DRAW_PARTS: &[&str] = &[PRELUDE, SRGB, SHADOW_CLIP, DEBUG_DRAW];
const STRANDS_PARTS: &[&str] = &[
    PRELUDE,
    SHADE,
    SHADOW_CLIP,
    STRANDS,
    SHADING,
    CUBE,
    SKY_LOOKUP,
    FOG,
    CASCADE_BODIES,
];
const DYNAMIC_MESHES_PARTS: &[&str] = &[PRELUDE, SHADOW_CLIP, DYNAMIC_MESHES];
const DECALS_PARTS: &[&str] = &[PRELUDE, SRGB, DECALS];
const UI_PARTS: &[&str] = &[PRELUDE, SRGB, UI];

/// Every pass shader's portable parts, in the order that numbers the global arrays.
const ALL_PARTS: [&[&str]; 40] = [
    INSTANCE_CULL,
    TRAVERSE_PARTS,
    CULL_PARTS,
    FINALIZE_PARTS,
    EXPAND_PARTS,
    TRANSPARENT_PARTS,
    HZB_DEPTH_PARTS,
    HZB_MIP_PARTS,
    RASTER_PARTS,
    FORWARD_PARTS,
    FORWARD_DYNAMIC_PARTS,
    SPLIT_TRANSPARENT_PARTS,
    RESOLVE_PARTS,
    LIGHTING_PARTS,
    TONEMAP_PARTS,
    PRESENT_PARTS,
    DEBUG_DRAW_PARTS,
    STRANDS_PARTS,
    DYNAMIC_MESHES_PARTS,
    UI_PARTS,
    BLOOM_BRIGHT_PARTS,
    BLOOM_DOWN_PARTS,
    BLOOM_UP_PARTS,
    EXPOSURE_MEASURE_PARTS,
    EXPOSURE_ADAPT_PARTS,
    FXAA_PARTS,
    DOF_PARTS,
    SHADOW_PARTS,
    LIGHTING_SCENE_SHADOWED_PARTS,
    VELOCITY_PARTS,
    MOTION_BLUR_PARTS,
    TAA_PARTS,
    SSR_PARTS,
    SSR_ADD_PARTS,
    SSR_RESOLVE_PARTS,
    UPSCALE_PARTS,
    SKY_PREFILTER_PARTS,
    OVERLAY_DEPTH_PARTS,
    DECALS_PARTS,
    PROBE_PREFILTER_PARTS,
];

pub(crate) fn instance_cull(v: Variant) -> Shader {
    variant(v, INSTANCE_CULL)
}
pub(crate) fn traverse(v: Variant) -> Shader {
    variant(v, TRAVERSE_PARTS)
}
pub(crate) fn cull(v: Variant) -> Shader {
    variant(v, CULL_PARTS)
}
pub(crate) fn finalize(v: Variant) -> Shader {
    variant(v, FINALIZE_PARTS)
}
pub(crate) fn expand(v: Variant) -> Shader {
    variant(v, EXPAND_PARTS)
}
pub(crate) fn transparent(v: Variant) -> Shader {
    variant(v, TRANSPARENT_PARTS)
}
pub(crate) fn hzb_from_depth(v: Variant) -> Shader {
    variant(v, HZB_DEPTH_PARTS)
}
pub(crate) fn hzb_from_mip(v: Variant) -> Shader {
    variant(v, HZB_MIP_PARTS)
}
/// The forward pass: the light grid at 16 and 17, the prefiltered sky at 18, then the material
/// images (19 and 20 on the portable variant), then the shadow atlas, the probes and the probe
/// array last, so on the bindless path the slot table ends at 21.
const FORWARD_GRID: usize = 16;
pub(crate) fn forward(v: Variant) -> Shader {
    forward_of(v, FORWARD_PARTS)
}
/// The forward pass's shader with the dynamic meshes' vertex stage.
pub(crate) fn forward_dynamic(v: Variant) -> Shader {
    forward_of(v, FORWARD_DYNAMIC_PARTS)
}
fn forward_of(v: Variant, parts: &[&'static str]) -> Shader {
    let atlas_at = match v {
        Variant::Portable => FORWARD_GRID + 5,
        Variant::Bindless => FORWARD_GRID + 3,
    };
    let atlas = local_shadows(atlas_at);
    let probes = format!(
        "@group(0) @binding({}) var<storage, read> probes: array<Probe>;\n",
        atlas_at + 1
    );
    let cube = probe_cube(atlas_at + 2);
    let mut parts = parts.to_vec();
    parts.push(&atlas);
    parts.push(&probes);
    parts.push(&cube);
    let mut shader = lit(v, &parts, FORWARD_GRID);
    shader.source += &material_fetch(v, FORWARD_GRID + 3);
    shader
}

/// The material texture fetch a pass needs to sample the images a material names. Portable, a
/// texture array with a layer per texture; bindless, the binding array the renderer writes once
/// per uploaded texture. `first` is the portable binding the array takes; the sampler follows it.
fn material_fetch(v: Variant, first: usize) -> String {
    match v {
        Variant::Portable => format!(
            "
@group(0) @binding({first}) var material_textures: texture_2d_array<f32>;
@group(0) @binding({sampler}) var material_sampler: sampler;

fn sample_material(texture: u32, uv: vec2f, ddx: vec2f, ddy: vec2f) -> vec4f {{
    let s = view.texture_scale.x;
    return textureSampleGrad(material_textures, material_sampler, uv, texture, ddx * s, ddy * s);
}}
",
            sampler = first + 1
        ),
        Variant::Bindless => format!(
            "
@group(0) @binding({material}) var material_textures: binding_array<texture_2d<f32>, {MATERIAL_SLOTS}>;
@group(0) @binding({sampler}) var material_samplers: binding_array<sampler, 1>;

fn sample_material(texture: u32, uv: vec2f, ddx: vec2f, ddy: vec2f) -> vec4f {{
    let s = view.texture_scale.x;
    return textureSampleGrad(material_textures[texture], material_samplers[0], uv, ddx * s, ddy * s);
}}
",
            material = material_binding(),
            sampler = material_binding() + 1,
        ),
    }
}
pub(crate) fn raster(v: Variant) -> Shader {
    let mut shader = variant(v, RASTER_PARTS);
    shader.source += &material_fetch(v, 9);
    shader
}
/// Material resolve; only its texture fetch differs between the variants.
pub(crate) fn resolve(v: Variant) -> Shader {
    let mut shader = variant(v, RESOLVE_PARTS);
    shader.source += &material_fetch(v, 12);
    shader
}

const PICK: &str = r#"
@group(0) @binding(0) var visibility: texture_2d<u32>;
@group(0) @binding(1) var depth: texture_depth_2d;
@group(0) @binding(2) var<storage, read> visible: array<vec4u>;
@group(0) @binding(3) var<storage, read_write> picks: array<vec4u>;

@compute @workgroup_size(32)
fn pick(@builtin(global_invocation_id) id: vec3u) {
    if id.x >= picks[0].x { return; }
    let at = id.x + 1u;
    let point = vec2i(picks[at].xy);
    let triangle = textureLoad(visibility, point, 0).x;
    var instance = triangle;
    if triangle < DYNAMIC_MESH {
        instance = visible[triangle >> 7u].x;
    }
    picks[at].z = instance;
    picks[at].w = bitcast<u32>(textureLoad(depth, point, 0));
}
"#;

pub(crate) fn pick(v: Variant) -> Shader {
    variant(v, &[PRELUDE, PICK])
}

const HIGHLIGHT: &str = r#"
@group(0) @binding(0) var visibility: texture_2d<u32>;
@group(0) @binding(1) var<storage, read> visible: array<vec4u>;
@group(0) @binding(2) var<storage, read> instances: array<Instance>;
@group(0) @binding(3) var<storage, read> dynamic_draws: array<u32>;

fn slot_at(point: vec2i) -> u32 {
    if any(point < vec2i(0)) || any(point >= vec2i(textureDimensions(visibility))) {
        return NO_TRIANGLE;
    }
    let triangle = textureLoad(visibility, point, 0).x;
    if triangle >= DYNAMIC_MESH { return triangle; }
    return visible[triangle >> 7u].x;
}

fn outline_color(slot: u32) -> vec4f {
    if slot < DYNAMIC_MESH { return instances[slot].highlight; }
    let i = 6u * (slot - DYNAMIC_MESH) + 2u;
    return bitcast<vec4f>(vec4u(
        dynamic_draws[i], dynamic_draws[i + 1u], dynamic_draws[i + 2u], dynamic_draws[i + 3u],
    ));
}

@fragment
fn highlight(@builtin(position) pixel: vec4f) -> @location(0) vec4f {
    let point = vec2i(pixel.xy);
    let center = slot_at(point);
    for (var y = -1; y <= 1; y++) {
        for (var x = -1; x <= 1; x++) {
            let slot = slot_at(point + vec2i(x, y));
            if slot != center && slot != NO_TRIANGLE {
                let color = outline_color(slot);
                if color.a > 0.0 {
                    let alpha = clamp(color.a, 0.0, 1.0);
                    return vec4f(color.rgb * alpha, alpha);
                }
            }
        }
    }
    discard;
    return vec4f(0.0);
}
"#;

pub(crate) fn highlight(v: Variant) -> Shader {
    variant(v, &[PRELUDE, FULLSCREEN, HIGHLIGHT])
}

/// A shader that walks lights: its parts, then the light grid at `grid` and the binding after it.
fn lit(v: Variant, parts: &[&str], grid: usize) -> Shader {
    let grid = light_grid(grid);
    let mut parts = parts.to_vec();
    parts.push(&grid);
    variant(v, &parts)
}
/// A lighting variant: its parts, the light grid at `grid` and the probe array after the grid's
/// two, last so every binding before it keeps its number.
fn lighting_variant(v: Variant, parts: &[&str], grid: usize) -> Shader {
    let cube = probe_cube(grid + 2);
    let mut parts = parts.to_vec();
    parts.push(&cube);
    lit(v, &parts, grid)
}
pub(crate) fn lighting(v: Variant) -> Shader {
    lighting_variant(v, LIGHTING_PARTS, 11)
}
pub(crate) fn lighting_scene_shadowed(v: Variant) -> Shader {
    // The atlas at the binding after the probes' own.
    let atlas = local_shadows(15);
    let mut parts = LIGHTING_SCENE_SHADOWED_PARTS.to_vec();
    parts.push(&atlas);
    lighting_variant(v, &parts, 16)
}
pub(crate) fn ao(v: Variant) -> Shader {
    variant(v, AO_PARTS)
}
pub(crate) fn ao_blur(v: Variant) -> Shader {
    variant(v, AO_BLUR_PARTS)
}
pub(crate) fn ssr(v: Variant) -> Shader {
    variant(v, SSR_PARTS)
}
pub(crate) fn ssr_resolve(v: Variant) -> Shader {
    variant(v, SSR_RESOLVE_PARTS)
}
pub(crate) fn ssr_add(v: Variant) -> Shader {
    variant(v, SSR_ADD_PARTS)
}
pub(crate) fn taa(v: Variant) -> Shader {
    variant(v, TAA_PARTS)
}
pub(crate) fn motion_blur(v: Variant) -> Shader {
    variant(v, MOTION_BLUR_PARTS)
}
/// The shadow passes: the cutout range's fragment stage samples the material images as the raster
/// pass's does, at the same bindings.
pub(crate) fn shadow(v: Variant) -> Shader {
    let mut shader = variant(v, SHADOW_PARTS);
    shader.source += &material_fetch(v, 9);
    shader
}
/// Counts the gathered transparent triangles by depth slice and moves each into its slice's room.
pub(crate) fn order_transparent(v: Variant) -> Shader {
    variant(v, ORDER_TRANSPARENT_PARTS)
}
/// Puts each depth slice's transparent entries in order, so blending does not depend on the order
/// the atomics before it produced.
pub(crate) fn sort_transparent(v: Variant) -> Shader {
    variant(v, SORT_TRANSPARENT_PARTS)
}
pub(crate) fn split_transparent(v: Variant) -> Shader {
    variant(v, SPLIT_TRANSPARENT_PARTS)
}
pub(crate) fn velocity(v: Variant) -> Shader {
    variant(v, VELOCITY_PARTS)
}
pub(crate) fn tonemap(v: Variant) -> Shader {
    variant(v, TONEMAP_PARTS)
}
pub(crate) fn bloom_bright(v: Variant) -> Shader {
    variant(v, BLOOM_BRIGHT_PARTS)
}
pub(crate) fn bloom_down(v: Variant) -> Shader {
    variant(v, BLOOM_DOWN_PARTS)
}
pub(crate) fn bloom_up(v: Variant) -> Shader {
    variant(v, BLOOM_UP_PARTS)
}
pub(crate) fn exposure_measure(v: Variant) -> Shader {
    variant(v, EXPOSURE_MEASURE_PARTS)
}
pub(crate) fn exposure_adapt(v: Variant) -> Shader {
    variant(v, EXPOSURE_ADAPT_PARTS)
}
pub(crate) fn upscale(v: Variant) -> Shader {
    variant(v, UPSCALE_PARTS)
}
pub(crate) fn overlay_depth(v: Variant) -> Shader {
    variant(v, OVERLAY_DEPTH_PARTS)
}

pub(crate) fn fxaa(v: Variant) -> Shader {
    variant(v, FXAA_PARTS)
}
pub(crate) fn dof(v: Variant) -> Shader {
    variant(v, DOF_PARTS)
}
pub(crate) fn present(v: Variant) -> Shader {
    variant(v, PRESENT_PARTS)
}
pub(crate) fn debug_draw(v: Variant) -> Shader {
    let mut shader = variant(v, DEBUG_DRAW_PARTS);
    shader.source += &caster_entries("debug");
    shader
}
/// The strands, lit with the sun's cascades and the local lights' atlas, which follows the
/// cascades at 13.
pub(crate) fn strands(v: Variant) -> Shader {
    let atlas = local_shadows(13);
    let mut parts = STRANDS_PARTS.to_vec();
    parts.push(&atlas);
    let mut shader = lit(v, &parts, 6);
    shader.source += &caster_entries("strand");
    shader
}
pub(crate) fn dynamic_meshes(v: Variant) -> Shader {
    let mut shader = variant(v, DYNAMIC_MESHES_PARTS);
    shader.source += &caster_entries("dynamic");
    shader
}
/// The decal pass: the material images at 8 and 9 on the portable variant, as the surfaces'.
pub(crate) fn decals(v: Variant) -> Shader {
    let mut shader = variant(v, DECALS_PARTS);
    shader.source += &material_fetch(v, 8);
    shader
}
pub(crate) fn ui(v: Variant) -> Shader {
    ui_material(v, "return f.color;")
}
pub(crate) fn sky_prefilter(v: Variant) -> Shader {
    variant(v, SKY_PREFILTER_PARTS)
}
pub(crate) fn probe_prefilter(v: Variant) -> Shader {
    variant(v, PROBE_PREFILTER_PARTS)
}
/// The UI shader whose material function `ui_material(f: UiFragment) -> vec4f` has `body`.
/// The function comes first, so line `n` of `body` is line `n + 1` of the source.
pub(crate) fn ui_material(v: Variant, body: &str) -> Shader {
    let material = format!("fn ui_material(f: UiFragment) -> vec4f {{\n{body}\n}}\n");
    variant(v, &[&material, PRELUDE, SRGB, UI])
}

/// Every pass shader of one variant, by name.
#[cfg(test)]
pub(crate) fn all(v: Variant) -> Vec<(&'static str, Shader)> {
    vec![
        ("instance_cull", instance_cull(v)),
        ("traverse", traverse(v)),
        ("cull", cull(v)),
        ("finalize", finalize(v)),
        ("expand", expand(v)),
        ("transparent", transparent(v)),
        ("order_transparent", order_transparent(v)),
        ("sort_transparent", sort_transparent(v)),
        ("split_transparent", split_transparent(v)),
        ("hzb_from_depth", hzb_from_depth(v)),
        ("hzb_from_mip", hzb_from_mip(v)),
        ("raster", raster(v)),
        ("resolve", resolve(v)),
        ("pick", pick(v)),
        ("highlight", highlight(v)),
        ("lighting", lighting(v)),
        ("ao", ao(v)),
        ("ao_blur", ao_blur(v)),
        ("tonemap", tonemap(v)),
        ("present", present(v)),
        ("debug_draw", debug_draw(v)),
        ("strands", strands(v)),
        ("dynamic_meshes", dynamic_meshes(v)),
        ("decals", decals(v)),
        ("forward_dynamic", forward_dynamic(v)),
        ("ui", ui(v)),
        ("sky_prefilter", sky_prefilter(v)),
        ("probe_prefilter", probe_prefilter(v)),
        ("fxaa", fxaa(v)),
        ("overlay_depth", overlay_depth(v)),
        ("exposure_measure", exposure_measure(v)),
        ("exposure_adapt", exposure_adapt(v)),
        ("bloom_bright", bloom_bright(v)),
        ("bloom_down", bloom_down(v)),
        ("bloom_up", bloom_up(v)),
        ("forward", forward(v)),
        ("shadow", shadow(v)),
        ("lighting_scene_shadowed", lighting_scene_shadowed(v)),
        ("velocity", velocity(v)),
        ("motion_blur", motion_blur(v)),
        ("taa", taa(v)),
        ("ssr", ssr(v)),
        ("ssr_resolve", ssr_resolve(v)),
        ("ssr_add", ssr_add(v)),
        ("upscale", upscale(v)),
        ("dof", dof(v)),
    ]
}

/// One `@group(0) @binding(N) var<space> name: ty;` line of a portable shader.
struct Decl<'s> {
    binding: usize,
    space: &'s str,
    name: &'s str,
    ty: &'s str,
}

fn parse_decl(line: &str) -> Option<Decl<'_>> {
    let rest = line.strip_prefix("@group(0) @binding(")?;
    let (binding, rest) = rest.split_once(") var")?;
    let (space, rest) = match rest.strip_prefix('<') {
        Some(r) => r.split_once('>')?,
        None => ("", rest),
    };
    let (name, ty) = rest.trim().strip_suffix(';')?.split_once(':')?;
    Some(Decl {
        binding: binding.parse().ok()?,
        space,
        name: name.trim(),
        ty: ty.trim(),
    })
}

/// The address space a portable declaration has in the bindless variant. The view is the one
/// uniform a pass group carries; any other uniform is there to stay out of the portable variant's
/// eight storage buffers a stage, which the global arrays do not have, so it is read from the
/// buffer array like a storage buffer.
fn global_space<'a>(d: &Decl<'a>) -> &'a str {
    match (d.space, d.name) {
        ("uniform", "view") => "uniform",
        ("uniform", _) => "storage, read",
        (space, _) => space,
    }
}

/// The global arrays: one per distinct (address space, type) that portable shaders bind, except
/// the view, in order of first use. naga allows one variable per binding in an entry point, so
/// resources of one type share an array and differ by slot. Read from every shader part once,
/// because passes ask for it while they record.
fn global_arrays() -> &'static [(&'static str, &'static str)] {
    static ARRAYS: std::sync::LazyLock<Vec<(&str, &str)>> = std::sync::LazyLock::new(|| {
        let mut arrays = vec![];
        for part in ALL_PARTS.iter().flat_map(|parts| parts.iter()) {
            for d in part.lines().filter_map(parse_decl) {
                let space = global_space(&d);
                if space != "uniform" && !arrays.contains(&(space, d.ty)) {
                    arrays.push((space, d.ty));
                }
            }
        }
        arrays
    });
    &ARRAYS
}

/// The binding of the material texture array; the sampler array follows it.
pub(crate) fn material_binding() -> u32 {
    global_arrays().len() as u32
}

/// Group 0 of the bindless variant: the global arrays, then the material textures and the
/// sampler.
pub(crate) fn bindless_layout() -> Vec<BindGroupLayoutEntry> {
    let all = ShaderStages::VERTEX | ShaderStages::FRAGMENT | ShaderStages::COMPUTE;
    let sampled = |sample_type| BindingKind::SampledTexture {
        sample_type,
        dimension: ViewDimension::D2,
    };
    let storage_buffer = |read_only| BindingKind::StorageBuffer {
        read_only,
        dynamic_offset: false,
    };
    let mut entries: Vec<_> = global_arrays()
        .iter()
        .map(|&(space, ty)| match (space, ty) {
            ("storage, read", _) => (storage_buffer(true), all, BUFFER_SLOTS),
            ("storage, read_write", _) => {
                (storage_buffer(false), ShaderStages::COMPUTE, BUFFER_SLOTS)
            }
            ("", "texture_2d<f32>") => (sampled(SampleType::UnfilterableFloat), all, TEXTURE_SLOTS),
            ("", "texture_2d<u32>") => (sampled(SampleType::Uint), all, TEXTURE_SLOTS),
            ("", "texture_depth_2d") => (sampled(SampleType::Depth), all, TEXTURE_SLOTS),
            // A sampled array: read with `textureLoad`, so unfilterable is enough and no sampler
            // is needed -- the bindless variant has one sampler slot and it belongs to materials.
            ("", "texture_2d_array<f32>") => (
                BindingKind::SampledTexture {
                    sample_type: SampleType::UnfilterableFloat,
                    dimension: ViewDimension::D2Array,
                },
                all,
                TEXTURE_SLOTS,
            ),
            ("", storage) => {
                let format = match storage {
                    "texture_storage_2d_array<rgba16float, write>" => TextureFormat::Rgba16Float,
                    "texture_storage_2d<rgba8unorm, write>" => TextureFormat::Rgba8Unorm,
                    "texture_storage_2d<rgba16float, write>" => TextureFormat::Rgba16Float,
                    "texture_storage_2d<r32float, write>" => TextureFormat::R32Float,
                    "texture_storage_2d<rg32float, write>" => TextureFormat::Rg32Float,
                    other => panic!("no global array for `{other}`"),
                };
                // One arm writes layers, the rest a single image; the dimension is what a bind
                // group has to match against the view the pass binds.
                let dimension = match storage {
                    "texture_storage_2d_array<rgba16float, write>" => ViewDimension::D2Array,
                    _ => ViewDimension::D2,
                };
                let kind = BindingKind::StorageTexture {
                    format,
                    access: StorageAccess::WriteOnly,
                    dimension,
                };
                (kind, ShaderStages::COMPUTE, TEXTURE_SLOTS)
            }
            other => panic!("no global array for {other:?}"),
        })
        .collect();
    // Visible to every stage: the resolve samples materials in a compute pass, and the forward pass
    // samples them in a fragment one.
    entries.push((sampled(SampleType::Float), all, MATERIAL_SLOTS));
    entries.push((BindingKind::Sampler(SamplerKind::Filtering), all, 1));
    entries
        .into_iter()
        .enumerate()
        .map(
            |(binding, (kind, visibility, count))| BindGroupLayoutEntry {
                binding: binding as u32,
                visibility,
                kind,
                count: std::num::NonZeroU32::new(count),
            },
        )
        .collect()
}

/// The bindless form of a portable shader: each `@group(0)` declaration becomes an index into
/// its global array with the slot from entry `binding` of the pass's slot table, and the view
/// uniform moves to group 1.
fn bindless(portable: &str) -> Shader {
    let globals = global_arrays();
    // The struct has to hold every slot, one word each, as four words per `vec4u`.
    let mut decls = format!(
        "enable wgpu_binding_array;
struct PassSlots {{ s: array<vec4u, {}> }}
@group(1) @binding(1) var<uniform> pass_slots: PassSlots;
",
        PASS_SLOTS / 4
    );
    let mut body = String::new();
    let mut names = HashMap::new();
    let mut declared = HashSet::new();
    let mut arrays = vec![];
    for line in portable.lines() {
        let Some(d) = parse_decl(line) else {
            body.push_str(line);
            body.push('\n');
            continue;
        };
        assert!(
            d.binding < PASS_SLOTS,
            "binding {} of {}",
            d.binding,
            d.name
        );
        if arrays.len() <= d.binding {
            arrays.resize(d.binding + 1, None);
        }
        let space = global_space(&d);
        if space == "uniform" {
            decls += &format!("@group(1) @binding(0) var<uniform> {}: {};\n", d.name, d.ty);
            continue;
        }
        let array = globals.iter().position(|&g| g == (space, d.ty)).unwrap();
        arrays[d.binding] = Some(array as u32);
        let slot = format!("pass_slots.s[{}][{}]", d.binding / 4, d.binding % 4);
        let var = format!("bindless_{array}");
        let first = declared.insert(array);
        if space.is_empty() {
            if first {
                decls += &format!(
                    "@group(0) @binding({array}) var {var}: binding_array<{}, {TEXTURE_SLOTS}>;\n",
                    d.ty
                );
            }
            names.insert(d.name, format!("{var}[{slot}]"));
        } else {
            if first {
                decls += &format!(
                    "struct Bindless{array} {{ v: {} }}\n@group(0) @binding({array}) var<{space}> {var}: binding_array<Bindless{array}, {BUFFER_SLOTS}>;\n",
                    d.ty
                );
            }
            names.insert(d.name, format!("{var}[{slot}].v"));
        }
    }
    Shader {
        source: decls + &replace_identifiers(&body, &names),
        arrays,
    }
}

/// Replaces identifiers that name a resource; member accesses (`.name`) and declarations
/// (`name:`) keep their name.
fn replace_identifiers(source: &str, names: &HashMap<&str, String>) -> String {
    let bytes = source.as_bytes();
    let mut out = String::with_capacity(source.len());
    let mut i = 0;
    while i < bytes.len() {
        let c = bytes[i];
        if !(c.is_ascii_alphanumeric() || c == b'_') {
            // Multi-byte characters only occur in comments; copy them through whole.
            let len = source[i..].chars().next().unwrap().len_utf8();
            out.push_str(&source[i..i + len]);
            i += len;
            continue;
        }
        let start = i;
        // A number literal takes its suffix and exponent (`1e30`, `0xffu`) along.
        let number = c.is_ascii_digit();
        while i < bytes.len()
            && (bytes[i].is_ascii_alphanumeric()
                || bytes[i] == b'_'
                || (number && bytes[i] == b'.'))
        {
            i += 1;
        }
        let word = &source[start..i];
        let member = source[..start].trim_end().ends_with('.');
        let declaration = source[i..].trim_start().starts_with(':');
        match names.get(word) {
            Some(replacement) if !number && !member && !declaration => out.push_str(replacement),
            _ => out.push_str(word),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn validate(name: &str, source: &str, capabilities: naga::valid::Capabilities) {
        let module = naga::front::wgsl::parse_str(source)
            .unwrap_or_else(|e| panic!("{name}: {}", e.emit_to_string(source)));
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), capabilities)
            .validate(&module)
            .unwrap_or_else(|e| panic!("{name}: {}", e.emit_to_string(source)));
    }

    #[test]
    fn the_cull_and_the_gather_declare_no_more_storage_buffers_than_a_stage_may() {
        // A stage may declare eight storage buffers. The cluster cull reads the materials to tell
        // which path a cluster takes, and the gather declares all eight for the geometry a
        // triangle's own depth takes: another buffer in either does not fit.
        for (stage, source) in [("cluster cull", CULL), ("gather", TRANSPARENT)] {
            let storage = source
                .lines()
                .filter(|l| l.contains("@binding") && l.contains("var<storage"))
                .count();
            assert!(
                storage <= 8,
                "the {stage} stage declares {storage} storage buffers; a stage may declare eight"
            );
        }
        assert!(
            CULL.contains("var<storage, read> materials: array<Material>;"),
            "the cluster cull reads the materials"
        );
    }

    /// The text of the function `name` of `source`, from its signature to its closing brace.
    fn function<'s>(source: &'s str, name: &str) -> &'s str {
        let start = source
            .find(&format!("fn {name}("))
            .unwrap_or_else(|| panic!("no function {name}"));
        let end = source[start..].find("\n}\n").unwrap();
        &source[start..start + end]
    }

    #[test]
    fn the_opaque_fragment_stage_writes_the_id_and_reads_nothing_else() {
        // Without a `discard` the depth test runs before the stage, and without a load it costs
        // nothing per fragment: which path a surface takes is settled when its cluster is culled.
        let stage = function(RASTER, "raster_fs");
        for word in [
            "discard",
            "materials",
            "instances",
            "visible",
            "sample_material",
        ] {
            assert!(
                !stage.contains(word),
                "the opaque fragment stage names `{word}`:\n{stage}"
            );
        }
        // The stage that samples and drops is the cutouts' own.
        assert!(function(RASTER, "cutout_fs").contains("discard"));
    }

    #[test]
    fn only_the_cluster_cull_asks_whether_a_material_is_blended() {
        // The cull lists blended clusters apart, so no later stage tells them from the rest again:
        // the rule is the prelude's, and its one caller is the routing.
        for part in ALL_PARTS.iter().flat_map(|parts| parts.iter()) {
            let calls = part.matches("blended(").count() - part.matches("fn blended(").count();
            assert_eq!(
                calls,
                usize::from(*part == CULL),
                "a part other than the cluster cull calls `blended`:\n{part}"
            );
        }
    }

    #[test]
    fn every_portable_shader_binds_the_post_process_block_as_a_uniform() {
        // A stage may declare eight storage buffers, and the block is one small struct: it does
        // not have to be one of them.
        let mut bound = 0;
        for part in ALL_PARTS.iter().flat_map(|parts| parts.iter()) {
            let blocks = part.lines().filter_map(parse_decl);
            for d in blocks.filter(|d| d.ty == "PostFx") {
                bound += 1;
                assert_eq!(d.space, "uniform", "binding {} of:\n{part}", d.binding);
            }
        }
        assert!(bound >= 10, "{bound} shaders read the block");
    }

    #[test]
    fn the_transparent_slicing_matches_the_shader() {
        // The shaders index the list and the slices, and the renderer sizes the buffers from these
        // numbers. Changing one side alone indexes past the buffer, which does not fail loudly: the
        // forward pass simply draws nothing. So the two are held together here.
        let declared = |name: &str| -> u32 {
            let line = TRANSPARENT_SLICES
                .lines()
                .find(|l| l.trim_start().starts_with(&format!("const {name}: u32")))
                .unwrap_or_else(|| panic!("the shader declares no {name}"));
            let value = line.split('=').nth(1).unwrap().trim();
            value
                .trim_end_matches(';')
                .trim_end_matches('u')
                .parse()
                .unwrap_or_else(|_| panic!("{name} is not a number: {line}"))
        };
        assert_eq!(
            declared("TRANSPARENT_BUCKETS"),
            crate::gpu::TRANSPARENT_BUCKETS,
            "the shader's slice count and the buffer's agree"
        );
        assert_eq!(
            declared("TRANSPARENT_TOTAL"),
            crate::gpu::TRANSPARENT_TOTAL,
            "the shader's total and the buffer's agree"
        );
        assert_eq!(
            declared("LIST_ENTRIES"),
            crate::gpu::TRANSPARENT_LIST_HEADER,
            "the list's regions start after the header the buffer has room for"
        );
        assert_eq!(
            declared("SLICE_COUNTS"),
            crate::gpu::TRANSPARENT_SLICE_HEADER,
            "the slices' words start after the draw the buffer has room for"
        );
        // The pass that gives the slices their room runs 128 threads over them, and a key's low
        // eight bits are its place inside a slice.
        assert_eq!(declared("TRANSPARENT_BUCKETS"), 1 << 16);
        // One slice alone may cost the whole budget and no more: the cost of a larger one is
        // taken as that of one triangle more, which has to be past the budget.
        let budget = u64::from(declared("TRANSPARENT_SORT_BUDGET"));
        assert_eq!(budget, 16384 * 16384);
        assert!(ORDER_TRANSPARENT.contains("min(n, 16385u)"));
        // The cull writes the blended clusters after the visible ones, in room the renderer adds
        // to that buffer.
        assert!(
            PRELUDE.contains(&format!(
                "const BLENDED_CLUSTERS: u32 = {}u;",
                crate::gpu::BLENDED_CLUSTERS
            )),
            "the shader's list of blended clusters and the buffer's room for it agree"
        );
    }

    #[test]
    fn the_cluster_slot_and_lane_pack_into_one_word_consistently() {
        // A cluster's entry is recorded as `(slot << 7u) | lane` in one word and read back as
        // `visible[id >> 7u]` with `id & 127u`. Both halves have to be the same width, and the lane
        // half has to hold a whole cluster: the counts field allows 255 triangles while
        // meshoptimizer's clusters hold at most 128, which is exactly what 7 bits carry. Nothing
        // else in the engine states that, so it is stated here. If the width moved on one side
        // only, the lane would overwrite the slot and every consumer would read a neighbouring
        // entry, silently, so each side is named by the literal it must use.
        const LANE_BITS: u32 = 7;
        let all: String = TRANSPARENT_PARTS
            .iter()
            .chain(RASTER_PARTS)
            .chain(FORWARD_PARTS)
            .copied()
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            all.contains("<< 7u"),
            "the gather shifts the slot past a {LANE_BITS}-bit lane"
        );
        assert!(
            all.contains(">> 7u"),
            "the forward pass shifts the slot back out of a {LANE_BITS}-bit lane"
        );
        assert!(
            all.contains("& 127u"),
            "the lane is masked with the {LANE_BITS} bits below the slot"
        );
        assert_eq!(
            1u32 << LANE_BITS,
            128,
            "the lane field has to cover a meshoptimizer cluster, the largest one written"
        );
    }

    #[test]
    fn the_sky_prefilter_face_has_exactly_the_mips_it_declares() {
        // The prefilter reads a face's mip back out of the destination view's own dimensions
        // (`log2(SKY_FACE_SIZE / size)`), which only gives a correct index while the chain really
        // has SKY_MIPS levels: a face of 16 texels has 16, 8, 4, 2 and 1, which is 5. If either
        // number moved alone the widest mip would stop being the irradiance, which does not fail
        // loudly.
        let number = |name: &str| -> f32 {
            let line = PRELUDE
                .lines()
                .find(|l| l.trim_start().starts_with(&format!("const {name}")))
                .unwrap_or_else(|| panic!("the prelude declares no {name}"));
            let value = line.split('=').nth(1).unwrap().trim();
            value
                .trim_end_matches(';')
                .trim_end_matches('u')
                .trim_end_matches(".0")
                .parse()
                .unwrap_or_else(|_| panic!("{name} is not a number: {line}"))
        };
        let size = number("SKY_FACE_SIZE");
        let mips = number("SKY_MIPS");
        assert_eq!(
            mips,
            size.log2() + 1.0,
            "a face of {size} texels has {} mips, not {mips}",
            size.log2() + 1.0
        );
    }

    #[test]
    fn the_probe_faces_the_renderer_makes_are_the_ones_the_shaders_read() {
        // The shader turns a view's size into a mip with PROBE_FACE_SIZE and reads the irradiance
        // at PROBE_MIPS - 1; the renderer makes the array with its own two numbers. A face of 128
        // texels has 128 down to 1, which is 8 mips.
        let declared = |name: &str| {
            let line = (PROBE_FACES.lines())
                .find(|l| l.starts_with(&format!("const {name}")))
                .unwrap_or_else(|| panic!("no {name}"));
            let value = line.split('=').nth(1).unwrap().trim();
            let value = value.trim_end_matches(';').trim_end_matches('u');
            value.trim_end_matches(".0").parse::<u32>().unwrap()
        };
        assert_eq!(declared("PROBE_FACE_SIZE"), PROBE_FACE_SIZE);
        assert_eq!(declared("PROBE_MIPS"), PROBE_MIPS);
        assert_eq!(PROBE_MIPS, PROBE_FACE_SIZE.ilog2() + 1);
    }

    #[test]
    fn every_storage_binding_fits_in_the_smallest_buffer_the_renderer_makes() {
        for (name, shader) in all(Variant::Portable) {
            let module = naga::front::wgsl::parse_str(&shader.source).unwrap();
            let mut layouter = naga::proc::Layouter::default();
            layouter.update(module.to_ctx()).unwrap();
            for (_, var) in module.global_variables.iter() {
                if !matches!(var.space, naga::AddressSpace::Storage { .. }) {
                    continue;
                }
                // A runtime-sized array binds at least one element, a struct its whole size.
                let min = match module.types[var.ty].inner {
                    naga::TypeInner::Array { stride, .. } => stride,
                    _ => layouter[var.ty].size,
                };
                assert!(
                    u64::from(min) <= crate::gpu::MIN_BUFFER_SIZE,
                    "{name}: {:?} needs {min} bytes",
                    var.name
                );
            }
        }
    }

    /// The places in `module` that take a derivative (`dpdx`, `dpdy`, an implicit-level sample, a
    /// call to a function that does) inside a branch or loop, or after one that may return.
    fn derivatives_off_the_top_level(module: &naga::Module) -> Vec<String> {
        use naga::{Block, Expression as E, Function, SampleLevel, Statement as S};
        fn returns(s: &S) -> bool {
            let any = |b: &Block| b.iter().any(returns);
            match s {
                S::Return { .. } => true,
                S::Block(b) => any(b),
                S::If { accept, reject, .. } => any(accept) || any(reject),
                S::Switch { cases, .. } => cases.iter().any(|c| any(&c.body)),
                S::Loop {
                    body, continuing, ..
                } => any(body) || any(continuing),
                _ => false,
            }
        }
        /// Walks `block`, which is off the top level when `off`, into `found`; returns whether
        /// anything in it takes a derivative. `takes` names the functions before `f` that do.
        fn walk(
            f: &Function,
            block: &Block,
            mut off: bool,
            takes: &[Option<String>],
            found: &mut Vec<String>,
        ) -> bool {
            let mut any = false;
            for s in block.iter() {
                let mut nested = |b: &Block| walk(f, b, true, takes, found);
                let (here, what) = match s {
                    S::Emit(range) => {
                        let d = range.clone().find(|&e| match f.expressions[e] {
                            E::Derivative { .. } => true,
                            E::ImageSample { level, .. } => {
                                matches!(level, SampleLevel::Auto | SampleLevel::Bias(_))
                            }
                            _ => false,
                        });
                        (d.is_some(), d.map(|e| format!("{:?}", f.expressions[e])))
                    }
                    S::Call { function, .. } => match &takes[function.index()] {
                        Some(callee) => (true, Some(format!("calls {callee}"))),
                        None => (false, None),
                    },
                    S::Block(b) => (walk(f, b, off, takes, found), None),
                    S::If { accept, reject, .. } => (nested(accept) | nested(reject), None),
                    S::Switch { cases, .. } => {
                        (cases.iter().fold(false, |a, c| nested(&c.body) | a), None)
                    }
                    S::Loop {
                        body, continuing, ..
                    } => (nested(body) | nested(continuing), None),
                    _ => (false, None),
                };
                if let (true, Some(what)) = (off, what) {
                    found.push(format!("{}: {what}", f.name.as_deref().unwrap_or("?")));
                }
                any |= here;
                off |= returns(s);
            }
            any
        }
        let mut found = vec![];
        // A callee comes before its callers in the arena.
        let mut takes = vec![];
        for (_, f) in module.functions.iter() {
            let t = walk(f, &f.body, false, &takes, &mut found);
            takes.push(t.then(|| f.name.clone().unwrap_or_default()));
        }
        for e in &module.entry_points {
            walk(&e.function, &e.function.body, false, &takes, &mut found);
        }
        found
    }

    #[test]
    fn every_derivative_is_taken_outside_every_branch_and_loop() {
        // A derivative compares neighbouring pixels, so WGSL allows one only where control flow
        // is uniform. Browsers reject a module that takes one under a branch on a per-pixel value
        // (a material read through a triangle's id, a flat input); naga does not check fragment
        // stages, so the native backends compile it. Taking every derivative before any branch is
        // a rule both accept.
        for (name, shader) in all(Variant::Portable) {
            let module = naga::front::wgsl::parse_str(&shader.source).unwrap();
            let found = derivatives_off_the_top_level(&module);
            assert!(found.is_empty(), "{name}: {found:#?}");
        }
    }

    #[test]
    fn every_pass_shader_is_valid_portable_wgsl() {
        for (name, shader) in all(Variant::Portable) {
            assert!(
                !shader.source.contains("enable "),
                "{name} uses an extension"
            );
            validate(name, &shader.source, naga::valid::Capabilities::default());
        }
    }

    #[test]
    fn every_pass_shader_has_a_bindless_variant_reading_only_global_arrays_and_its_pass_slots() {
        use naga::valid::Capabilities as C;
        let arrays = C::TEXTURE_AND_SAMPLER_BINDING_ARRAY
            | C::STORAGE_TEXTURE_BINDING_ARRAY
            | C::STORAGE_BUFFER_BINDING_ARRAY
            | C::TEXTURE_AND_SAMPLER_BINDING_ARRAY_NON_UNIFORM_INDEXING
            | C::STORAGE_BUFFER_BINDING_ARRAY_NON_UNIFORM_INDEXING;
        let layout = bindless_layout();
        for (name, shader) in all(Variant::Bindless) {
            assert!(
                shader.source.starts_with("enable wgpu_binding_array;"),
                "{name}"
            );
            for line in shader.source.lines().filter(|l| l.starts_with("@group(")) {
                let global = line.starts_with("@group(0)") && line.contains("binding_array<");
                let pass = line.starts_with("@group(1) @binding(0) var<uniform> view: View;")
                    || line.starts_with("@group(1) @binding(1) var<uniform> pass_slots:");
                assert!(global || pass, "{name}: {line}");
            }
            // Every portable binding maps to a global array of the layout, or to the view.
            assert!(
                shader
                    .arrays
                    .iter()
                    .flatten()
                    .all(|&b| (b as usize) < layout.len()),
                "{name}"
            );
            validate(name, &shader.source, arrays);
        }
    }
}
