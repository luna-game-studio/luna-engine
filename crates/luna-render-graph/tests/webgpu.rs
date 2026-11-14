//! A render graph executed on the wgpu backend, natively on whatever adapter wgpu picks.
#![cfg(not(target_arch = "wasm32"))]

use luna_render_graph::*;
use luna_rhi::*;

const SIZE: u32 = 64;
const ROW: u32 = SIZE * 4;

/// Held while a test has a device open: one device at a time per process (wgpu devices opened on
/// parallel threads crash inside the Vulkan loader).
fn one_at_a_time() -> std::sync::MutexGuard<'static, ()> {
    static GPU: std::sync::Mutex<()> = std::sync::Mutex::new(());
    GPU.lock().unwrap_or_else(|e| e.into_inner())
}

fn storage(binding: u32, visibility: ShaderStages, read_only: bool) -> BindGroupLayoutEntry {
    BindGroupLayoutEntry {
        binding,
        visibility,
        kind: BindingKind::StorageBuffer {
            read_only,
            dynamic_offset: false,
        },
        count: None,
    }
}

fn bind(
    ctx: &mut PassContext,
    layout: BindGroupLayoutHandle,
    buffers: &[BufferHandle],
) -> Result<BindGroupHandle> {
    let entries = buffers
        .iter()
        .enumerate()
        .map(|(i, b)| BindGroupEntry {
            binding: i as u32,
            resource: BindingResource::whole(*b),
        })
        .collect();
    ctx.bind_group(&BindGroupDesc { layout, entries })
}

