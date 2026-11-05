//! Backend-generic checks. Each takes a `Device` and panics on failure, so every backend's
//! test suite can run the same functions. All but `buffer_round_trip` execute shaders.

use crate::*;

/// A conformance check.
pub type Check = fn(&mut Device);

/// Every check, by name.
pub const ALL: &[(&str, Check)] = &[
    ("buffer_round_trip", buffer_round_trip),
    (
        "compute_writes_storage_buffer",
        compute_writes_storage_buffer,
    ),
    (
        "dispatch_indirect_uses_gpu_written_arguments",
        dispatch_indirect_uses_gpu_written_arguments,
    ),
    ("render_triangle_to_texture", render_triangle_to_texture),
    (
        "draw_indirect_pulls_vertices_from_storage",
        draw_indirect_pulls_vertices_from_storage,
    ),
    (
        "r32uint_color_target_with_depth",
        r32uint_color_target_with_depth,
    ),
    ("pass_timestamps", pass_timestamps),
    (
        "render_target_is_sampled_then_copied",
        render_target_is_sampled_then_copied,
    ),
    (
        "texture_upload_is_sampled_by_compute",
        texture_upload_is_sampled_by_compute,
    ),
    (
        "dynamic_offset_selects_uniform_slice",
        dynamic_offset_selects_uniform_slice,
    ),
];

fn bytes(words: &[u32]) -> Vec<u8> {
    words.iter().flat_map(|w| w.to_le_bytes()).collect()
}

fn words(bytes: &[u8]) -> Vec<u32> {
    bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|c| u32::from_le_bytes(*c))
        .collect()
}

fn buffer(device: &mut Device, size: u64, usage: BufferUsage) -> BufferHandle {
    device.create_buffer(&BufferDesc { size, usage }).unwrap()
}

fn storage(binding: u32, visibility: ShaderStages, read_only: bool) -> BindGroupLayoutEntry {
    BindGroupLayoutEntry {
        binding,
        visibility,
        kind: BindingKind::StorageBuffer {
            read_only,
            dynamic_offset: false,
        },
    }
}

/// A bind group layout + bind group over whole buffers, one binding per buffer in order.
fn bind_buffers(
    device: &mut Device,
    entries: &[BindGroupLayoutEntry],
    buffers: &[BufferHandle],
) -> (PipelineLayoutHandle, BindGroupHandle) {
    let bgl = device.create_bind_group_layout(entries).unwrap();
    let layout = device.create_pipeline_layout(&[bgl]).unwrap();
    let entries = entries
        .iter()
        .zip(buffers)
        .map(|(e, b)| BindGroupEntry {
            binding: e.binding,
            resource: BindingResource::whole(*b),
        })
        .collect();
    let group = device
        .create_bind_group(&BindGroupDesc {
            layout: bgl,
            entries,
        })
        .unwrap();
    (layout, group)
}

/// Host write, GPU buffer-to-buffer copy and host readback preserve the bytes.
pub fn buffer_round_trip(device: &mut Device) {
    let usage = BufferUsage::COPY_SRC | BufferUsage::COPY_DST;
    let a = buffer(device, 64, usage);
    let b = buffer(device, 64, usage);
    let data = bytes(&[1, 2, 3, 0xdead_beef]);

    device.write_buffer(a, 16, &data).unwrap();
    assert_eq!(device.read_buffer(a, 16, 16).unwrap(), data);

    let mut list = CommandList::new();
    list.push(Command::CopyBufferToBuffer {
        src: a,
        src_offset: 16,
        dst: b,
        dst_offset: 32,
        size: 16,
    });
    device.submit(&list).unwrap();
    assert_eq!(
        words(&device.read_buffer(b, 32, 16).unwrap()),
        [1, 2, 3, 0xdead_beef]
    );
}

