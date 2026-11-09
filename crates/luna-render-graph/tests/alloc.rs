//! Building and compiling a frame graph again from a pool's storage allocates nothing.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

use luna_render_graph::*;
use luna_rhi::*;

thread_local! {
    static ALLOCATIONS: Cell<usize> = const { Cell::new(0) };
}

struct Counting;

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCATIONS.with(|n| n.set(n.get() + 1));
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        ALLOCATIONS.with(|n| n.set(n.get() + 1));
        unsafe { System.realloc(ptr, layout, size) }
    }
}

#[global_allocator]
static COUNTING: Counting = Counting;

fn allocations() -> usize {
    ALLOCATIONS.with(Cell::get)
}

const CS: ShaderStages = ShaderStages::COMPUTE;

/// A frame shaped like the renderer's: imported scene buffers, a mip chain built one pass per
/// level, indexed pass names and recording closures that capture handles.
fn build(graph: &mut RenderGraph<'static>, scene_buffer: BufferHandle) {
    let desc = BufferDesc {
        size: 1024,
        usage: BufferUsage::STORAGE | BufferUsage::COPY_DST,
    };
    let rest = ResourceState::ShaderRead(ShaderStages::all());
    let scene = graph.import_buffer("scene", scene_buffer, desc, rest, rest);
    let queue = graph.create_buffer("queue", desc);
    let hzb = graph.create_texture(
        "hzb",
        TextureDesc {
            mip_count: 6,
            ..TextureDesc::d2(
                TextureFormat::R32Float,
                32,
                32,
                TextureUsage::STORAGE | TextureUsage::SAMPLED,
            )
        },
    );
    graph
        .add_pass("clear", PassKind::Transfer)
        .buffer(queue, Access::CopyDst)
        .record(move |ctx| {
            let buffer = ctx.buffer(queue);
            ctx.push(Command::ClearBuffer {
                buffer,
                offset: 0,
                size: 16,
            });
            Ok(())
        });
    for level in 0..8u32 {
        graph
            .add_pass(Name::indexed("bvh_", level.into()), PassKind::Compute)
            .buffer(queue, Access::StorageWrite(CS))
            .buffer(scene, Access::StorageRead(CS))
            .record(move |ctx| {
                assert!(level < 8);
                ctx.buffer(queue);
                Ok(())
            });
    }
    for mip in 0..6 {
        let pass = graph
            .add_pass(Name::indexed("hzb_", mip.into()), PassKind::Compute)
            .subresource(hzb, TextureRange::mip(mip), Access::StorageWrite(CS));
        let pass = match mip {
            0 => pass.buffer(queue, Access::StorageRead(CS)),
            _ => pass.subresource(hzb, TextureRange::mip(mip - 1), Access::Sampled(CS)),
        };
        pass.record(|_| Ok(()));
    }
    graph
        .add_pass("cull", PassKind::Compute)
        .texture(hzb, Access::Sampled(CS))
        .buffer(scene, Access::StorageWrite(CS))
        .record(|_| Ok(()));
}

#[test]
fn rebuilding_a_frame_graph_from_the_pool_allocates_nothing() {
    let mut device = Device::null();
    let mut pool = TransientPool::default();
    let scene = device
        .create_buffer(&BufferDesc {
            size: 1024,
            usage: BufferUsage::STORAGE | BufferUsage::COPY_DST,
        })
        .unwrap();
    let mut counts = vec![];
    for _ in 0..3 {
        let before = allocations();
        let mut graph = pool.graph();
        build(&mut graph, scene);
        let compiled = graph.compile().unwrap();
        counts.push(allocations() - before);
        let list = compiled.execute(&mut device, &mut pool).unwrap();
        assert!(!list.commands.is_empty());
    }
    assert!(counts[0] > 0, "the first frame fills the storage");
    assert_eq!(counts[2], 0, "allocations per build: {counts:?}");
}

#[test]
fn indexed_names_read_as_base_and_index() {
    let mut graph = RenderGraph::new();
    graph.add_pass(
        Name::indexed("post_process.", 4294967298),
        PassKind::Compute,
    );
    graph
        .add_pass(Name::indexed("bvh_2_args_", 3), PassKind::Compute)
        .side_effect();
    let json = graph.compile().unwrap().describe();
    let names: Vec<&str> = json["passes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["post_process.4294967298", "bvh_2_args_3"]);
}