#[test]
fn compute_generated_indirect_draw_is_rendered_and_read_back() {
    let _gpu = one_at_a_time();
    let mut device = match pollster::block_on(Device::webgpu()) {
        Ok(device) => device,
        Err(RhiError::NoAdapter) => return println!("skipping: no GPU adapter"),
        Err(e) => panic!("device creation failed: {e}"),
    };
    let shader = device
        .create_shader(
            "@group(0) @binding(0) var<storage, read_write> args: array<u32>;
             @group(0) @binding(1) var<storage, read_write> out_positions: array<vec2f>;
             @compute @workgroup_size(1) fn generate() {
                 args[0] = 3u; args[1] = 1u; args[2] = 0u; args[3] = 0u;
                 out_positions[0] = vec2f(-1.0, -1.0);
                 out_positions[1] = vec2f(1.0, -1.0);
                 out_positions[2] = vec2f(-1.0, 1.0);
             }",
        )
        .unwrap();
    let raster_shader = device
        .create_shader(
            "@group(0) @binding(0) var<storage, read> positions: array<vec2f>;
             @vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
                 return vec4f(positions[i], 0.0, 1.0);
             }
             @fragment fn fs() -> @location(0) u32 { return 7u; }",
        )
        .unwrap();
    let gen_bgl = device
        .create_bind_group_layout(&[
            storage(0, ShaderStages::COMPUTE, false),
            storage(1, ShaderStages::COMPUTE, false),
        ])
        .unwrap();
    let gen_layout = device.create_pipeline_layout(&[gen_bgl]).unwrap();
    let generate = device
        .create_compute_pipeline(&ComputePipelineDesc {
            layout: gen_layout,
            compute: ShaderEntry::new(shader, "generate"),
        })
        .unwrap();
    let raster_bgl = device
        .create_bind_group_layout(&[storage(0, ShaderStages::VERTEX, true)])
        .unwrap();
    let raster_layout = device.create_pipeline_layout(&[raster_bgl]).unwrap();
    let raster = device
        .create_render_pipeline(&RenderPipelineDesc {
            layout: raster_layout,
            vertex: ShaderEntry::new(raster_shader, "vs"),
            vertex_buffers: vec![],
            fragment: Some(ShaderEntry::new(raster_shader, "fs")),
            color_targets: vec![ColorTarget {
                format: TextureFormat::R32Uint,
                blend: BlendMode::Replace,
            }],
            primitive: PrimitiveState::default(),
            depth: None,
        })
        .unwrap();
    let readback_desc = BufferDesc {
        size: (ROW * SIZE) as u64,
        usage: BufferUsage::COPY_DST | BufferUsage::COPY_SRC,
    };
    let readback = device.create_buffer(&readback_desc).unwrap();
    let mut pool = TransientPool::default();

    for frame in 0..2 {
        let mut graph = RenderGraph::new();
        let args = graph.create_buffer(
            "args",
            BufferDesc {
                size: 16,
                usage: BufferUsage::STORAGE | BufferUsage::INDIRECT,
            },
        );
        let positions = graph.create_buffer(
            "positions",
            BufferDesc {
                size: 24,
                usage: BufferUsage::STORAGE,
            },
        );
        let vis = graph.create_texture(
            "vis",
            TextureDesc::d2(
                TextureFormat::R32Uint,
                SIZE,
                SIZE,
                TextureUsage::RENDER_TARGET | TextureUsage::COPY_SRC,
            ),
        );
        let out = graph.import_buffer(
            "readback",
            readback,
            readback_desc,
            ResourceState::Undefined,
            ResourceState::CopyDst,
        );
        let cs = ShaderStages::COMPUTE;
        graph
            .add_pass("generate", PassKind::Compute)
            .buffer(args, Access::StorageWrite(cs))
            .buffer(positions, Access::StorageWrite(cs))
            .record(|ctx| {
                let group = bind(ctx, gen_bgl, &[ctx.buffer(args), ctx.buffer(positions)])?;
                ctx.push(Command::SetComputePipeline(generate))
                    .push(Command::SetBindGroup {
                        index: 0,
                        group,
                        dynamic_offsets: vec![],
                    })
                    .push(Command::Dispatch { x: 1, y: 1, z: 1 });
                Ok(())
            });
        graph
            .add_pass("raster", PassKind::Render)
            .buffer(args, Access::IndirectArgs)
            .buffer(positions, Access::StorageRead(ShaderStages::VERTEX))
            .color_attachment(vis, LoadOp::Clear([0.0; 4]), StoreOp::Store)
            .record(|ctx| {
                let group = bind(ctx, raster_bgl, &[ctx.buffer(positions)])?;
                let args = ctx.buffer(args);
                ctx.push(Command::SetRenderPipeline(raster))
                    .push(Command::SetBindGroup {
                        index: 0,
                        group,
                        dynamic_offsets: vec![],
                    })
                    .push(Command::DrawIndirect {
                        buffer: args,
                        offset: 0,
                        count: 1,
                    });
                Ok(())
            });
        graph
            .add_pass("readback", PassKind::Transfer)
            .texture(vis, Access::CopySrc)
            .buffer(out, Access::CopyDst)
            .record(|ctx| {
                let src = TextureRegion {
                    texture: ctx.texture(vis),
                    mip: 0,
                    origin: [0, 0, 0],
                    size: [SIZE, SIZE, 1],
                };
                let dst = ctx.buffer(out);
                ctx.push(Command::CopyTextureToBuffer {
                    src,
                    dst,
                    dst_offset: 0,
                    bytes_per_row: ROW,
                });
                Ok(())
            });

        graph
            .compile()
            .unwrap()
            .execute(&mut device, &mut pool)
            .unwrap();
        let bytes = device.read_buffer(readback, 0, readback_desc.size).unwrap();
        let pixel = |x: u32, y: u32| {
            let i = ((y * SIZE + x) * 4) as usize;
            u32::from_le_bytes(bytes[i..i + 4].try_into().unwrap())
        };
        assert_eq!(pixel(1, SIZE - 2), 7, "frame {frame}: inside the triangle");
        assert_eq!(pixel(SIZE - 2, 1), 0, "frame {frame}: outside the triangle");
        device
            .write_buffer(readback, 0, &vec![0; readback_desc.size as usize])
            .unwrap();
    }
    pool.clear(&mut device);
}