/// A compute shader writes every element of a storage buffer.
pub fn compute_writes_storage_buffer(device: &mut Device) {
    let out = buffer(device, 64 * 4, BufferUsage::STORAGE | BufferUsage::COPY_SRC);
    let (layout, group) = bind_buffers(device, &[storage(0, ShaderStages::COMPUTE, false)], &[out]);
    let shader = device
        .create_shader(
            "@group(0) @binding(0) var<storage, read_write> out: array<u32>;
             @compute @workgroup_size(64) fn main(@builtin(global_invocation_id) id: vec3u) {
                 out[id.x] = id.x * id.x + 1u;
             }",
        )
        .unwrap();
    let pipeline = device
        .create_compute_pipeline(&ComputePipelineDesc {
            layout,
            compute: ShaderEntry::new(shader, "main"),
        })
        .unwrap();

    let mut list = CommandList::new();
    list.push(Command::BeginComputePass(ComputePassDesc::default()))
        .push(Command::SetComputePipeline(pipeline))
        .push(Command::SetBindGroup {
            index: 0,
            group,
            dynamic_offsets: vec![],
        })
        .push(Command::Dispatch { x: 1, y: 1, z: 1 })
        .push(Command::EndComputePass)
        .push(Command::Barrier {
            buffers: vec![BufferBarrier {
                buffer: out,
                before: ResourceState::ShaderReadWrite(ShaderStages::COMPUTE),
                after: ResourceState::CopySrc,
            }],
            textures: vec![],
        });
    device.submit(&list).unwrap();

    let got = words(&device.read_buffer(out, 0, 64 * 4).unwrap());
    assert_eq!(&got[..4], [1, 2, 5, 10]);
    assert_eq!(got[63], 3970);
}

/// One dispatch writes indirect arguments; a following `DispatchIndirect` runs that many workgroups.
pub fn dispatch_indirect_uses_gpu_written_arguments(device: &mut Device) {
    let args = buffer(device, 12, BufferUsage::STORAGE | BufferUsage::INDIRECT);
    let counter = buffer(
        device,
        4,
        BufferUsage::STORAGE | BufferUsage::COPY_SRC | BufferUsage::COPY_DST,
    );
    // Separate bind groups: WebGPU forbids storage and indirect use of one buffer in the same dispatch.
    let (args_layout, args_group) =
        bind_buffers(device, &[storage(0, ShaderStages::COMPUTE, false)], &[args]);
    let (count_layout, count_group) = bind_buffers(
        device,
        &[storage(1, ShaderStages::COMPUTE, false)],
        &[counter],
    );
    let shader = device
        .create_shader(
            "@group(0) @binding(0) var<storage, read_write> args: array<u32, 3>;
             @group(0) @binding(1) var<storage, read_write> counter: atomic<u32>;
             @compute @workgroup_size(1) fn write_args() { args = array<u32, 3>(5u, 1u, 1u); }
             @compute @workgroup_size(2) fn count() { atomicAdd(&counter, 1u); }",
        )
        .unwrap();
    let write_args = device
        .create_compute_pipeline(&ComputePipelineDesc {
            layout: args_layout,
            compute: ShaderEntry::new(shader, "write_args"),
        })
        .unwrap();
    let count = device
        .create_compute_pipeline(&ComputePipelineDesc {
            layout: count_layout,
            compute: ShaderEntry::new(shader, "count"),
        })
        .unwrap();
    device.write_buffer(counter, 0, &[0; 4]).unwrap();

    let rw = ResourceState::ShaderReadWrite(ShaderStages::COMPUTE);
    let mut list = CommandList::new();
    list.push(Command::BeginComputePass(ComputePassDesc::default()))
        .push(Command::SetComputePipeline(write_args))
        .push(Command::SetBindGroup {
            index: 0,
            group: args_group,
            dynamic_offsets: vec![],
        })
        .push(Command::Dispatch { x: 1, y: 1, z: 1 })
        .push(Command::EndComputePass)
        .push(Command::Barrier {
            buffers: vec![BufferBarrier {
                buffer: args,
                before: rw,
                after: ResourceState::IndirectArgs,
            }],
            textures: vec![],
        })
        .push(Command::BeginComputePass(ComputePassDesc::default()))
        .push(Command::SetComputePipeline(count))
        .push(Command::SetBindGroup {
            index: 0,
            group: count_group,
            dynamic_offsets: vec![],
        })
        .push(Command::DispatchIndirect {
            buffer: args,
            offset: 0,
        })
        .push(Command::EndComputePass)
        .push(Command::Barrier {
            buffers: vec![BufferBarrier {
                buffer: counter,
                before: rw,
                after: ResourceState::CopySrc,
            }],
            textures: vec![],
        });
    device.submit(&list).unwrap();

    // 5 workgroups of 2 invocations.
    assert_eq!(words(&device.read_buffer(counter, 0, 4).unwrap()), [10]);
}

