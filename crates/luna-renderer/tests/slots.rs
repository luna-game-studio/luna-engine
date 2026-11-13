//! GPU data and passes other modules place in the frame's render slots, on the null backend.

use luna_app::App;
use luna_ecs::{Entity, Registry};
use luna_renderer::*;
use luna_scene::{SceneModule, Transform};
use serde_json::json;

/// Adds one to every `u32` of its buffer.
const ADD_ONE: &str = "
@group(0) @binding(0) var<storage, read_write> data: array<u32>;
@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3u) {
    if id.x < arrayLength(&data) { data[id.x] += 1u; }
}";

/// Removes the red channel of the HDR image.
const NO_RED: &str = "
@group(0) @binding(0) var hdr: texture_2d<f32>;
@fragment
fn fs_main(@builtin(position) p: vec4f) -> @location(0) vec4f {
    let c = textureLoad(hdr, vec2i(p.xy), 0);
    return vec4f(0.0, c.gba);
}";

fn config() -> RendererConfig {
    RendererConfig {
        target: Target::Offscreen {
            width: 32,
            height: 24,
        },
        backend: Backend::Null,
        max_visible_clusters: 1024,
        max_visible_triangles: 1 << 16,
        bindless: true,
        light_grid: true,
    }
}

/// A camera, a light and one sphere instance.
fn scene() -> App {
    let mut app = App::new();
    app.add_module(SceneModule).unwrap();
    app.add_module(RendererModule::new(config())).unwrap();
    let api = app.api(PROCEDURAL).unwrap();
    let made = procedural_api::sphere(&api, &mut app.registry, &SphereMesh { subdivisions: 4 });
    let mesh = made.unwrap().mesh.unwrap();
    app.registry.spawn((
        Transform::from_translation([0.0, 0.0, 3.0]),
        Camera::default(),
    ));
    app.registry.spawn((
        Transform::IDENTITY,
        MeshInstance {
            mesh: Some(mesh),
            material: None,
        },
    ));
    app.registry.spawn((
        Transform::looking_along([0.0, 0.0, -1.0]),
        DirectionalLight {
            color: [1.0; 3],
            illuminance: 3.0,
            ..DirectionalLight::default()
        },
    ));
    app
}

/// Writes the depth it samples into a buffer, so a depth texture can be seen to arrive.
const DEPTH_QUANTISED: &str = "
@group(0) @binding(0) var depth: texture_depth_2d;
@group(0) @binding(1) var<storage, read_write> out: array<u32>;
@compute @workgroup_size(1)
fn main() {
    out[0] = u32(textureLoad(depth, vec2i(0, 0), 0) * 1000.0);
}";

fn buffer(registry: &mut Registry, size: u32, usage: u32) -> Entity {
    registry.spawn((GpuBuffer { size, usage },))
}

fn pass(
    registry: &mut Registry,
    slot: Slot,
    kind: u32,
    wgsl: &str,
    bindings: &[Binding],
) -> Entity {
    let shader = spawn_shader(registry, wgsl);
    let slot = slot.symbol(registry);
    let pass = registry.spawn((RenderPass {
        slot,
        kind,
        shader: Some(shader),
        groups: [1, 1, 1],
        ..RenderPass::default()
    },));
    set_pass_bindings(registry, pass, bindings);
    pass
}