#[test]
fn a_pass_that_loads_its_attachment_and_draws_into_a_rectangle_keeps_the_other_texels() {
    let _gpu = one_at_a_time();
    let mut device = match pollster::block_on(Device::webgpu()) {
        Ok(device) => device,
        Err(RhiError::NoAdapter) => return println!("skipping: no GPU adapter"),
        Err(e) => panic!("device creation failed: {e}"),
    };
    // One red triangle that covers all of clip space.
    let shader = device
        .create_shader(
            "@vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
                 return vec4f(vec2f(vec2u(i & 1u, i >> 1u)) * 4.0 - 1.0, 0.0, 1.0);
             }
             @fragment fn fs() -> @location(0) vec4f { return vec4f(1.0, 0.0, 0.0, 1.0); }",
        )
        .unwrap();
    let layout = device.create_pipeline_layout(&[]).unwrap();
    let fill = device
        .create_render_pipeline(&RenderPipelineDesc {
            layout,
            vertex: ShaderEntry::new(shader, "vs"),
            vertex_buffers: vec![],
            fragment: Some(ShaderEntry::new(shader, "fs")),
            color_targets: vec![ColorTarget {
                format: TextureFormat::Rgba8Unorm,
                blend: BlendMode::Replace,
            }],
            primitive: PrimitiveState::default(),
            depth: None,
        })
        .unwrap();
    let readback_desc = BufferDesc {
        size: (ROW * SIZE) as u64,
        usage: BufferUsage::COPY_DST | BufferUsage::COPY_SRC,
    };
    let readback = device.create_buffer(&readback_desc).unwrap();
    let mut pool = TransientPool::default();

    let mut graph = RenderGraph::new();
    let atlas = graph.create_texture(
        "atlas",
        TextureDesc::d2(
            TextureFormat::Rgba8Unorm,
            SIZE,
            SIZE,
            TextureUsage::RENDER_TARGET | TextureUsage::COPY_SRC,
        ),
    );
    let out = graph.import_buffer(
        "readback",
        readback,
        readback_desc,
        ResourceState::Undefined,
        ResourceState::CopyDst,
    );
    graph
        .add_pass("clear", PassKind::Render)
        .color_attachment(atlas, LoadOp::Clear([0.0, 0.0, 1.0, 1.0]), StoreOp::Store)
        .record(|_| Ok(()));
    // Columns 16..48 of rows 32..48.
    graph
        .add_pass("tile", PassKind::Render)
        .color_attachment(atlas, LoadOp::Load, StoreOp::Store)
        .record(|ctx| {
            ctx.push(Command::SetRenderPipeline(fill))
                .push(Command::SetViewport {
                    x: 16,
                    y: 32,
                    width: 32,
                    height: 16,
                })
                .push(Command::Draw {
                    vertex_count: 3,
                    instance_count: 1,
                    first_vertex: 0,
                    first_instance: 0,
                });
            Ok(())
        });
    graph
        .add_pass("readback", PassKind::Transfer)
        .texture(atlas, Access::CopySrc)
        .buffer(out, Access::CopyDst)
        .record(|ctx| {
            let src = TextureRegion {
                texture: ctx.texture(atlas),
                mip: 0,
                origin: [0, 0, 0],
                size: [SIZE, SIZE, 1],
            };
            let dst = ctx.buffer(out);
            ctx.push(Command::CopyTextureToBuffer {
                src,
                dst,
                dst_offset: 0,
                bytes_per_row: ROW,
            });
            Ok(())
        });
    graph
        .compile()
        .unwrap()
        .execute(&mut device, &mut pool)
        .unwrap();

    let bytes = device.read_buffer(readback, 0, readback_desc.size).unwrap();
    let pixel = |x: u32, y: u32| {
        let i = ((y * SIZE + x) * 4) as usize;
        <[u8; 4]>::try_from(&bytes[i..i + 4]).unwrap()
    };
    let (red, blue) = ([255, 0, 0, 255], [0, 0, 255, 255]);
    for (x, y) in [(16, 32), (47, 32), (16, 47), (47, 47)] {
        assert_eq!(pixel(x, y), red, "({x}, {y}) is a corner of the rectangle");
    }
    for (x, y) in [(15, 32), (48, 32), (16, 31), (47, 48), (0, 0), (63, 63)] {
        assert_eq!(pixel(x, y), blue, "({x}, {y}) is outside the rectangle");
    }
    pool.clear(&mut device);
}