const SIZE: u32 = 8;
const ROW: u32 = 256;

/// A render target of `SIZE`² pixels and its view.
fn target(device: &mut Device, format: TextureFormat) -> (TextureHandle, TextureViewHandle) {
    let texture = device
        .create_texture(&TextureDesc::d2(
            format,
            SIZE,
            SIZE,
            TextureUsage::RENDER_TARGET | TextureUsage::COPY_SRC,
        ))
        .unwrap();
    let view = device
        .create_texture_view(&TextureViewDesc::whole(texture))
        .unwrap();
    (texture, view)
}

/// Appends the transition from `before` to copy source and a copy of the whole target into a new buffer.
fn copy_out(
    device: &mut Device,
    list: &mut CommandList,
    texture: TextureHandle,
    before: ResourceState,
) -> BufferHandle {
    let out = buffer(
        device,
        (ROW * SIZE) as u64,
        BufferUsage::COPY_DST | BufferUsage::COPY_SRC,
    );
    list.push(Command::Barrier {
        buffers: vec![],
        textures: vec![TextureBarrier {
            texture,
            range: TextureRange::ALL,
            before,
            after: ResourceState::CopySrc,
        }],
    })
    .push(Command::CopyTextureToBuffer {
        src: TextureRegion {
            texture,
            mip: 0,
            origin: [0; 3],
            size: [SIZE, SIZE, 1],
        },
        dst: out,
        dst_offset: 0,
        bytes_per_row: ROW,
    });
    out
}

/// The 4 bytes of pixel (x, y), y counted from the top row.
fn pixel(device: &mut Device, out: BufferHandle, x: u32, y: u32) -> [u8; 4] {
    device
        .read_buffer(out, (y * ROW + x * 4) as u64, 4)
        .unwrap()
        .try_into()
        .unwrap()
}

fn to_target(texture: TextureHandle) -> Command {
    Command::Barrier {
        buffers: vec![],
        textures: vec![TextureBarrier {
            texture,
            range: TextureRange::ALL,
            before: ResourceState::Undefined,
            after: ResourceState::ColorTarget,
        }],
    }
}

