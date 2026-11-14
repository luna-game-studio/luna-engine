//! Render graph behavior on the null backend.

use luna_render_graph::*;
use luna_rhi::*;
use std::cell::RefCell;

const CS: ShaderStages = ShaderStages::COMPUTE;

fn storage_buffer(size: u64) -> BufferDesc {
    BufferDesc {
        size,
        usage: BufferUsage::STORAGE | BufferUsage::INDIRECT | BufferUsage::COPY_SRC,
    }
}

#[test]
fn pass_whose_output_is_never_read_is_culled() {
    let mut device = Device::null();
    let mut pool = TransientPool::default();
    let ran = RefCell::new(vec![]);

    let mut graph = RenderGraph::new();
    let unused = graph.create_buffer("unused", storage_buffer(64));
    graph
        .add_pass("writes_unused", PassKind::Compute)
        .buffer(unused, Access::StorageWrite(CS))
        .record(|_| {
            ran.borrow_mut().push("writes_unused");
            Ok(())
        });

    let list = graph
        .compile()
        .unwrap()
        .execute(&mut device, &mut pool)
        .unwrap();
    assert!(list.commands.is_empty());
    assert!(ran.borrow().is_empty());
}

fn imported_buffer(
    device: &mut Device,
    graph: &mut RenderGraph,
    name: &'static str,
) -> (BufferId, BufferHandle) {
    let desc = BufferDesc {
        size: 1024,
        usage: BufferUsage::STORAGE | BufferUsage::COPY_DST | BufferUsage::COPY_SRC,
    };
    let handle = device.create_buffer(&desc).unwrap();
    let state = ResourceState::ShaderRead(ShaderStages::all());
    (
        graph.import_buffer(name, handle, desc, state, state),
        handle,
    )
}

#[test]
fn producers_of_an_imported_output_run_in_declaration_order_and_others_are_culled() {
    let mut device = Device::null();
    let mut pool = TransientPool::default();
    let ran = RefCell::new(vec![]);
    let log = |name: &'static str| {
        let ran = &ran;
        move |_: &mut PassContext| {
            ran.borrow_mut().push(name);
            Ok(())
        }
    };

    let mut graph = RenderGraph::new();
    let (scene, _) = imported_buffer(&mut device, &mut graph, "scene");
    let a = graph.create_buffer("a", storage_buffer(64));
    let unused = graph.create_buffer("unused", storage_buffer(64));
    graph
        .add_pass("clear", PassKind::Compute)
        .buffer(a, Access::StorageWrite(CS))
        .record(log("clear"));
    graph
        .add_pass("unrelated", PassKind::Compute)
        .buffer(a, Access::StorageRead(CS))
        .buffer(unused, Access::StorageWrite(CS))
        .record(log("unrelated"));
    graph
        .add_pass("append", PassKind::Compute)
        .buffer(a, Access::StorageWrite(CS))
        .record(log("append"));
    graph
        .add_pass("resolve", PassKind::Compute)
        .buffer(a, Access::StorageRead(CS))
        .buffer(scene, Access::StorageWrite(CS))
        .record(log("resolve"));

    graph
        .compile()
        .unwrap()
        .execute(&mut device, &mut pool)
        .unwrap();
    assert_eq!(*ran.borrow(), ["clear", "append", "resolve"]);
}

#[test]
fn side_effect_pass_is_kept_without_readers() {
    let mut device = Device::null();
    let mut pool = TransientPool::default();
    let ran = RefCell::new(false);

    let mut graph = RenderGraph::new();
    let scratch = graph.create_buffer("scratch", storage_buffer(64));
    graph
        .add_pass("debug", PassKind::Compute)
        .buffer(scratch, Access::StorageWrite(CS))
        .side_effect()
        .record(|_| {
            *ran.borrow_mut() = true;
            Ok(())
        });

    graph
        .compile()
        .unwrap()
        .execute(&mut device, &mut pool)
        .unwrap();
    assert!(*ran.borrow());
}

fn target(size: u32) -> TextureDesc {
    TextureDesc::d2(
        TextureFormat::R32Uint,
        size,
        size,
        TextureUsage::RENDER_TARGET | TextureUsage::COPY_SRC,
    )
}