fn live_passes(app: &mut App) -> Vec<String> {
    let frame = app.invoke("render.frame.describe", json!({})).unwrap();
    frame["passes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|p| p["culled"] == false)
        .map(|p| p["name"].as_str().unwrap().to_owned())
        .collect()
}

fn position(passes: &[String], name: &str) -> usize {
    passes
        .iter()
        .position(|p| p == name)
        .unwrap_or_else(|| panic!("no pass `{name}` in {passes:?}"))
}

#[test]
fn passes_run_at_their_slots() {
    let mut app = scene();
    let data = buffer(&mut app.registry, 256, GpuBuffer::STORAGE);
    let registry = &mut app.registry;
    let simulate = pass(
        registry,
        Slot::Simulate,
        RenderPass::COMPUTE,
        ADD_ONE,
        &[Binding::Resource(data)],
    );
    let post = pass(
        registry,
        Slot::PostProcess,
        RenderPass::FULLSCREEN,
        NO_RED,
        &[Binding::Target(FrameTarget::Hdr)],
    );
    app.update();
    let passes = live_passes(&mut app);
    let name = |slot: Slot, e: Entity| format!("{}.{}", slot.name(), e.to_bits());
    assert_eq!(passes[0], name(Slot::Simulate, simulate), "before culling");
    let post = position(&passes, &name(Slot::PostProcess, post));
    assert!(position(&passes, "lighting") < post);
    assert_eq!(passes[post + 1], "tonemap");
}

/// Draws one point per vertex the indirect arguments ask for.
const POINTS: &str = "
@group(0) @binding(0) var<storage, read> points: array<vec4f>;
@vertex
fn vs_main(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f { return points[i]; }
@fragment
fn fs_main() -> @location(0) vec4f { return vec4f(1.0); }";

fn stats(app: &mut App) -> serde_json::Value {
    app.invoke("render.stats", json!({})).unwrap()
}

/// `scene()` with `n` mesh instances, `n` particles a compute pass moves (dispatched with
/// arguments from a buffer) and an indirect draw of them over the output image.
fn particles(n: u32) -> App {
    let mut app = scene();
    let mut mesh = None;
    app.registry
        .query::<&MeshInstance>()
        .for_each(&mut app.registry, |m| mesh = m.mesh);
    for i in 1..n {
        app.registry.spawn((
            Transform::from_translation([i as f32, 0.0, -5.0]),
            MeshInstance {
                mesh,
                material: None,
            },
        ));
    }
    let registry = &mut app.registry;
    let points = buffer(registry, 16 * n, GpuBuffer::STORAGE);
    let args = buffer(registry, 32, GpuBuffer::INDIRECT);
    // Draw: n vertices, 1 instance; then dispatch: n / 64 workgroups.
    let words = [n, 1, 0, 0, n.div_ceil(64), 1, 1, 0];
    let blob = registry.register_blob(DATA_BLOB);
    registry.set_blob(args, blob, words.map(u32::to_le_bytes).concat());
    let compute = pass(
        registry,
        Slot::Simulate,
        RenderPass::COMPUTE,
        ADD_ONE,
        &[Binding::Resource(points)],
    );
    let p = registry.get_mut::<RenderPass>(compute).unwrap();
    (p.args, p.args_offset) = (Some(args), 16);
    let draw = pass(
        registry,
        Slot::Overlay,
        RenderPass::INDIRECT_DRAW,
        POINTS,
        &[Binding::Resource(points)],
    );
    registry.get_mut::<RenderPass>(draw).unwrap().args = Some(args);
    app.update();
    app
}

#[test]
fn the_cpu_records_the_same_slot_passes_for_one_and_for_a_thousand_instances() {
    let (mut one, mut many) = (particles(1), particles(1000));
    one.update();
    many.update();
    let (one, many) = (stats(&mut one), stats(&mut many));
    assert_eq!(
        (&one["slot_passes"], &one["error"]),
        (&json!(2), &json!(null))
    );
    assert_eq!(many["instances"], 1000);
    assert_eq!(one["commands"], many["commands"]);
}

fn error(app: &App, pass: Entity) -> String {
    let blob = app.registry.blob_id(ERROR_BLOB).unwrap();
    String::from_utf8(app.registry.blob(pass, blob).unwrap_or(&[]).to_vec()).unwrap()
}

#[test]
fn a_pass_shader_compiles_once_per_version_and_a_broken_one_reports_why() {
    let mut app = scene();
    let data = buffer(&mut app.registry, 256, GpuBuffer::STORAGE);
    let registry = &mut app.registry;
    let bindings = [Binding::Resource(data)];
    let p = pass(
        registry,
        Slot::Simulate,
        RenderPass::COMPUTE,
        "fn main(",
        &bindings,
    );
    app.update();
    let s = stats(&mut app);
    assert_eq!((&s["slot_passes"], &s["error"]), (&json!(0), &json!(null)));
    assert!(error(&app, p).contains("expected"), "{}", error(&app, p));

    let shader = app.registry.get::<RenderPass>(p).unwrap().shader.unwrap();
    let wgsl = app.registry.blob_id(WGSL_BLOB).unwrap();
    app.registry.set_blob(shader, wgsl, ADD_ONE.as_bytes());
    app.update();
    let s = stats(&mut app);
    assert_eq!(
        (&s["slot_passes"], &s["compiled_slot_passes"]),
        (&json!(1), &json!(1))
    );
    assert_eq!(error(&app, p), "", "the error is cleared");
    app.update();
    assert_eq!(stats(&mut app)["compiled_slot_passes"], 0, "cached");
}

#[test]
fn a_pass_whose_bindings_do_not_fit_its_shader_is_not_recorded() {
    let mut app = scene();
    let uniform = buffer(&mut app.registry, 256, GpuBuffer::UNIFORM);
    let registry = &mut app.registry;
    let cases = [
        (vec![Binding::Resource(uniform)], "STORAGE"),
        (vec![], "nothing is bound"),
        (vec![Binding::Target(FrameTarget::Hdr)], "fit"),
    ];
    let passes: Vec<_> = cases
        .iter()
        .map(|(b, _)| pass(registry, Slot::Simulate, RenderPass::COMPUTE, ADD_ONE, b))
        .collect();
    let gbuffer = pass(
        registry,
        Slot::AfterGbuffer,
        RenderPass::FULLSCREEN,
        NO_RED,
        &[Binding::Target(FrameTarget::Hdr)],
    );
    app.update();
    let s = stats(&mut app);
    assert_eq!((&s["slot_passes"], &s["error"]), (&json!(0), &json!(null)));
    for (p, (_, why)) in passes.iter().zip(&cases) {
        assert!(error(&app, *p).contains(why), "{}", error(&app, *p));
    }
    assert!(
        error(&app, gbuffer).contains("target"),
        "{}",
        error(&app, gbuffer)
    );
}

#[test]
fn a_depth_texture_is_sampled_as_depth_and_nothing_else() {
    let mut app = scene();
    let depth = app.registry.spawn((GpuTexture {
        width: 8,
        height: 8,
        format: GpuTexture::DEPTH32,
        usage: GpuTexture::SAMPLED,
    },));
    let registry = &mut app.registry;
    let out = buffer(registry, 4, GpuBuffer::STORAGE);
    let reads_depth = pass(
        registry,
        Slot::Simulate,
        RenderPass::COMPUTE,
        DEPTH_QUANTISED,
        &[Binding::Resource(depth), Binding::Resource(out)],
    );
    // The same texture where the shader declares colour: a depth format is not a colour format,
    // and the pass has to say so rather than sample whatever the handle points at.
    let as_colour = pass(
        registry,
        Slot::Simulate,
        RenderPass::COMPUTE,
        NO_RED,
        &[Binding::Resource(depth), Binding::Resource(out)],
    );
    app.update();
    assert_eq!(error(&app, reads_depth), "");
    assert!(
        error(&app, as_colour).contains("does not fit"),
        "{}",
        error(&app, as_colour)
    );
}

#[test]
fn gpu_data_and_passes_are_part_of_the_renderer_contract() {
    luna_app::testing::check_module(scene, RENDERER).unwrap();
}