/// A triangle from a vertex buffer lands in an Rgba8 target; pixels outside keep the clear color.
pub fn render_triangle_to_texture(device: &mut Device) {
    let (texture, view) = target(device, TextureFormat::Rgba8Unorm);
    // Bottom-left half of the target: corners bottom-left, bottom-right, top-left.
    let vertices = buffer(device, 24, BufferUsage::VERTEX | BufferUsage::COPY_DST);
    let positions: [f32; 6] = [-1.0, -1.0, 1.0, -1.0, -1.0, 1.0];
    device
        .write_buffer(
            vertices,
            0,
            &positions
                .iter()
                .flat_map(|f| f.to_le_bytes())
                .collect::<Vec<_>>(),
        )
        .unwrap();
    let shader = device
        .create_shader(
            "@vertex fn vs(@location(0) p: vec2f) -> @builtin(position) vec4f { return vec4f(p, 0.0, 1.0); }
             @fragment fn fs() -> @location(0) vec4f { return vec4f(1.0, 0.0, 0.0, 1.0); }",
        )
        .unwrap();
    let layout = device.create_pipeline_layout(&[]).unwrap();
    let pipeline = device
        .create_render_pipeline(&RenderPipelineDesc {
            layout,
            vertex: ShaderEntry::new(shader, "vs"),
            vertex_buffers: vec![VertexBufferLayout {
                stride: 8,
                step: StepMode::Vertex,
                attributes: vec![VertexAttribute {
                    location: 0,
                    format: VertexFormat::Float32x2,
                    offset: 0,
                }],
            }],
            fragment: Some(ShaderEntry::new(shader, "fs")),
            color_targets: vec![ColorTarget {
                format: TextureFormat::Rgba8Unorm,
                blend: BlendMode::Replace,
            }],
            primitive: PrimitiveState::default(),
            depth: None,
        })
        .unwrap();

    let mut list = CommandList::new();
    list.push(to_target(texture))
        .push(Command::BeginRenderPass(RenderPassDesc {
            color: vec![ColorAttachment {
                view,
                load: LoadOp::Clear([0.0, 0.0, 1.0, 1.0]),
                store: StoreOp::Store,
            }],
            ..Default::default()
        }))
        .push(Command::SetRenderPipeline(pipeline))
        .push(Command::SetVertexBuffer {
            slot: 0,
            buffer: vertices,
            offset: 0,
        })
        .push(Command::Draw {
            vertex_count: 3,
            instance_count: 1,
            first_vertex: 0,
            first_instance: 0,
        })
        .push(Command::EndRenderPass);
    let out = copy_out(device, &mut list, texture, ResourceState::ColorTarget);
    device.submit(&list).unwrap();

    assert_eq!(
        pixel(device, out, 1, SIZE - 2),
        [255, 0, 0, 255],
        "inside the triangle"
    );
    assert_eq!(
        pixel(device, out, SIZE - 2, 1),
        [0, 0, 255, 255],
        "outside the triangle"
    );
}

/// Multi-draw indirect with vertices pulled from a storage buffer by `vertex_index`; a draw with
/// zero vertices (a culled slot) draws nothing.
pub fn draw_indirect_pulls_vertices_from_storage(device: &mut Device) {
    let (texture, view) = target(device, TextureFormat::Rgba8Unorm);
    // Vertices 0..3: top-right half. Vertices 3..6: bottom-left half, culled below.
    let positions: [f32; 12] = [
        1.0, 1.0, -1.0, 1.0, 1.0, -1.0, -1.0, -1.0, 1.0, -1.0, -1.0, 1.0,
    ];
    let vertices = buffer(device, 48, BufferUsage::STORAGE | BufferUsage::COPY_DST);
    device
        .write_buffer(
            vertices,
            0,
            &positions
                .iter()
                .flat_map(|f| f.to_le_bytes())
                .collect::<Vec<_>>(),
        )
        .unwrap();
    let args = buffer(device, 32, BufferUsage::INDIRECT | BufferUsage::COPY_DST);
    device
        .write_buffer(args, 0, &bytes(&[3, 1, 0, 0, 0, 1, 3, 0]))
        .unwrap();

    let (layout, group) = bind_buffers(
        device,
        &[storage(0, ShaderStages::VERTEX, true)],
        &[vertices],
    );
    let shader = device
        .create_shader(
            "@group(0) @binding(0) var<storage, read> positions: array<vec2f>;
             @vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f { return vec4f(positions[i], 0.0, 1.0); }
             @fragment fn fs() -> @location(0) vec4f { return vec4f(0.0, 1.0, 0.0, 1.0); }",
        )
        .unwrap();
    let pipeline = device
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

    let mut list = CommandList::new();
    list.push(to_target(texture))
        .push(Command::BeginRenderPass(RenderPassDesc {
            color: vec![ColorAttachment {
                view,
                load: LoadOp::Clear([0.0, 0.0, 0.0, 1.0]),
                store: StoreOp::Store,
            }],
            ..Default::default()
        }))
        .push(Command::SetRenderPipeline(pipeline))
        .push(Command::SetBindGroup {
            index: 0,
            group,
            dynamic_offsets: vec![],
        })
        .push(Command::DrawIndirect {
            buffer: args,
            offset: 0,
            count: 2,
        })
        .push(Command::EndRenderPass);
    let out = copy_out(device, &mut list, texture, ResourceState::ColorTarget);
    device.submit(&list).unwrap();

    assert_eq!(
        pixel(device, out, SIZE - 2, 1),
        [0, 255, 0, 255],
        "drawn by the first argument block"
    );
    assert_eq!(
        pixel(device, out, 1, SIZE - 2),
        [0, 0, 0, 255],
        "the zero-vertex block draws nothing"
    );
}