fn kinds(list: &CommandList) -> Vec<&'static str> {
    list.commands
        .iter()
        .map(|c| match c {
            Command::Barrier { .. } => "barrier",
            Command::BeginComputePass(_) => "begin_compute",
            Command::EndComputePass => "end_compute",
            Command::BeginRenderPass(_) => "begin_render",
            Command::EndRenderPass => "end_render",
            _ => "other",
        })
        .collect()
}

fn buffer_barriers(
    list: &CommandList,
    buffer: BufferHandle,
) -> Vec<(ResourceState, ResourceState)> {
    list.commands
        .iter()
        .filter_map(|c| match c {
            Command::Barrier { buffers, .. } => Some(buffers.clone()),
            _ => None,
        })
        .flatten()
        .filter(|b| b.buffer == buffer)
        .map(|b| (b.before, b.after))
        .collect()
}

#[test]
fn storage_write_then_indirect_read_gets_a_barrier_between_the_passes() {
    let mut device = Device::null();
    let mut pool = TransientPool::default();
    let mut graph = RenderGraph::new();
    let args = graph.create_buffer("args", storage_buffer(16));
    let vis = graph.create_texture("vis", target(8));
    let (out, _) = imported_buffer(&mut device, &mut graph, "out");
    let mut args_handle = None;

    graph
        .add_pass("cull", PassKind::Compute)
        .buffer(args, Access::StorageWrite(CS))
        .record(|ctx| {
            args_handle = Some(ctx.buffer(args));
            Ok(())
        });
    graph
        .add_pass("raster", PassKind::Render)
        .buffer(args, Access::IndirectArgs)
        .color_attachment(vis, LoadOp::Clear([0.0; 4]), StoreOp::Store)
        .record(|_| Ok(()));
    graph
        .add_pass("copy", PassKind::Transfer)
        .texture(vis, Access::CopySrc)
        .buffer(out, Access::CopyDst)
        .record(|_| Ok(()));

    let list = graph
        .compile()
        .unwrap()
        .execute(&mut device, &mut pool)
        .unwrap();
    assert_eq!(
        buffer_barriers(&list, args_handle.unwrap()),
        [
            (ResourceState::Undefined, ResourceState::ShaderReadWrite(CS)),
            (
                ResourceState::ShaderReadWrite(CS),
                ResourceState::IndirectArgs
            ),
        ]
    );
    assert_eq!(
        kinds(&list),
        [
            "barrier",
            "begin_compute",
            "end_compute",
            "barrier",
            "begin_render",
            "end_render",
            "barrier",
            "barrier",
        ]
    );
}

/// Per barrier command: (texture, first mip, mip count, before, after).
type TexBarrier = (TextureHandle, u32, u32, ResourceState, ResourceState);

fn texture_barriers(list: &CommandList) -> Vec<Vec<TexBarrier>> {
    list.commands
        .iter()
        .filter_map(|c| match c {
            Command::Barrier { textures, .. } => Some(
                textures
                    .iter()
                    .map(|t| {
                        assert_eq!((t.range.base_layer, t.range.layer_count), (0, 1));
                        (
                            t.texture,
                            t.range.base_mip,
                            t.range.mip_count,
                            t.before,
                            t.after,
                        )
                    })
                    .collect(),
            ),
            _ => None,
        })
        .collect()
}

