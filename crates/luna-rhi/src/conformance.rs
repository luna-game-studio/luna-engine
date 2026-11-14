//! Backend-generic checks. Each takes a `Device` and panics on failure, so every backend's
//! test suite can run the same functions. All but `buffer_round_trip` execute shaders.

use crate::*;

/// A conformance check.
pub type Check = fn(&mut Device);

/// Every check, by name.
pub const ALL: &[(&str, Check)] = &[
    ("buffer_round_trip", buffer_round_trip),
    (
        "host_writes_land_intact_while_earlier_submits_run",
        host_writes_land_intact_while_earlier_submits_run,
    ),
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
        "viewports_and_a_scissor_choose_the_texels_a_draw_reaches",
        viewports_and_a_scissor_choose_the_texels_a_draw_reaches,
    ),
    (
        "draw_indirect_pulls_vertices_from_storage",
        draw_indirect_pulls_vertices_from_storage,
    ),
    (
        "multi_draw_indirect_draws_every_argument_block",
        multi_draw_indirect_draws_every_argument_block,
    ),
    (
        "draw_indirect_count_reads_the_draw_count_from_a_buffer",
        draw_indirect_count_reads_the_draw_count_from_a_buffer,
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
    (
        "binding_array_indexes_storage_buffers_non_uniformly",
        binding_array_indexes_storage_buffers_non_uniformly,
    ),
    (
        "binding_array_samples_textures_non_uniformly",
        binding_array_samples_textures_non_uniformly,
    ),
    (
        "update_bind_group_changes_the_next_submit",
        update_bind_group_changes_the_next_submit,
    ),
    (
        "subtract_blend_takes_the_source_from_the_target",
        subtract_blend_takes_the_source_from_the_target,
    ),
    (
        "multiply_blend_scales_the_target_by_the_source",
        multiply_blend_scales_the_target_by_the_source,
    ),
    (
        "constant_blend_weighs_the_source_by_the_blend_constant",
        constant_blend_weighs_the_source_by_the_blend_constant,
    ),
    (
        "copy_texture_to_texture_copies_a_region_into_an_array_layer",
        copy_texture_to_texture_copies_a_region_into_an_array_layer,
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
        count: None,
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

/// Many host writes between submits that are never waited on, several megabytes in all, plus one
/// write of several megabytes: each submit's copy sees the bytes written before it.
/// Host writes land in order: a range written twice before a submit holds the second bytes,
/// and a write after a submit that copies from the buffer does not reach that copy.
pub fn rewrites_land_in_order_with_earlier_submits(device: &mut Device) {
    let usage = BufferUsage::COPY_SRC | BufferUsage::COPY_DST;
    let (a, b, c) = (
        buffer(device, 256, usage),
        buffer(device, 256, usage),
        buffer(device, 256, usage),
    );
    let copy = |device: &mut Device, dst| {
        let mut list = CommandList::new();
        list.push(Command::CopyBufferToBuffer {
            src: a,
            src_offset: 0,
            dst,
            dst_offset: 0,
            size: 256,
        });
        device.submit(&list).unwrap();
    };
    device.write_buffer(a, 0, &[1; 256]).unwrap();
    device.write_buffer(a, 64, &[2; 128]).unwrap();
    copy(device, b);
    device.write_buffer(a, 0, &[3; 256]).unwrap();
    copy(device, c);
    let mut first = vec![1u8; 256];
    first[64..192].fill(2);
    assert_eq!(device.read_buffer(b, 0, 256).unwrap(), first);
    assert_eq!(device.read_buffer(c, 0, 256).unwrap(), vec![3u8; 256]);
}

pub fn host_writes_land_intact_while_earlier_submits_run(device: &mut Device) {
    const PIECES: [u64; 4] = [4, 1020, 65_548, 200_000];
    const FRAMES: u64 = 20;
    let frame_bytes: u64 = PIECES.iter().sum();
    let total = frame_bytes * FRAMES;
    let usage = BufferUsage::COPY_SRC | BufferUsage::COPY_DST;
    let src = buffer(device, total, usage);
    let dst = buffer(device, total, usage);
    let pattern = |seed: u64, len: u64| -> Vec<u8> {
        (0..len)
            .map(|i| (i ^ seed.wrapping_mul(0x9e37)) as u8)
            .collect()
    };

    let mut expected = Vec::new();
    for frame in 0..FRAMES {
        let base = frame * frame_bytes;
        let mut offset = base;
        for (k, len) in PIECES.into_iter().enumerate() {
            let data = pattern(frame * 4 + k as u64, len);
            device.write_buffer(src, offset, &data).unwrap();
            expected.extend(data);
            offset += len;
        }
        let mut list = CommandList::new();
        list.push(Command::CopyBufferToBuffer {
            src,
            src_offset: base,
            dst,
            dst_offset: base,
            size: frame_bytes,
        });
        device.submit(&list).unwrap();
    }
    assert!(device.read_buffer(dst, 0, total).unwrap() == expected);

    let big = 6 << 20;
    let data = pattern(99, big);
    let large = buffer(device, big, usage);
    device.write_buffer(large, 0, &data).unwrap();
    assert!(device.read_buffer(large, 0, big).unwrap() == data);
}

/// An asynchronous readback delivers the bytes a submitted copy wrote, once, after polling.
pub fn async_readback_after_submitted_work(device: &mut Device) {
    let usage = BufferUsage::COPY_SRC | BufferUsage::COPY_DST;
    let a = buffer(device, 32, usage);
    let b = buffer(device, 32, usage);
    device.write_buffer(a, 0, &bytes(&[7, 8, 9, 10])).unwrap();
    let mut list = CommandList::new();
    list.push(Command::CopyBufferToBuffer {
        src: a,
        src_offset: 0,
        dst: b,
        dst_offset: 16,
        size: 16,
    });
    device.submit(&list).unwrap();
    let read = device.read_buffer_async(b, 16, 16).unwrap();
    let start = std::time::Instant::now();
    let got = loop {
        device.poll();
        if let Some(r) = read.take() {
            break r.unwrap();
        }
        assert!(
            start.elapsed().as_secs() < 10,
            "the readback never finished"
        );
        std::thread::yield_now();
    };
    assert_eq!(words(&got), [7, 8, 9, 10]);
    assert!(read.take().is_none());
}

/// On a GPU, starting an asynchronous readback neither waits for the GPU nor delivers the bytes:
/// a later poll does. A read still in flight when the device goes away is released with it.
pub fn async_readback_does_not_wait_for_the_gpu(device: &mut Device) {
    let usage = BufferUsage::COPY_SRC | BufferUsage::COPY_DST;
    let a = buffer(device, 16, usage);
    device.write_buffer(a, 0, &bytes(&[1, 2, 3, 4])).unwrap();
    let mut list = CommandList::new();
    list.push(Command::ClearBuffer {
        buffer: a,
        offset: 8,
        size: 8,
    });
    device.submit(&list).unwrap();
    let read = device.read_buffer_async(a, 0, 16).unwrap();
    assert!(read.take().is_none(), "delivered before any poll");
    device.wait_idle().unwrap();
    device.poll();
    assert_eq!(words(&read.take().unwrap().unwrap()), [1, 2, 0, 0]);
    let _in_flight = device.read_buffer_async(a, 0, 16).unwrap();
}

/// A compute shader writes a 3D storage texture, one slice per dispatch layer; a second compute
/// pass reads every slice of it as a 3D texture, and a slice copies out as written. A froxel volume
/// needs this: three dimensions of storage, not a stack of 2D images, which a second compute pass
/// cannot sample on every driver.
pub fn compute_writes_3d_storage_texture(device: &mut Device) {
    const SIDE: u32 = 4;
    let volume = device
        .create_texture(&TextureDesc::d3(
            TextureFormat::Rgba8Unorm,
            SIDE,
            SIDE,
            SIDE,
            TextureUsage::STORAGE | TextureUsage::SAMPLED | TextureUsage::COPY_SRC,
        ))
        .unwrap();
    let view = device
        .create_texture_view(&TextureViewDesc {
            texture: volume,
            dimension: ViewDimension::D3,
            range: TextureRange::ALL,
        })
        .unwrap();
    let entries = [BindGroupLayoutEntry {
        binding: 0,
        visibility: ShaderStages::COMPUTE,
        kind: BindingKind::StorageTexture {
            format: TextureFormat::Rgba8Unorm,
            access: StorageAccess::WriteOnly,
            dimension: ViewDimension::D3,
        },
        count: None,
    }];
    let bgl = device.create_bind_group_layout(&entries).unwrap();
    let layout = device.create_pipeline_layout(&[bgl]).unwrap();
    let group = device
        .create_bind_group(&BindGroupDesc {
            layout: bgl,
            entries: vec![BindGroupEntry {
                binding: 0,
                resource: BindingResource::TextureView(view),
            }],
        })
        .unwrap();
    let shader = device
        .create_shader(
            "@group(0) @binding(0) var volume: texture_storage_3d<rgba8unorm, write>;
             @compute @workgroup_size(1) fn main(@builtin(global_invocation_id) id: vec3u) {
                 let red = f32(id.z) / 4.0;
                 textureStore(volume, vec3i(id), vec4f(red, 0.0, 0.0, 1.0));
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
    list.push(Command::Barrier {
        buffers: vec![],
        textures: vec![TextureBarrier {
            texture: volume,
            range: TextureRange::ALL,
            before: ResourceState::Undefined,
            after: ResourceState::ShaderReadWrite(ShaderStages::COMPUTE),
        }],
    })
    .push(Command::BeginComputePass(ComputePassDesc::default()))
    .push(Command::SetComputePipeline(pipeline))
    .push(Command::SetBindGroup {
        index: 0,
        group,
        dynamic_offsets: vec![],
    })
    .push(Command::Dispatch {
        x: SIDE,
        y: SIDE,
        z: SIDE,
    })
    .push(Command::EndComputePass);
    device.submit(&list).unwrap();
    // The pass after the one that wrote it reads the volume, which is the half a froxel pipeline
    // depends on: one texel of each slice, into a buffer.
    let read = ResourceState::ShaderRead(ShaderStages::COMPUTE);
    let read_entries = [
        BindGroupLayoutEntry {
            binding: 0,
            visibility: ShaderStages::COMPUTE,
            kind: BindingKind::SampledTexture {
                sample_type: SampleType::Float,
                dimension: ViewDimension::D3,
            },
            count: None,
        },
        storage(1, ShaderStages::COMPUTE, false),
    ];
    let read_bgl = device.create_bind_group_layout(&read_entries).unwrap();
    let read_layout = device.create_pipeline_layout(&[read_bgl]).unwrap();
    let slices = buffer(
        device,
        (SIDE * 4) as u64,
        BufferUsage::STORAGE | BufferUsage::COPY_SRC,
    );
    let read_group = device
        .create_bind_group(&BindGroupDesc {
            layout: read_bgl,
            entries: vec![
                BindGroupEntry {
                    binding: 0,
                    resource: BindingResource::TextureView(view),
                },
                BindGroupEntry {
                    binding: 1,
                    resource: BindingResource::whole(slices),
                },
            ],
        })
        .unwrap();
    let read_shader = device
        .create_shader(
            "@group(0) @binding(0) var volume: texture_3d<f32>;
             @group(0) @binding(1) var<storage, read_write> slices: array<u32>;
             @compute @workgroup_size(1) fn main(@builtin(global_invocation_id) id: vec3u) {
                 slices[id.z] = pack4x8unorm(textureLoad(volume, vec3u(3u, 3u, id.z), 0));
             }",
        )
        .unwrap();
    let read_pipeline = device
        .create_compute_pipeline(&ComputePipelineDesc {
            layout: read_layout,
            compute: ShaderEntry::new(read_shader, "main"),
        })
        .unwrap();
    let mut list = CommandList::new();
    list.push(Command::Barrier {
        buffers: vec![],
        textures: vec![TextureBarrier {
            texture: volume,
            range: TextureRange::ALL,
            before: ResourceState::ShaderReadWrite(ShaderStages::COMPUTE),
            after: read,
        }],
    })
    .push(Command::BeginComputePass(ComputePassDesc::default()))
    .push(Command::SetComputePipeline(read_pipeline))
    .push(Command::SetBindGroup {
        index: 0,
        group: read_group,
        dynamic_offsets: vec![],
    })
    .push(Command::Dispatch {
        x: 1,
        y: 1,
        z: SIDE,
    })
    .push(Command::EndComputePass)
    .push(Command::Barrier {
        buffers: vec![BufferBarrier {
            buffer: slices,
            before: ResourceState::ShaderReadWrite(ShaderStages::COMPUTE),
            after: ResourceState::CopySrc,
        }],
        textures: vec![],
    });
    device.submit(&list).unwrap();
    let reds: Vec<u32> = words(&device.read_buffer(slices, 0, (SIDE * 4) as u64).unwrap())
        .iter()
        .map(|texel| texel & 0xff)
        .collect();
    println!("red of each slice, read by the second pass: {reds:?}");
    for (z, &red) in reds.iter().enumerate() {
        let written = z as u32 * 255 / SIDE;
        assert!(
            red.abs_diff(written) <= 2,
            "slice {z} was written {written} red and the second pass read {red}"
        );
    }
    // The last slice: its red is 3/4 of full, so 191 or 192 depending on the rounding.
    // A copy out pads every row to the alignment the backend demands, so the buffer is a padded
    // row per line rather than a tight one.
    const ROW: u32 = 256;
    let out = buffer(
        device,
        (ROW * SIDE) as u64,
        BufferUsage::COPY_DST | BufferUsage::COPY_SRC,
    );
    let mut list = CommandList::new();
    list.push(Command::Barrier {
        buffers: vec![],
        textures: vec![TextureBarrier {
            texture: volume,
            range: TextureRange::ALL,
            before: read,
            after: ResourceState::CopySrc,
        }],
    })
    .push(Command::CopyTextureToBuffer {
        src: TextureRegion {
            texture: volume,
            mip: 0,
            origin: [0, 0, SIDE - 1],
            size: [SIDE, SIDE, 1],
        },
        dst: out,
        dst_offset: 0,
        bytes_per_row: ROW,
    });
    device.submit(&list).unwrap();
    let got = device.read_buffer(out, 0, (ROW * SIDE) as u64).unwrap();
    let red = got[0];
    println!("top slice red: {red}");
    assert!(
        (188..=195).contains(&red),
        "the top slice should hold 3/4 red, read {red}"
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

/// Frames whose GPU work takes far longer than recording it: after any frame, the asynchronous
/// reads of every frame at least `FRAMES_IN_FLIGHT` back have arrived, because `begin_frame`
/// waited for them. Without that wait the CPU runs ahead and the reads trail without bound.
pub fn the_cpu_runs_at_most_frames_in_flight_ahead_of_the_gpu(device: &mut Device) {
    let usage = BufferUsage::STORAGE | BufferUsage::COPY_SRC | BufferUsage::COPY_DST;
    let data = buffer(device, 8, usage);
    // The loop's length comes from the buffer, so the compiler cannot shorten it.
    device.write_buffer(data, 0, &bytes(&[1 << 20, 0])).unwrap();
    let (layout, group) =
        bind_buffers(device, &[storage(0, ShaderStages::COMPUTE, false)], &[data]);
    let shader = device
        .create_shader(
            "@group(0) @binding(0) var<storage, read_write> data: array<u32>;
             @compute @workgroup_size(1) fn main() {
                 var x = data[1];
                 for (var i = 0u; i < data[0]; i++) { x = x * 1664525u + 1013904223u; }
                 data[1] = x;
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
                buffer: data,
                before: ResourceState::ShaderReadWrite(ShaderStages::COMPUTE),
                after: ResourceState::CopySrc,
            }],
            textures: vec![],
        });

    let mut reads = Vec::new();
    let mut arrived = Vec::new();
    for frame in 0..12 {
        device.begin_frame().unwrap();
        device.submit(&list).unwrap();
        reads.push(device.read_buffer_async(data, 4, 4).unwrap());
        arrived.push(false);
        device.poll();
        for (read, arrived) in reads.iter().zip(&mut arrived) {
            if let Some(result) = read.take() {
                result.unwrap();
                *arrived = true;
            }
        }
        for (earlier, arrived) in arrived.iter().enumerate() {
            assert!(
                *arrived || frame - earlier < FRAMES_IN_FLIGHT,
                "after frame {frame}, frame {earlier} has not finished"
            );
        }
    }
    device.wait_idle().unwrap();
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

/// Clip space lands on the viewport's rectangle with y up, wherever in the target it is, a
/// triangle stops at the rectangle's edges, and a scissor keeps a draw off the texels outside
/// it: two triangles land in the two halves of one target, a third in the part of a smaller
/// viewport that a scissor leaves. The next render pass starts with both as the whole
/// attachment and, loading, keeps the texels it does not draw; a draw under an empty scissor
/// changes none. An empty viewport, and a rectangle that reaches outside the attachment, whose
/// size is that of the attached mip, are refused as invalid. The null backend runs no shader,
/// so there only what is accepted and refused is checked.
pub fn viewports_and_a_scissor_choose_the_texels_a_draw_reaches(device: &mut Device) {
    let (texture, view) = target(device, TextureFormat::Rgba8Unorm);
    // A triangle along the left and bottom edges of clip space and twice as wide: it covers a
    // viewport below the line from its top-left corner to the middle of its right edge, and
    // reaches past that edge. Its colour has the bits of the instance index: red, green and
    // blue from the lowest bit up.
    let shader = device
        .create_shader(
            "struct V { @builtin(position) p: vec4f, @location(0) @interpolate(flat) c: u32 }
             @vertex fn vs(@builtin(vertex_index) v: u32, @builtin(instance_index) c: u32) -> V {
                 var corners = array(vec2f(-1.0, 1.0), vec2f(-1.0, -1.0), vec2f(3.0, -1.0));
                 return V(vec4f(corners[v], 0.0, 1.0), c);
             }
             @fragment fn fs(v: V) -> @location(0) vec4f {
                 return vec4f(vec3f(vec3u(v.c, v.c >> 1u, v.c >> 2u) & vec3u(1u)), 1.0);
             }",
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
                format: TextureFormat::Rgba8Unorm,
                blend: BlendMode::Replace,
            }],
            primitive: PrimitiveState::default(),
            depth: None,
        })
        .unwrap();
    const RED: u32 = 1;
    const GREEN: u32 = 2;
    const YELLOW: u32 = 3;
    const BLUE: u32 = 4;
    const CYAN: u32 = 6;
    let draw = |color| Command::Draw {
        vertex_count: 3,
        instance_count: 1,
        first_vertex: 0,
        first_instance: color,
    };
    let pass = |view, load| {
        Command::BeginRenderPass(RenderPassDesc {
            color: vec![ColorAttachment {
                view,
                load,
                store: StoreOp::Store,
            }],
            ..Default::default()
        })
    };
    let viewport = |x, y, width, height| Command::SetViewport {
        x,
        y,
        width,
        height,
    };
    let scissor = |x, y, width, height| Command::SetScissor {
        x,
        y,
        width,
        height,
    };

    let mut list = CommandList::new();
    list.push(to_target(texture))
        .push(pass(view, LoadOp::Clear([0.0, 0.0, 1.0, 1.0])))
        .push(Command::SetRenderPipeline(pipeline))
        .push(viewport(SIZE / 2, 0, SIZE / 2, SIZE))
        .push(draw(GREEN))
        .push(viewport(0, 0, SIZE / 2, SIZE))
        .push(draw(RED))
        .push(viewport(2, 4, 4, 4))
        .push(scissor(3, 5, 4, 2))
        .push(draw(YELLOW))
        .push(Command::EndRenderPass);
    let first = copy_out(device, &mut list, texture, ResourceState::ColorTarget);
    list.push(Command::Barrier {
        buffers: vec![],
        textures: vec![TextureBarrier {
            texture,
            range: TextureRange::ALL,
            before: ResourceState::CopySrc,
            after: ResourceState::ColorTarget,
        }],
    })
    .push(pass(view, LoadOp::Load))
    .push(Command::SetRenderPipeline(pipeline))
    .push(draw(CYAN))
    .push(scissor(SIZE, 2, 0, 3))
    .push(draw(RED))
    .push(Command::EndRenderPass);
    let second = copy_out(device, &mut list, texture, ResourceState::ColorTarget);
    device.submit(&list).unwrap();

    if device.capabilities().backend != BackendKind::Null {
        let rgba = |color: u32| [color, color >> 1, color >> 2, 1].map(|bit| 255 * (bit & 1) as u8);
        for (x, y, color, what) in [
            (0, 6, RED, "the triangle in the left viewport"),
            (3, 1, BLUE, "above the triangle in the left viewport"),
            (7, 6, GREEN, "the triangle in the right viewport"),
            (7, 1, BLUE, "above the triangle in the right viewport"),
            (5, 7, GREEN, "past the left viewport's right edge"),
            (4, 6, YELLOW, "inside the third viewport and the scissor"),
            (6, 6, GREEN, "past the third viewport's right edge"),
            (2, 6, RED, "inside the third viewport, left of the scissor"),
            (4, 7, GREEN, "inside the third viewport, below the scissor"),
        ] {
            assert_eq!(pixel(device, first, x, y), rgba(color), "{what}");
        }
        assert_eq!(
            pixel(device, second, 7, 4),
            rgba(CYAN),
            "the next pass draws outside the last viewport and scissor"
        );
        assert_eq!(
            pixel(device, second, 7, 1),
            rgba(BLUE),
            "a pass that loads keeps the texels it does not draw"
        );
        assert_eq!(
            pixel(device, second, 0, 7),
            rgba(CYAN),
            "a draw under an empty scissor changes no texel"
        );
    }

    let mips = device
        .create_texture(&TextureDesc {
            mip_count: 2,
            ..TextureDesc::d2(
                TextureFormat::Rgba8Unorm,
                SIZE,
                SIZE,
                TextureUsage::RENDER_TARGET,
            )
        })
        .unwrap();
    let half = device
        .create_texture_view(&TextureViewDesc {
            texture: mips,
            dimension: ViewDimension::D2,
            range: TextureRange::mip(1),
        })
        .unwrap();
    // The result of a render pass over `view` that only sets `state`.
    let set = |device: &mut Device, texture, view, state| {
        let mut list = CommandList::new();
        list.push(to_target(texture))
            .push(pass(view, LoadOp::Clear([0.0; 4])))
            .push(state)
            .push(Command::EndRenderPass);
        device.submit(&list)
    };
    assert_eq!(
        set(device, mips, half, viewport(0, 0, SIZE / 2, SIZE / 2)),
        Ok(()),
        "a viewport over the whole of mip 1"
    );
    let (whole, mip_1) = ((texture, view), (mips, half));
    for ((texture, view), state, what) in [
        (whole, viewport(4, 0, 5, 8), "viewport past the right edge"),
        (whole, scissor(0, 4, 8, 5), "scissor past the bottom edge"),
        (whole, viewport(0, 0, 0, 8), "empty viewport"),
        (whole, scissor(9, 0, 0, 8), "empty scissor past the edge"),
        (whole, scissor(u32::MAX, 0, 2, 2), "overflowing far edge"),
        (mip_1, viewport(0, 0, 8, 8), "viewport the size of mip 0"),
        (mip_1, scissor(0, 0, 5, 4), "scissor wider than mip 1"),
    ] {
        let refused = set(device, texture, view, state);
        assert!(
            matches!(refused, Err(RhiError::Validation(_))),
            "{what}: {refused:?}"
        );
    }
}

/// Multi-draw indirect with vertices pulled from a storage buffer by `vertex_index`; a draw with
/// zero vertices (a culled slot) draws nothing.
pub fn draw_indirect_pulls_vertices_from_storage(device: &mut Device) {
    let [drawn, culled] = draw_halves(device, &[3, 1, 0, 0, 0, 1, 3, 0], |args| {
        Command::DrawIndirect {
            buffer: args,
            offset: 0,
            count: 2,
        }
    });
    assert_eq!(drawn, [0, 255, 0, 255], "drawn by the first argument block");
    assert_eq!(
        culled,
        [0, 0, 0, 255],
        "the zero-vertex block draws nothing"
    );
}

/// `DrawIndirect` and `DrawIndexedIndirect` with `count: 2` draw both argument blocks, whether
/// the device runs them as one command or the backend issues one draw per block.
pub fn multi_draw_indirect_draws_every_argument_block(device: &mut Device) {
    let green = [[0, 255, 0, 255]; 2];
    let drawn = draw_halves(device, &[3, 1, 0, 0, 3, 1, 3, 0], |args| {
        Command::DrawIndirect {
            buffer: args,
            offset: 0,
            count: 2,
        }
    });
    assert_eq!(drawn, green, "both blocks of a draw");
    let drawn = draw_halves(device, &[3, 1, 0, 0, 0, 3, 1, 3, 0, 0], |args| {
        Command::DrawIndexedIndirect {
            buffer: args,
            offset: 0,
            count: 2,
        }
    });
    assert_eq!(drawn, green, "both blocks of an indexed draw");
}

/// `DrawIndirectCount` draws as many argument blocks as the count word in a buffer says, up to
/// `max_count`: of two blocks that both draw, a count of 1 draws only the first. Without
/// `draw_indirect_count` the command is refused as invalid and reaches no backend.
pub fn draw_indirect_count_reads_the_draw_count_from_a_buffer(device: &mut Device) {
    // Two draw blocks, then the count word at byte 32.
    let words = [3, 1, 0, 0, 3, 1, 3, 0, 1];
    let draw = |args| Command::DrawIndirectCount {
        buffer: args,
        offset: 0,
        count_buffer: args,
        count_offset: 32,
        max_count: 2,
    };
    if !device.capabilities().draw_indirect_count {
        let refused = try_draw_halves(device, &words, draw);
        assert!(
            matches!(refused, Err(RhiError::Validation(_))),
            "{refused:?}"
        );
        return;
    }
    let [drawn, skipped] = draw_halves(device, &words, draw);
    assert_eq!(
        drawn,
        [0, 255, 0, 255],
        "the first block is within the count"
    );
    assert_eq!(
        skipped,
        [0, 0, 0, 255],
        "the second block is past the count"
    );
}

/// Draws green with `draw` over indirect arguments `args`, pulling vertices 0..3 (the top-right
/// half) and 3..6 (the bottom-left half) from a storage buffer; returns a pixel of each half.
/// Indices 0..6 are bound for an indexed `draw`.
fn draw_halves(
    device: &mut Device,
    args_words: &[u32],
    draw: impl Fn(BufferHandle) -> Command,
) -> [[u8; 4]; 2] {
    try_draw_halves(device, args_words, draw).unwrap()
}

/// As `draw_halves`; the error is the submit's.
fn try_draw_halves(
    device: &mut Device,
    args_words: &[u32],
    draw: impl Fn(BufferHandle) -> Command,
) -> Result<[[u8; 4]; 2]> {
    let (texture, view) = target(device, TextureFormat::Rgba8Unorm);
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
    let args_size = 4 * args_words.len() as u64;
    let args = buffer(
        device,
        args_size,
        BufferUsage::INDIRECT | BufferUsage::COPY_DST,
    );
    device.write_buffer(args, 0, &bytes(args_words)).unwrap();
    let indices = buffer(device, 24, BufferUsage::INDEX | BufferUsage::COPY_DST);
    device
        .write_buffer(indices, 0, &bytes(&[0, 1, 2, 3, 4, 5]))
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
        .push(Command::SetIndexBuffer {
            buffer: indices,
            offset: 0,
            format: IndexFormat::U32,
        })
        .push(draw(args))
        .push(Command::EndRenderPass);
    let out = copy_out(device, &mut list, texture, ResourceState::ColorTarget);
    device.submit(&list)?;
    Ok([
        pixel(device, out, SIZE - 2, 1),
        pixel(device, out, 1, SIZE - 2),
    ])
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
            count: None,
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
    list.push(Command::BeginComputePass(ComputePassDesc::default()))
        .push(Command::SetComputePipeline(pipeline))
        .push(Command::SetBindGroup {
            index: 0,
            group,
            dynamic_offsets: vec![],
        })
        // One workgroup of `SIZE x SIZE` threads covers every texel, one thread each. A second
        // workgroup along x would carry ids past the texture's width: its loads are out of range,
        // and its writes land on the entries of the rows after its own, over what the first wrote.
        .push(Command::Dispatch { x: 1, y: 1, z: 1 })
        .push(Command::EndComputePass);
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
            count: None,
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

fn bindless_unsupported(device: &Device, check: &str) -> bool {
    let missing = !device.capabilities().bindless;
    if missing {
        println!("skipping {check}: no bindless capability");
    }
    missing
}

fn array_entry(binding: u32, kind: BindingKind, count: u32) -> BindGroupLayoutEntry {
    BindGroupLayoutEntry {
        binding,
        visibility: ShaderStages::COMPUTE,
        kind,
        count: std::num::NonZeroU32::new(count),
    }
}

/// A compute pipeline over one bind group layout, and that layout.
fn compute_over(
    device: &mut Device,
    entries: &[BindGroupLayoutEntry],
    wgsl: &str,
) -> (ComputePipelineHandle, BindGroupLayoutHandle) {
    let bgl = device.create_bind_group_layout(entries).unwrap();
    let layout = device.create_pipeline_layout(&[bgl]).unwrap();
    let shader = device.create_shader(wgsl).unwrap();
    let pipeline = device
        .create_compute_pipeline(&ComputePipelineDesc {
            layout,
            compute: ShaderEntry::new(shader, "main"),
        })
        .unwrap();
    (pipeline, bgl)
}

/// Runs one workgroup of `pipeline` and returns the first `n` words of `out`.
fn run_into(
    device: &mut Device,
    pipeline: ComputePipelineHandle,
    group: BindGroupHandle,
    out: BufferHandle,
    n: u64,
) -> Vec<u32> {
    let mut list = CommandList::new();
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
    words(&device.read_buffer(out, 0, n * 4).unwrap())
}

/// A storage buffer holding `words`.
fn filled(device: &mut Device, data: &[u32]) -> BufferHandle {
    let b = buffer(
        device,
        data.len() as u64 * 4,
        BufferUsage::STORAGE | BufferUsage::COPY_DST,
    );
    device.write_buffer(b, 0, &bytes(data)).unwrap();
    b
}

const BUFFER_INDICES: [u32; 16] = [3, 0, 2, 1, 1, 1, 0, 3, 2, 3, 3, 0, 0, 2, 1, 2];

/// Four buffers in slots 0..4 of an 8-slot storage buffer array (buffer `s` holds
/// `100 * s + 0..4`), read by invocation `i` at slot `idx[i]`, element `i % 4`.
struct BufferArrayRig {
    pipeline: ComputePipelineHandle,
    group: BindGroupHandle,
    indices: BufferHandle,
    out: BufferHandle,
}

impl BufferArrayRig {
    fn new(device: &mut Device) -> Self {
        let read_only = BindingKind::StorageBuffer {
            read_only: true,
            dynamic_offset: false,
        };
        let entries = [
            array_entry(0, read_only, 8),
            storage(1, ShaderStages::COMPUTE, true),
            storage(2, ShaderStages::COMPUTE, false),
        ];
        let (pipeline, bgl) = compute_over(
            device,
            &entries,
            "enable wgpu_binding_array;
             struct Data { v: array<u32, 4> }
             @group(0) @binding(0) var<storage, read> data: binding_array<Data, 8>;
             @group(0) @binding(1) var<storage, read> idx: array<u32, 16>;
             @group(0) @binding(2) var<storage, read_write> out: array<u32, 16>;
             @compute @workgroup_size(16) fn main(@builtin(local_invocation_index) i: u32) {
                 out[i] = data[idx[i]].v[i % 4u];
             }",
        );
        let sources: Vec<_> = (0..4)
            .map(|s| {
                BufferBinding::whole(filled(
                    device,
                    &[100 * s, 100 * s + 1, 100 * s + 2, 100 * s + 3],
                ))
            })
            .collect();
        let indices = filled(device, &BUFFER_INDICES);
        let out = buffer(device, 64, BufferUsage::STORAGE | BufferUsage::COPY_SRC);
        let group = device
            .create_bind_group(&BindGroupDesc {
                layout: bgl,
                entries: vec![
                    BindGroupEntry {
                        binding: 0,
                        resource: BindingResource::BufferArray(sources),
                    },
                    BindGroupEntry {
                        binding: 1,
                        resource: BindingResource::whole(indices),
                    },
                    BindGroupEntry {
                        binding: 2,
                        resource: BindingResource::whole(out),
                    },
                ],
            })
            .unwrap();
        BufferArrayRig {
            pipeline,
            group,
            indices,
            out,
        }
    }

    fn run(&self, device: &mut Device) -> Vec<u32> {
        run_into(device, self.pipeline, self.group, self.out, 16)
    }
}

/// A storage buffer binding array, partially bound, indexed with per-invocation slots read
/// from a buffer.
pub fn binding_array_indexes_storage_buffers_non_uniformly(device: &mut Device) {
    if bindless_unsupported(
        device,
        "binding_array_indexes_storage_buffers_non_uniformly",
    ) {
        return;
    }
    let rig = BufferArrayRig::new(device);
    let expected: Vec<u32> = (0..16)
        .map(|i| 100 * BUFFER_INDICES[i as usize] + i % 4)
        .collect();
    assert_eq!(rig.run(device), expected);
}

/// `update_bind_group` between two submits replaces a bound slot and fills an unbound one;
/// the second submit reads the new buffers.
pub fn update_bind_group_changes_the_next_submit(device: &mut Device) {
    if bindless_unsupported(device, "update_bind_group_changes_the_next_submit") {
        return;
    }
    let rig = BufferArrayRig::new(device);
    assert_eq!(rig.run(device)[..4], [300, 1, 202, 103]);

    let replaced = filled(device, &[900, 901, 902, 903]);
    let added = filled(device, &[500, 501, 502, 503]);
    device
        .update_bind_group(
            rig.group,
            &[
                BindGroupWrite {
                    binding: 0,
                    array_index: 1,
                    resource: BindingResource::whole(replaced),
                },
                BindGroupWrite {
                    binding: 0,
                    array_index: 5,
                    resource: BindingResource::BufferArray(vec![BufferBinding::whole(added)]),
                },
            ],
        )
        .unwrap();
    device.write_buffer(rig.indices, 0, &bytes(&[5])).unwrap();
    assert_eq!(rig.run(device)[..4], [500, 1, 202, 903]);
}

/// A sampled texture binding array and a sampler binding array, sampled with per-invocation
/// texture slots read from a buffer.
pub fn binding_array_samples_textures_non_uniformly(device: &mut Device) {
    if bindless_unsupported(device, "binding_array_samples_textures_non_uniformly") {
        return;
    }
    let colors = [[10u8, 20, 30, 255], [40, 50, 60, 255], [70, 80, 90, 255]];
    let mut views = Vec::new();
    let mut barriers = Vec::new();
    for color in colors {
        let texture = device
            .create_texture(&TextureDesc::d2(
                TextureFormat::Rgba8Unorm,
                1,
                1,
                TextureUsage::COPY_DST | TextureUsage::SAMPLED,
            ))
            .unwrap();
        let region = TextureRegion {
            texture,
            mip: 0,
            origin: [0; 3],
            size: [1, 1, 1],
        };
        device.write_texture(region, &color, 4).unwrap();
        views.push(
            device
                .create_texture_view(&TextureViewDesc::whole(texture))
                .unwrap(),
        );
        barriers.push(TextureBarrier {
            texture,
            range: TextureRange::ALL,
            before: ResourceState::CopyDst,
            after: ResourceState::ShaderRead(ShaderStages::COMPUTE),
        });
    }
    let sampler = device.create_sampler(&SamplerDesc::default()).unwrap();
    let texture = BindingKind::SampledTexture {
        sample_type: SampleType::Float,
        dimension: ViewDimension::D2,
    };
    let entries = [
        array_entry(0, texture, 4),
        array_entry(1, BindingKind::Sampler(SamplerKind::Filtering), 2),
        storage(2, ShaderStages::COMPUTE, true),
        storage(3, ShaderStages::COMPUTE, false),
    ];
    let (pipeline, bgl) = compute_over(
        device,
        &entries,
        "enable wgpu_binding_array;
         @group(0) @binding(0) var textures: binding_array<texture_2d<f32>, 4>;
         @group(0) @binding(1) var samplers: binding_array<sampler, 2>;
         @group(0) @binding(2) var<storage, read> idx: array<u32, 8>;
         @group(0) @binding(3) var<storage, read_write> out: array<u32, 8>;
         @compute @workgroup_size(8) fn main(@builtin(local_invocation_index) i: u32) {
             let texel = textureSampleLevel(textures[idx[i]], samplers[0], vec2f(0.5), 0.0);
             out[i] = pack4x8unorm(texel);
         }",
    );
    let indices = [2, 0, 1, 1, 0, 2, 2, 0];
    let idx = filled(device, &indices);
    let out = buffer(device, 32, BufferUsage::STORAGE | BufferUsage::COPY_SRC);
    let group = device
        .create_bind_group(&BindGroupDesc {
            layout: bgl,
            entries: vec![
                BindGroupEntry {
                    binding: 0,
                    resource: BindingResource::TextureViewArray(views),
                },
                BindGroupEntry {
                    binding: 1,
                    resource: BindingResource::SamplerArray(vec![sampler]),
                },
                BindGroupEntry {
                    binding: 2,
                    resource: BindingResource::whole(idx),
                },
                BindGroupEntry {
                    binding: 3,
                    resource: BindingResource::whole(out),
                },
            ],
        })
        .unwrap();
    device
        .submit(CommandList::new().push(Command::Barrier {
            buffers: vec![],
            textures: barriers,
        }))
        .unwrap();

    let expected: Vec<u32> = indices
        .iter()
        .map(|&s| u32::from_le_bytes(colors[s as usize]))
        .collect();
    assert_eq!(run_into(device, pipeline, group, out, 8), expected);
}

/// A pipeline drawing one triangle over the whole target in the constant colour `src`, blended
/// into an Rgba8 target with `blend`.
fn fill_pipeline(device: &mut Device, blend: BlendMode, src: [f32; 4]) -> RenderPipelineHandle {
    let [r, g, b, a] = src;
    let shader = device
        .create_shader(&format!(
            "@vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {{
                 return vec4f(f32(i & 1u) * 4.0 - 1.0, f32(i >> 1u) * 4.0 - 1.0, 0.0, 1.0);
             }}
             @fragment fn fs() -> @location(0) vec4f {{ return vec4f({r:?}, {g:?}, {b:?}, {a:?}); }}"
        ))
        .unwrap();
    let layout = device.create_pipeline_layout(&[]).unwrap();
    device
        .create_render_pipeline(&RenderPipelineDesc {
            layout,
            vertex: ShaderEntry::new(shader, "vs"),
            vertex_buffers: vec![],
            fragment: Some(ShaderEntry::new(shader, "fs")),
            color_targets: vec![ColorTarget {
                format: TextureFormat::Rgba8Unorm,
                blend,
            }],
            primitive: PrimitiveState::default(),
            depth: None,
        })
        .unwrap()
}

/// Appends a render pass that clears `view` to `DST` and draws `pipeline` over it, after setting
/// the blend constant when one is given.
fn fill_pass(
    list: &mut CommandList,
    view: TextureViewHandle,
    pipeline: RenderPipelineHandle,
    constant: Option<[f32; 4]>,
) {
    list.push(Command::BeginRenderPass(RenderPassDesc {
        color: vec![ColorAttachment {
            view,
            load: LoadOp::Clear(DST),
            store: StoreOp::Store,
        }],
        ..Default::default()
    }));
    if let Some(c) = constant {
        list.push(Command::SetBlendConstant(c));
    }
    list.push(Command::SetRenderPipeline(pipeline))
        .push(Command::Draw {
            vertex_count: 3,
            instance_count: 1,
            first_vertex: 0,
            first_instance: 0,
        })
        .push(Command::EndRenderPass);
}

/// The target colour every blend check starts from; exact in 8 bits (204, 153, 102, 255).
const DST: [f64; 4] = [0.8, 0.6, 0.4, 1.0];
/// The colour every blend check draws.
const SRC: [f32; 4] = [0.2, 0.4, 0.4, 0.5];

/// The pixel `SRC` drawn with `blend` leaves on a target cleared to `DST`.
fn blended(device: &mut Device, blend: BlendMode) -> [u8; 4] {
    let (texture, view) = target(device, TextureFormat::Rgba8Unorm);
    let pipeline = fill_pipeline(device, blend, SRC);
    let mut list = CommandList::new();
    list.push(to_target(texture));
    fill_pass(&mut list, view, pipeline, None);
    let out = copy_out(device, &mut list, texture, ResourceState::ColorTarget);
    device.submit(&list).unwrap();
    pixel(device, out, SIZE / 2, SIZE / 2)
}

/// Each channel of `got` is within one level of `want`.
fn assert_near(got: [u8; 4], want: [u8; 4], what: &str) {
    assert!(
        got.iter().zip(want).all(|(g, w)| g.abs_diff(w) <= 1),
        "{what}: got {got:?}, want {want:?}"
    );
}

/// Subtract blending leaves the target minus the source, in colour and alpha.
pub fn subtract_blend_takes_the_source_from_the_target(device: &mut Device) {
    // (0.8, 0.6, 0.4, 1.0) - (0.2, 0.4, 0.4, 0.5)
    assert_near(
        blended(device, BlendMode::Subtract),
        [153, 51, 0, 128],
        "subtract",
    );
}

/// Multiply blending leaves the target times the source, in colour and alpha.
pub fn multiply_blend_scales_the_target_by_the_source(device: &mut Device) {
    // (0.8, 0.6, 0.4, 1.0) * (0.2, 0.4, 0.4, 0.5)
    assert_near(
        blended(device, BlendMode::Multiply),
        [41, 61, 41, 128],
        "multiply",
    );
}

/// Constant blending weighs the source by the pass's blend constant and the target by one minus
/// the source colour; alpha blends as premultiplied over. The constant starts at zero in every
/// render pass, including one that follows a pass which set it.
pub fn constant_blend_weighs_the_source_by_the_blend_constant(device: &mut Device) {
    let (set, set_view) = target(device, TextureFormat::Rgba8Unorm);
    let (unset, unset_view) = target(device, TextureFormat::Rgba8Unorm);
    let pipeline = fill_pipeline(device, BlendMode::Constant, SRC);
    let mut list = CommandList::new();
    list.push(to_target(set)).push(to_target(unset));
    fill_pass(&mut list, set_view, pipeline, Some([1.0, 0.5, 0.0, 0.0]));
    fill_pass(&mut list, unset_view, pipeline, None);
    let set_out = copy_out(device, &mut list, set, ResourceState::ColorTarget);
    let unset_out = copy_out(device, &mut list, unset, ResourceState::ColorTarget);
    device.submit(&list).unwrap();

    // (1.0, 0.5, 0.0) * (0.2, 0.4, 0.4) + (0.8, 0.6, 0.6) * (0.8, 0.6, 0.4); 0.5 + 0.5 * 1.0
    assert_near(
        pixel(device, set_out, SIZE / 2, SIZE / 2),
        [214, 143, 61, 255],
        "with the constant set",
    );
    // (0.8, 0.6, 0.6) * (0.8, 0.6, 0.4)
    assert_near(
        pixel(device, unset_out, SIZE / 2, SIZE / 2),
        [163, 92, 61, 255],
        "in a later pass without it",
    );
}

/// A texture region copied into a layer of an array texture lands at the destination origin;
/// texels outside it keep their bytes.
pub fn copy_texture_to_texture_copies_a_region_into_an_array_layer(device: &mut Device) {
    const W: u32 = 4;
    let usage = TextureUsage::COPY_SRC | TextureUsage::COPY_DST;
    let src = device
        .create_texture(&TextureDesc::d2(TextureFormat::Rgba8Unorm, W, W, usage))
        .unwrap();
    let dst = device
        .create_texture(&TextureDesc {
            depth_or_layers: 2,
            ..TextureDesc::d2(TextureFormat::Rgba8Unorm, W, W, usage)
        })
        .unwrap();
    let region = |texture, origin, size| TextureRegion {
        texture,
        mip: 0,
        origin,
        size,
    };
    let texels: Vec<u8> = (0..W * W)
        .flat_map(|i| [i as u8, 100 + i as u8, 200, 255])
        .collect();
    device
        .write_texture(region(src, [0; 3], [W, W, 1]), &texels, W * 4)
        .unwrap();
    device
        .write_texture(
            region(dst, [0; 3], [W, W, 2]),
            &[9; (W * W * 8) as usize],
            W * 4,
        )
        .unwrap();
    let out = buffer(
        device,
        (ROW * W) as u64,
        BufferUsage::COPY_DST | BufferUsage::COPY_SRC,
    );
    let to_copy_src = |texture| TextureBarrier {
        texture,
        range: TextureRange::ALL,
        before: ResourceState::CopyDst,
        after: ResourceState::CopySrc,
    };
    let mut list = CommandList::new();
    list.push(Command::Barrier {
        buffers: vec![],
        textures: vec![to_copy_src(src)],
    })
    .push(Command::CopyTextureToTexture {
        src: region(src, [1, 2, 0], [2, 2, 1]),
        dst: region(dst, [0, 1, 1], [2, 2, 1]),
    })
    .push(Command::Barrier {
        buffers: vec![],
        textures: vec![to_copy_src(dst)],
    })
    .push(Command::CopyTextureToBuffer {
        src: region(dst, [0, 0, 1], [W, W, 1]),
        dst: out,
        dst_offset: 0,
        bytes_per_row: ROW,
    });
    device.submit(&list).unwrap();

    // Source texel (x, y) is index 4y + x.
    assert_eq!(pixel(device, out, 0, 1), [9, 109, 200, 255], "from (1, 2)");
    assert_eq!(pixel(device, out, 1, 2), [14, 114, 200, 255], "from (2, 3)");
    assert_eq!(pixel(device, out, 2, 1), [9; 4], "right of the region");
    assert_eq!(pixel(device, out, 0, 0), [9; 4], "above the region");
}

/// A six-layer texture is a cubemap: a cube view can be created over it, each face can be written
/// on its own, and a face reads back through a 2D view of its layer. Sampling through the cube
/// view is `cube_view_is_sampled_by_direction`.
pub fn cube_texture_honours_a_cube_view(device: &mut Device) {
    const FACE: u32 = 4;
    let faces = 6u32;
    let texture = device
        .create_texture(&TextureDesc {
            format: TextureFormat::Rgba8Unorm,
            dimension: TextureDimension::D2,
            width: FACE,
            height: FACE,
            depth_or_layers: faces,
            mip_count: 1,
            usage: TextureUsage::SAMPLED | TextureUsage::COPY_DST | TextureUsage::COPY_SRC,
        })
        .unwrap();
    let cube = device
        .create_texture_view(&TextureViewDesc {
            texture,
            dimension: ViewDimension::Cube,
            range: TextureRange::ALL,
        })
        .expect("a six-layer texture is a cubemap");

    // Each face gets its own colour, written on its own layer.
    let row = FACE * 4;
    for face in 0..faces {
        let colour = [face as u8 * 40, 255 - face as u8 * 30, face as u8 * 10, 255];
        let texels: Vec<u8> = colour
            .iter()
            .copied()
            .cycle()
            .take((row * FACE) as usize)
            .collect();
        device
            .write_texture(
                TextureRegion {
                    texture,
                    mip: 0,
                    origin: [0, 0, face],
                    size: [FACE, FACE, 1],
                },
                &texels,
                row,
            )
            .unwrap();
    }

    // Read face 3 back through a plain 2D view of that one layer.
    let one_face = device
        .create_texture_view(&TextureViewDesc {
            texture,
            dimension: ViewDimension::D2,
            range: TextureRange {
                base_mip: 0,
                mip_count: 1,
                base_layer: 3,
                layer_count: 1,
            },
        })
        .unwrap();
    let sampled = buffer(
        device,
        (FACE * FACE * 4) as u64,
        BufferUsage::STORAGE | BufferUsage::COPY_SRC,
    );
    let (pipeline, group) = texel_reader(device, one_face, sampled, FACE);
    let read = ResourceState::ShaderRead(ShaderStages::COMPUTE);
    let mut list = CommandList::new();
    list.push(Command::Barrier {
        buffers: vec![],
        textures: vec![TextureBarrier {
            texture,
            range: TextureRange::ALL,
            before: ResourceState::CopyDst,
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
    device.submit(&list).unwrap();

    let expected = u32::from_le_bytes([3 * 40, 255 - 3 * 30, 3 * 10, 255]);
    let texels = words(
        &device
            .read_buffer(sampled, 0, (FACE * FACE * 4) as u64)
            .unwrap(),
    );
    assert!(
        texels.iter().all(|&t| t == expected),
        "face 3: {texels:x?} against {expected:x}"
    );
    // The cube view was created, which is all this check asks of it: nothing here binds it.
    let _ = cube;
}

/// A compute shader samples a cube view by direction: the +X face is the one a ray along +X reads,
/// which is what an environment lookup in a reflection is.
pub fn cube_view_is_sampled_by_direction(device: &mut Device) {
    const FACE: u32 = 2;
    let texture = device
        .create_texture(&TextureDesc {
            format: TextureFormat::Rgba8Unorm,
            dimension: TextureDimension::D2,
            width: FACE,
            height: FACE,
            depth_or_layers: 6,
            mip_count: 1,
            usage: TextureUsage::SAMPLED | TextureUsage::COPY_DST,
        })
        .unwrap();
    // +X red, -X green, +Y blue, -Y yellow, +Z magenta, -Z cyan.
    let colours = [
        [255u8, 0, 0, 255],
        [0, 255, 0, 255],
        [0, 0, 255, 255],
        [255, 255, 0, 255],
        [255, 0, 255, 255],
        [0, 255, 255, 255],
    ];
    let row = FACE * 4;
    for (face, colour) in colours.iter().enumerate() {
        let texels: Vec<u8> = colour
            .iter()
            .copied()
            .cycle()
            .take((row * FACE) as usize)
            .collect();
        device
            .write_texture(
                TextureRegion {
                    texture,
                    mip: 0,
                    origin: [0, 0, face as u32],
                    size: [FACE, FACE, 1],
                },
                &texels,
                row,
            )
            .unwrap();
    }
    let cube = device
        .create_texture_view(&TextureViewDesc {
            texture,
            dimension: ViewDimension::Cube,
            range: TextureRange::ALL,
        })
        .unwrap();

    let entries = [
        BindGroupLayoutEntry {
            binding: 0,
            visibility: ShaderStages::COMPUTE,
            kind: BindingKind::SampledTexture {
                sample_type: SampleType::Float,
                dimension: ViewDimension::Cube,
            },
            count: None,
        },
        BindGroupLayoutEntry {
            binding: 1,
            visibility: ShaderStages::COMPUTE,
            kind: BindingKind::Sampler(SamplerKind::Filtering),
            count: None,
        },
        storage(2, ShaderStages::COMPUTE, false),
    ];
    let bgl = device.create_bind_group_layout(&entries).unwrap();
    let layout = device.create_pipeline_layout(&[bgl]).unwrap();
    let out = buffer(device, 64, BufferUsage::STORAGE | BufferUsage::COPY_SRC);
    let sampler = device.create_sampler(&SamplerDesc::default()).unwrap();
    let group = device
        .create_bind_group(&BindGroupDesc {
            layout: bgl,
            entries: vec![
                BindGroupEntry {
                    binding: 0,
                    resource: BindingResource::TextureView(cube),
                },
                BindGroupEntry {
                    binding: 1,
                    resource: BindingResource::Sampler(sampler),
                },
                BindGroupEntry {
                    binding: 2,
                    resource: BindingResource::whole(out),
                },
            ],
        })
        .unwrap();
    let shader = device
        .create_shader(
            "@group(0) @binding(0) var env: texture_cube<f32>;
             @group(0) @binding(1) var env_sampler: sampler;
             @group(0) @binding(2) var<storage, read_write> out: array<u32>;
             const DIRS = array<vec3f, 6>(
                 vec3f(1.0, 0.0, 0.0), vec3f(-1.0, 0.0, 0.0),
                 vec3f(0.0, 1.0, 0.0), vec3f(0.0, -1.0, 0.0),
                 vec3f(0.0, 0.0, 1.0), vec3f(0.0, 0.0, -1.0),
             );
             @compute @workgroup_size(1) fn main(@builtin(global_invocation_id) id: vec3u) {
                 if id.x < 6u {
                     // Sampling a cube is a lookup by direction: +X reads the +X face, and so on.
                     out[id.x] = pack4x8unorm(
                         textureSampleLevel(env, env_sampler, DIRS[id.x], 0.0)
                     );
                 }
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
    list.push(Command::Barrier {
        buffers: vec![],
        textures: vec![TextureBarrier {
            texture,
            range: TextureRange::ALL,
            before: ResourceState::CopyDst,
            after: ResourceState::ShaderRead(ShaderStages::COMPUTE),
        }],
    });
    list.push(Command::BeginComputePass(ComputePassDesc::default()))
        .push(Command::SetComputePipeline(pipeline))
        .push(Command::SetBindGroup {
            index: 0,
            group,
            dynamic_offsets: vec![],
        })
        // One invocation per face.
        .push(Command::Dispatch { x: 6, y: 1, z: 1 })
        .push(Command::EndComputePass);
    list.push(Command::Barrier {
        buffers: vec![BufferBarrier {
            buffer: out,
            before: ResourceState::ShaderReadWrite(ShaderStages::COMPUTE),
            after: ResourceState::CopySrc,
        }],
        textures: vec![],
    });
    device.submit(&list).unwrap();

    let got = words(&device.read_buffer(out, 0, 24).unwrap());
    for (i, colour) in colours.iter().enumerate() {
        let expected = u32::from_le_bytes(*colour);
        assert_eq!(got[i], expected, "direction {i}: {got:x?}");
    }
}