/// A visibility-buffer style pass: full 32-bit ids written to an R32Uint target with a reverse-Z
/// depth test; the integer clear value survives where nothing is drawn.
pub fn r32uint_color_target_with_depth(device: &mut Device) {
    let (texture, view) = target(device, TextureFormat::R32Uint);
    let depth_texture = device
        .create_texture(&TextureDesc::d2(
            TextureFormat::Depth32Float,
            SIZE,
            SIZE,
            TextureUsage::RENDER_TARGET,
        ))
        .unwrap();
    let depth_view = device
        .create_texture_view(&TextureViewDesc::whole(depth_texture))
        .unwrap();
    let shader = device
        .create_shader(
            "struct V { @builtin(position) pos: vec4f, @location(0) @interpolate(flat) id: u32 }
             @vertex fn vs(@builtin(vertex_index) i: u32) -> V {
                 var p = array<vec2f, 3>(vec2f(-1.0, -1.0), vec2f(1.0, -1.0), vec2f(-1.0, 1.0));
                 return V(vec4f(p[i], 0.5, 1.0), 0x80000001u);
             }
             @fragment fn fs(v: V) -> @location(0) u32 { return v.id; }",
        )
        .unwrap();
    let layout = device.create_pipeline_layout(&[]).unwrap();
    let pipeline = device
        .create_render_pipeline(&RenderPipelineDesc {
            layout,
            vertex: ShaderEntry::new(shader, "vs"),
            vertex_buffers: vec![],
            fragment: Some(ShaderEntry::new(shader, "fs")),
            color_targets: vec![ColorTarget {
                format: TextureFormat::R32Uint,
                blend: BlendMode::Replace,
            }],
            primitive: PrimitiveState::default(),
            depth: Some(DepthState {
                format: TextureFormat::Depth32Float,
                write: true,
                compare: CompareFn::Greater,
            }),
        })
        .unwrap();

    let mut list = CommandList::new();
    list.push(to_target(texture))
        .push(Command::Barrier {
            buffers: vec![],
            textures: vec![TextureBarrier {
                texture: depth_texture,
                range: TextureRange::ALL,
                before: ResourceState::Undefined,
                after: ResourceState::DepthWrite,
            }],
        })
        .push(Command::BeginRenderPass(RenderPassDesc {
            color: vec![ColorAttachment {
                view,
                load: LoadOp::Clear([u32::MAX as f64, 0.0, 0.0, 0.0]),
                store: StoreOp::Store,
            }],
            depth: Some(DepthAttachment {
                view: depth_view,
                load: LoadOp::Clear(0.0),
                store: StoreOp::Discard,
            }),
            timestamps: None,
        }))
        .push(Command::SetRenderPipeline(pipeline))
        .push(Command::Draw {
            vertex_count: 3,
            instance_count: 1,
            first_vertex: 0,
            first_instance: 0,
        })
        .push(Command::EndRenderPass);
    let out = copy_out(device, &mut list, texture, ResourceState::ColorTarget);
    device.submit(&list).unwrap();

    assert_eq!(
        u32::from_le_bytes(pixel(device, out, 1, SIZE - 2)),
        0x8000_0001,
        "id written by the triangle"
    );
    assert_eq!(
        u32::from_le_bytes(pixel(device, out, SIZE - 2, 1)),
        u32::MAX,
        "integer clear value"
    );
}