#[test]
fn hzb_mip_chain_transitions_one_mip_at_a_time() {
    use ResourceState::{ShaderRead, ShaderReadWrite, Undefined};
    let mut device = Device::null();
    let mut pool = TransientPool::default();
    let mut graph = RenderGraph::new();
    let hzb = graph.create_texture(
        "hzb",
        TextureDesc {
            mip_count: 4,
            ..TextureDesc::d2(
                TextureFormat::R32Float,
                64,
                64,
                TextureUsage::STORAGE | TextureUsage::SAMPLED,
            )
        },
    );
    let (scene, _) = imported_buffer(&mut device, &mut graph, "scene");
    let hzb_handle = RefCell::new(None);

    graph
        .add_pass("hzb_0", PassKind::Compute)
        .subresource(hzb, TextureRange::mip(0), Access::StorageWrite(CS))
        .record(|ctx| {
            *hzb_handle.borrow_mut() = Some(ctx.texture(hzb));
            Ok(())
        });
    for mip in 1..4 {
        graph
            .add_pass(Name::indexed("hzb_", mip.into()), PassKind::Compute)
            .subresource(hzb, TextureRange::mip(mip - 1), Access::Sampled(CS))
            .subresource(hzb, TextureRange::mip(mip), Access::StorageWrite(CS));
    }
    graph
        .add_pass("cull", PassKind::Compute)
        .texture(hzb, Access::Sampled(CS))
        .buffer(scene, Access::StorageWrite(CS));

    let list = graph
        .compile()
        .unwrap()
        .execute(&mut device, &mut pool)
        .unwrap();
    let t = hzb_handle.borrow().unwrap();
    let (r, rw) = (ShaderRead(CS), ShaderReadWrite(CS));
    assert_eq!(
        texture_barriers(&list),
        [
            vec![(t, 0, 1, Undefined, rw)],
            vec![(t, 0, 1, rw, r), (t, 1, 1, Undefined, rw)],
            vec![(t, 1, 1, rw, r), (t, 2, 1, Undefined, rw)],
            vec![(t, 2, 1, rw, r), (t, 3, 1, Undefined, rw)],
            vec![(t, 3, 1, rw, r)],
            vec![],
        ]
    );
}

#[test]
fn imported_resources_end_in_their_final_state() {
    use ResourceState::{ColorTarget, CopyDst, Present, ShaderRead, Undefined};
    let fs = ShaderRead(ShaderStages::FRAGMENT);
    let mut device = Device::null();
    let mut pool = TransientPool::default();
    let mut graph = RenderGraph::new();
    let desc = TextureDesc::d2(TextureFormat::Rgba8Unorm, 8, 8, TextureUsage::RENDER_TARGET);
    let swapchain = device.create_texture(&desc).unwrap();
    let mipped = TextureDesc {
        mip_count: 3,
        ..TextureDesc::d2(TextureFormat::Rgba8Unorm, 8, 8, TextureUsage::SAMPLED)
    };
    let untouched = device.create_texture(&mipped).unwrap();
    let (unchanged, unchanged_handle) = imported_buffer(&mut device, &mut graph, "unchanged");

    let back = graph.import_texture("swapchain", swapchain, desc, Undefined, Present);
    graph.import_texture("untouched", untouched, mipped, CopyDst, fs);
    graph
        .add_pass("draw", PassKind::Render)
        .color_attachment(back, LoadOp::Clear([0.0; 4]), StoreOp::Store)
        .buffer(unchanged, Access::StorageRead(ShaderStages::all()));

    let list = graph
        .compile()
        .unwrap()
        .execute(&mut device, &mut pool)
        .unwrap();
    let barriers = texture_barriers(&list);
    assert_eq!(
        barriers.last().unwrap(),
        &[
            (swapchain, 0, 1, ColorTarget, Present),
            (untouched, 0, 3, CopyDst, fs)
        ]
    );
    assert!(buffer_barriers(&list, unchanged_handle).is_empty());
}

#[test]
fn reads_in_the_same_state_need_no_barrier_but_repeated_writes_do() {
    let mut device = Device::null();
    let mut pool = TransientPool::default();
    let mut graph = RenderGraph::new();
    let (scene, scene_handle) = imported_buffer(&mut device, &mut graph, "scene");
    let (out, _) = imported_buffer(&mut device, &mut graph, "out");
    graph
        .add_pass("read_1", PassKind::Compute)
        .buffer(scene, Access::StorageRead(ShaderStages::all()))
        .buffer(out, Access::StorageWrite(CS));
    graph
        .add_pass("read_2", PassKind::Compute)
        .buffer(scene, Access::Uniform(ShaderStages::all()))
        .buffer(out, Access::StorageWrite(CS));
    graph
        .add_pass("write_1", PassKind::Compute)
        .buffer(scene, Access::StorageWrite(CS));
    graph
        .add_pass("write_2", PassKind::Compute)
        .buffer(scene, Access::StorageWrite(CS));

    let list = graph
        .compile()
        .unwrap()
        .execute(&mut device, &mut pool)
        .unwrap();
    let all = ResourceState::ShaderRead(ShaderStages::all());
    let rw = ResourceState::ShaderReadWrite(CS);
    assert_eq!(
        buffer_barriers(&list, scene_handle),
        [(all, rw), (rw, rw), (rw, all)]
    );
}