/// Pass begin/end timestamps resolve to non-decreasing ticks. Passes trivially without the capability.
pub fn pass_timestamps(device: &mut Device) {
    if device.capabilities().timestamps == Timestamps::None {
        println!("skipping pass_timestamps: no timestamp capability");
        return;
    }
    let query_set = device.create_query_set(2).unwrap();
    let resolved = buffer(
        device,
        16,
        BufferUsage::QUERY_RESOLVE | BufferUsage::COPY_SRC,
    );
    let shader = device
        .create_shader("@compute @workgroup_size(1) fn main() {}")
        .unwrap();
    let layout = device.create_pipeline_layout(&[]).unwrap();
    let pipeline = device
        .create_compute_pipeline(&ComputePipelineDesc {
            layout,
            compute: ShaderEntry::new(shader, "main"),
        })
        .unwrap();

    let mut list = CommandList::new();
    list.push(Command::BeginComputePass(ComputePassDesc {
        timestamps: Some(PassTimestamps {
            query_set,
            begin: Some(0),
            end: Some(1),
        }),
    }))
    .push(Command::SetComputePipeline(pipeline))
    .push(Command::Dispatch { x: 1, y: 1, z: 1 })
    .push(Command::EndComputePass)
    .push(Command::ResolveQuerySet {
        query_set,
        first: 0,
        count: 2,
        dst: resolved,
        dst_offset: 0,
    });
    device.submit(&list).unwrap();

    let ticks: Vec<u64> = device
        .read_buffer(resolved, 0, 16)
        .unwrap()
        .as_chunks::<8>()
        .0
        .iter()
        .map(|c| u64::from_le_bytes(*c))
        .collect();
    assert!(ticks[1] >= ticks[0], "{ticks:?}");
}

/// A compute pipeline that writes `pack4x8unorm(textureLoad(tex, id.xy))` of each texel of a
/// `width`-wide texture into a storage buffer, and its bind group over `view` and `out`.
fn texel_reader(
    device: &mut Device,
    view: TextureViewHandle,
    out: BufferHandle,
    width: u32,
) -> (ComputePipelineHandle, BindGroupHandle) {
    let entries = [
        BindGroupLayoutEntry {
            binding: 0,
            visibility: ShaderStages::COMPUTE,
            kind: BindingKind::SampledTexture {
                sample_type: SampleType::Float,
                dimension: ViewDimension::D2,
            },
        },
        storage(1, ShaderStages::COMPUTE, false),
    ];
    let bgl = device.create_bind_group_layout(&entries).unwrap();
    let layout = device.create_pipeline_layout(&[bgl]).unwrap();
    let group = device
        .create_bind_group(&BindGroupDesc {
            layout: bgl,
            entries: vec![
                BindGroupEntry {
                    binding: 0,
                    resource: BindingResource::TextureView(view),
                },
                BindGroupEntry {
                    binding: 1,
                    resource: BindingResource::whole(out),
                },
            ],
        })
        .unwrap();
    let shader = device
        .create_shader(&format!(
            "@group(0) @binding(0) var tex: texture_2d<f32>;
             @group(0) @binding(1) var<storage, read_write> out: array<u32>;
             @compute @workgroup_size({width}, {width}) fn main(@builtin(global_invocation_id) id: vec3u) {{
                 out[id.y * {width}u + id.x] = pack4x8unorm(textureLoad(tex, id.xy, 0));
             }}"
        ))
        .unwrap();
    let pipeline = device
        .create_compute_pipeline(&ComputePipelineDesc {
            layout,
            compute: ShaderEntry::new(shader, "main"),
        })
        .unwrap();
    (pipeline, group)
}

fn dispatch_once(list: &mut CommandList, pipeline: ComputePipelineHandle, group: BindGroupHandle) {
    list.push(Command::BeginComputePass(ComputePassDesc::default()))
        .push(Command::SetComputePipeline(pipeline))
        .push(Command::SetBindGroup {
            index: 0,
            group,
            dynamic_offsets: vec![],
        })
        .push(Command::Dispatch { x: 1, y: 1, z: 1 })
        .push(Command::EndComputePass);
}

/// One texture used as render target, then sampled by a compute shader, then copied to a buffer:
/// the cleared color survives every transition.
pub fn render_target_is_sampled_then_copied(device: &mut Device) {
    let texture = device
        .create_texture(&TextureDesc::d2(
            TextureFormat::Rgba8Unorm,
            SIZE,
            SIZE,
            TextureUsage::RENDER_TARGET | TextureUsage::SAMPLED | TextureUsage::COPY_SRC,
        ))
        .unwrap();
    let view = device
        .create_texture_view(&TextureViewDesc::whole(texture))
        .unwrap();
    let sampled = buffer(
        device,
        (SIZE * SIZE * 4) as u64,
        BufferUsage::STORAGE | BufferUsage::COPY_SRC,
    );
    let (pipeline, group) = texel_reader(device, view, sampled, SIZE);
    let read = ResourceState::ShaderRead(ShaderStages::COMPUTE);

    let mut list = CommandList::new();
    list.push(to_target(texture))
        .push(Command::BeginRenderPass(RenderPassDesc {
            color: vec![ColorAttachment {
                view,
                load: LoadOp::Clear([1.0, 0.0, 1.0, 1.0]),
                store: StoreOp::Store,
            }],
            ..Default::default()
        }))
        .push(Command::EndRenderPass)
        .push(Command::Barrier {
            buffers: vec![],
            textures: vec![TextureBarrier {
                texture,
                range: TextureRange::ALL,
                before: ResourceState::ColorTarget,
                after: read,
            }],
        });
    dispatch_once(&mut list, pipeline, group);
    list.push(Command::Barrier {
        buffers: vec![BufferBarrier {
            buffer: sampled,
            before: ResourceState::ShaderReadWrite(ShaderStages::COMPUTE),
            after: ResourceState::CopySrc,
        }],
        textures: vec![],
    });
    let copied = copy_out(device, &mut list, texture, read);
    device.submit(&list).unwrap();

    let magenta = [255, 0, 255, 255];
    let texels = words(
        &device
            .read_buffer(sampled, 0, (SIZE * SIZE * 4) as u64)
            .unwrap(),
    );
    assert!(
        texels.iter().all(|&t| t == u32::from_le_bytes(magenta)),
        "sampled: {texels:x?}"
    );
    assert_eq!(pixel(device, copied, SIZE - 1, SIZE - 1), magenta, "copied");
}