#[test]
fn one_subresource_in_two_states_in_one_pass_is_an_error() {
    let mut graph = RenderGraph::new();
    let tex = graph.create_texture(
        "tex",
        TextureDesc::d2(
            TextureFormat::R32Float,
            8,
            8,
            TextureUsage::STORAGE | TextureUsage::SAMPLED,
        ),
    );
    graph
        .add_pass("bad", PassKind::Compute)
        .texture(tex, Access::Sampled(CS))
        .texture(tex, Access::StorageWrite(CS))
        .side_effect();
    assert!(matches!(graph.compile(), Err(RhiError::Validation(_))));
}

#[test]
fn subresource_outside_the_texture_is_an_error() {
    let mut graph = RenderGraph::new();
    let tex = graph.create_texture("tex", target(8));
    graph
        .add_pass("bad", PassKind::Compute)
        .subresource(tex, TextureRange::mip(1), Access::Sampled(CS))
        .side_effect();
    assert!(matches!(graph.compile(), Err(RhiError::Validation(_))));
}

#[test]
fn attachment_on_a_compute_pass_is_an_error() {
    let mut graph = RenderGraph::new();
    let tex = graph.create_texture("tex", target(8));
    graph
        .add_pass("bad", PassKind::Compute)
        .color_attachment(tex, LoadOp::Load, StoreOp::Store)
        .side_effect();
    assert!(matches!(graph.compile(), Err(RhiError::Validation(_))));
}

#[test]
#[should_panic(expected = "did not declare 'other'")]
fn using_an_undeclared_resource_while_recording_panics() {
    let mut device = Device::null();
    let mut pool = TransientPool::default();
    let mut graph = RenderGraph::new();
    let declared = graph.create_buffer("declared", storage_buffer(16));
    let other = graph.create_buffer("other", storage_buffer(16));
    graph
        .add_pass("a", PassKind::Compute)
        .buffer(other, Access::StorageWrite(CS))
        .side_effect();
    graph
        .add_pass("b", PassKind::Compute)
        .buffer(declared, Access::StorageWrite(CS))
        .side_effect()
        .record(move |ctx| {
            ctx.buffer(other);
            Ok(())
        });
    let _ = graph.compile().unwrap().execute(&mut device, &mut pool);
}

/// One frame with a transient buffer and texture of the given sizes; returns their handles.
fn transient_frame(
    device: &mut Device,
    pool: &mut TransientPool,
    size: u32,
) -> (BufferHandle, TextureHandle) {
    let mut graph = RenderGraph::new();
    let buf = graph.create_buffer("buf", storage_buffer(size as u64 * 4));
    let tex = graph.create_texture("tex", target(size));
    let got = RefCell::new(None);
    graph
        .add_pass("draw", PassKind::Render)
        .color_attachment(tex, LoadOp::Clear([0.0; 4]), StoreOp::Store)
        .buffer(buf, Access::StorageRead(ShaderStages::VERTEX))
        .side_effect()
        .record(|ctx| {
            *got.borrow_mut() = Some((ctx.buffer(buf), ctx.texture(tex)));
            Ok(())
        });
    graph.compile().unwrap().execute(device, pool).unwrap();
    got.into_inner().unwrap()
}

#[test]
fn transient_pool_reuses_identical_resources_across_frames_and_frees_stale_ones() {
    let mut device = Device::null();
    let mut pool = TransientPool::default();

    let first = transient_frame(&mut device, &mut pool, 8);
    assert_eq!(transient_frame(&mut device, &mut pool, 8), first);

    let resized = transient_frame(&mut device, &mut pool, 16);
    assert_ne!(resized.0, first.0);
    assert_ne!(resized.1, first.1);
    assert_eq!(
        device.destroy(first.0),
        Err(RhiError::InvalidHandle("buffer"))
    );
    assert_eq!(
        device.destroy(first.1),
        Err(RhiError::InvalidHandle("texture"))
    );

    pool.clear(&mut device);
    assert!(device.destroy(resized.0).is_err());
    assert!(device.destroy(resized.1).is_err());
}