/// `write_texture` leaves the written texels in `CopyDst`; after a transition a compute shader
/// reads them back exactly.
pub fn texture_upload_is_sampled_by_compute(device: &mut Device) {
    const W: u32 = 4;
    let texture = device
        .create_texture(&TextureDesc::d2(
            TextureFormat::Rgba8Unorm,
            W,
            W,
            TextureUsage::COPY_DST | TextureUsage::SAMPLED,
        ))
        .unwrap();
    let view = device
        .create_texture_view(&TextureViewDesc::whole(texture))
        .unwrap();
    let data: Vec<u8> = (0..W * W)
        .flat_map(|i| [i as u8, 255 - i as u8, 7, 255])
        .collect();
    device
        .write_texture(
            TextureRegion {
                texture,
                mip: 0,
                origin: [0; 3],
                size: [W, W, 1],
            },
            &data,
            W * 4,
        )
        .unwrap();
    let out = buffer(
        device,
        (W * W * 4) as u64,
        BufferUsage::STORAGE | BufferUsage::COPY_SRC,
    );
    let (pipeline, group) = texel_reader(device, view, out, W);

    let mut list = CommandList::new();
    list.push(Command::Barrier {
        buffers: vec![],
        textures: vec![TextureBarrier {
            texture,
            range: TextureRange::ALL,
            before: ResourceState::CopyDst,
            after: ResourceState::ShaderRead(ShaderStages::COMPUTE),
        }],
    });
    dispatch_once(&mut list, pipeline, group);
    list.push(Command::Barrier {
        buffers: vec![BufferBarrier {
            buffer: out,
            before: ResourceState::ShaderReadWrite(ShaderStages::COMPUTE),
            after: ResourceState::CopySrc,
        }],
        textures: vec![],
    });
    device.submit(&list).unwrap();

    assert_eq!(
        device.read_buffer(out, 0, (W * W * 4) as u64).unwrap(),
        data
    );
}

/// A dynamic offset given at `SetBindGroup` selects which 256-byte slice of a uniform buffer the
/// shader reads; the bind group is set before the pipeline.
pub fn dynamic_offset_selects_uniform_slice(device: &mut Device) {
    let uniforms = buffer(device, 512, BufferUsage::UNIFORM | BufferUsage::COPY_DST);
    device
        .write_buffer(uniforms, 0, &bytes(&[7, 0, 0, 0]))
        .unwrap();
    device
        .write_buffer(uniforms, 256, &bytes(&[42, 0, 0, 0]))
        .unwrap();
    let out = buffer(device, 4, BufferUsage::STORAGE | BufferUsage::COPY_SRC);
    let entries = [
        BindGroupLayoutEntry {
            binding: 0,
            visibility: ShaderStages::COMPUTE,
            kind: BindingKind::UniformBuffer {
                dynamic_offset: true,
            },
        },
        storage(1, ShaderStages::COMPUTE, false),
    ];
    let bgl = device.create_bind_group_layout(&entries).unwrap();
    let layout = device.create_pipeline_layout(&[bgl]).unwrap();
    let group = device
        .create_bind_group(&BindGroupDesc {
            layout: bgl,
            entries: vec![
                BindGroupEntry {
                    binding: 0,
                    resource: BindingResource::Buffer {
                        buffer: uniforms,
                        offset: 0,
                        size: Some(16),
                    },
                },
                BindGroupEntry {
                    binding: 1,
                    resource: BindingResource::whole(out),
                },
            ],
        })
        .unwrap();
    let shader = device
        .create_shader(
            "@group(0) @binding(0) var<uniform> u: vec4u;
             @group(0) @binding(1) var<storage, read_write> out: u32;
             @compute @workgroup_size(1) fn main() { out = u.x; }",
        )
        .unwrap();
    let pipeline = device
        .create_compute_pipeline(&ComputePipelineDesc {
            layout,
            compute: ShaderEntry::new(shader, "main"),
        })
        .unwrap();

    let mut list = CommandList::new();
    list.push(Command::BeginComputePass(ComputePassDesc::default()))
        .push(Command::SetBindGroup {
            index: 0,
            group,
            dynamic_offsets: vec![256],
        })
        .push(Command::SetComputePipeline(pipeline))
        .push(Command::Dispatch { x: 1, y: 1, z: 1 })
        .push(Command::EndComputePass)
        .push(Command::Barrier {
            buffers: vec![BufferBarrier {
                buffer: out,
                before: ResourceState::ShaderReadWrite(ShaderStages::COMPUTE),
                after: ResourceState::CopySrc,
            }],
            textures: vec![],
        });
    device.submit(&list).unwrap();

    assert_eq!(words(&device.read_buffer(out, 0, 4).unwrap()), [42]);
}