/// One frame that imports `texture` and, when `view`, asks for a view of it; returns the view.
fn imported_view_frame(
    device: &mut Device,
    pool: &mut TransientPool,
    texture: TextureHandle,
    view: bool,
) -> Option<TextureViewHandle> {
    let fs = ResourceState::ShaderRead(ShaderStages::FRAGMENT);
    let mut graph = RenderGraph::new();
    let tex = graph.import_texture("tex", texture, target(8), fs, fs);
    let got = RefCell::new(None);
    graph
        .add_pass("read", PassKind::Compute)
        .texture(tex, Access::Sampled(CS))
        .side_effect()
        .record(|ctx| {
            if view {
                let v = ctx.texture_view(tex, ViewDimension::D2, TextureRange::ALL)?;
                *got.borrow_mut() = Some(v);
            }
            Ok(())
        });
    graph.compile().unwrap().execute(device, pool).unwrap();
    got.into_inner()
}

#[test]
fn a_view_of_an_imported_texture_is_kept_while_frames_keep_asking_for_it() {
    let mut device = Device::null();
    let mut pool = TransientPool::default();
    let texture = device.create_texture(&target(8)).unwrap();

    let first = imported_view_frame(&mut device, &mut pool, texture, true);
    assert_eq!(
        imported_view_frame(&mut device, &mut pool, texture, true),
        first
    );

    imported_view_frame(&mut device, &mut pool, texture, false);
    assert!(
        device.destroy(first.unwrap()).is_err(),
        "a frame left it unused"
    );
    device.destroy(texture).unwrap();
}

#[test]
fn two_transients_with_one_descriptor_get_distinct_resources() {
    let mut device = Device::null();
    let mut pool = TransientPool::default();
    let mut graph = RenderGraph::new();
    let a = graph.create_buffer("a", storage_buffer(16));
    let b = graph.create_buffer("b", storage_buffer(16));
    let got = RefCell::new(None);
    graph
        .add_pass("both", PassKind::Compute)
        .buffer(a, Access::StorageWrite(CS))
        .buffer(b, Access::StorageWrite(CS))
        .side_effect()
        .record(|ctx| {
            *got.borrow_mut() = Some((ctx.buffer(a), ctx.buffer(b)));
            Ok(())
        });
    graph
        .compile()
        .unwrap()
        .execute(&mut device, &mut pool)
        .unwrap();
    let (a, b) = got.into_inner().unwrap();
    assert_ne!(a, b);
}

#[test]
fn describe_lists_passes_resources_and_barriers() {
    let mut device = Device::null();
    let mut graph = RenderGraph::new();
    let args = graph.create_buffer("args", storage_buffer(16));
    let (out, _) = imported_buffer(&mut device, &mut graph, "out");
    graph
        .add_pass("cull", PassKind::Compute)
        .buffer(args, Access::StorageWrite(CS));
    graph
        .add_pass("unused", PassKind::Compute)
        .buffer(args, Access::StorageRead(CS));
    graph
        .add_pass("draw", PassKind::Render)
        .buffer(args, Access::IndirectArgs)
        .buffer(out, Access::StorageWrite(ShaderStages::FRAGMENT));

    let json = graph.compile().unwrap().describe();
    let passes = json["passes"].as_array().unwrap();
    let names: Vec<_> = passes
        .iter()
        .map(|p| (p["name"].as_str().unwrap(), p["culled"].as_bool().unwrap()))
        .collect();
    assert_eq!(names, [("cull", false), ("unused", true), ("draw", false)]);
    assert_eq!(passes[2]["kind"], "Render");
    assert_eq!(passes[2]["barriers"][0]["resource"], "args");
    assert_eq!(passes[2]["barriers"][0]["after"], "IndirectArgs");
    assert_eq!(passes[0]["uses"][0]["write"], true);

    let args_json = &json["resources"][0];
    assert_eq!(args_json["name"], "args");
    assert_eq!(args_json["type"], "buffer");
    assert_eq!(args_json["imported"], false);
    assert_eq!(args_json["lifetime"], serde_json::json!(["cull", "draw"]));
    assert_eq!(json["resources"][1]["imported"], true);
    assert_eq!(json["final_barriers"][0]["resource"], "out");
}
