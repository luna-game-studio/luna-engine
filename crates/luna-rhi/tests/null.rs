use luna_rhi::*;

#[test]
fn buffer_bytes_round_trip_through_write_copy_and_read() {
    conformance::buffer_round_trip(&mut Device::null());
}

#[test]
fn the_cpu_runs_at_most_frames_in_flight_ahead_of_the_gpu() {
    conformance::the_cpu_runs_at_most_frames_in_flight_ahead_of_the_gpu(&mut Device::null());
}

#[test]
fn host_writes_land_intact_while_earlier_submits_run() {
    conformance::host_writes_land_intact_while_earlier_submits_run(&mut Device::null());
}

fn buffer(device: &mut Device, usage: BufferUsage) -> BufferHandle {
    device
        .create_buffer(&BufferDesc { size: 64, usage })
        .unwrap()
}

#[test]
fn destroyed_handle_is_rejected_and_never_aliases_a_new_object() {
    let mut device = Device::null();
    let old = buffer(&mut device, BufferUsage::COPY_DST);
    device.destroy(old).unwrap();
    let new = buffer(&mut device, BufferUsage::COPY_DST);

    assert_ne!(old, new);
    assert_eq!(
        device.write_buffer(old, 0, &[0; 4]),
        Err(RhiError::InvalidHandle("buffer"))
    );
    assert_eq!(device.destroy(old), Err(RhiError::InvalidHandle("buffer")));
    assert!(device.write_buffer(new, 0, &[0; 4]).is_ok());
}

#[test]
fn a_handle_from_a_dropped_device_is_rejected_by_a_new_one() {
    let mut first = Device::null();
    let old = buffer(&mut first, BufferUsage::COPY_DST);
    drop(first);
    let mut second = Device::null();
    let new = buffer(&mut second, BufferUsage::COPY_DST);

    assert_ne!(old, new);
    assert_eq!(
        second.write_buffer(old, 0, &[0; 4]),
        Err(RhiError::InvalidHandle("buffer"))
    );
    assert_eq!(second.destroy(old), Err(RhiError::InvalidHandle("buffer")));
    assert!(second.write_buffer(new, 0, &[0; 4]).is_ok());
}

#[test]
fn a_handle_from_another_live_device_is_rejected() {
    let mut a = Device::null();
    let mut b = Device::null();
    let from_a = buffer(&mut a, BufferUsage::COPY_DST);
    buffer(&mut b, BufferUsage::COPY_DST);

    assert_eq!(
        b.write_buffer(from_a, 0, &[0; 4]),
        Err(RhiError::InvalidHandle("buffer"))
    );
}

#[test]
fn a_destroyed_handle_stays_invalid_through_many_reuses_of_its_slot() {
    let mut device = Device::null();
    let first = buffer(&mut device, BufferUsage::COPY_DST);
    device.destroy(first).unwrap();
    for _ in 0..70_000 {
        let next = buffer(&mut device, BufferUsage::COPY_DST);
        assert_ne!(next, first);
        device.destroy(next).unwrap();
    }
    let last = buffer(&mut device, BufferUsage::COPY_DST);
    assert_ne!(last, first);
    assert_eq!(
        device.write_buffer(first, 0, &[0; 4]),
        Err(RhiError::InvalidHandle("buffer"))
    );
}

#[test]
fn host_transfers_need_the_matching_usage_and_stay_in_bounds() {
    let mut device = Device::null();
    let b = buffer(&mut device, BufferUsage::STORAGE);
    assert!(matches!(
        device.write_buffer(b, 0, &[0; 4]),
        Err(RhiError::Validation(_))
    ));
    assert!(matches!(
        device.read_buffer(b, 0, 4),
        Err(RhiError::Validation(_))
    ));

    let b = buffer(&mut device, BufferUsage::COPY_DST);
    assert!(matches!(
        device.write_buffer(b, 64, &[0; 4]),
        Err(RhiError::Validation(_))
    ));
}

#[test]
fn clear_buffer_zeroes_the_range() {
    let mut device = Device::null();
    let b = buffer(&mut device, BufferUsage::COPY_DST | BufferUsage::COPY_SRC);
    device.write_buffer(b, 0, &[7; 16]).unwrap();
    device
        .submit(CommandList::new().push(Command::ClearBuffer {
            buffer: b,
            offset: 4,
            size: 8,
        }))
        .unwrap();
    assert_eq!(
        device.read_buffer(b, 0, 16).unwrap(),
        [7, 7, 7, 7, 0, 0, 0, 0, 0, 0, 0, 0, 7, 7, 7, 7]
    );
}

#[test]
fn submit_rejects_commands_that_use_destroyed_handles() {
    let mut device = Device::null();
    let b = buffer(&mut device, BufferUsage::INDIRECT);
    let pipeline = compute_pipeline(&mut device);
    device.destroy(b).unwrap();
    let err = device.submit(
        CommandList::new()
            .push(Command::BeginComputePass(ComputePassDesc::default()))
            .push(Command::SetComputePipeline(pipeline))
            .push(Command::DispatchIndirect {
                buffer: b,
                offset: 0,
            })
            .push(Command::EndComputePass),
    );
    assert_eq!(err, Err(RhiError::InvalidHandle("buffer")));
}

#[test]
fn indirect_arguments_need_indirect_usage() {
    let mut device = Device::null();
    let b = buffer(&mut device, BufferUsage::STORAGE);
    let pipeline = compute_pipeline(&mut device);
    let err = device.submit(
        CommandList::new()
            .push(Command::BeginComputePass(ComputePassDesc::default()))
            .push(Command::SetComputePipeline(pipeline))
            .push(Command::DispatchIndirect {
                buffer: b,
                offset: 0,
            })
            .push(Command::EndComputePass),
    );
    assert!(matches!(err, Err(RhiError::Validation(_))), "{err:?}");
}

fn compute_pipeline(device: &mut Device) -> ComputePipelineHandle {
    let shader = device
        .create_shader("@compute @workgroup_size(1) fn main() {}")
        .unwrap();
    let layout = device.create_pipeline_layout(&[]).unwrap();
    device
        .create_compute_pipeline(&ComputePipelineDesc {
            layout,
            compute: ShaderEntry::new(shader, "main"),
        })
        .unwrap()
}

fn rejected(commands: Vec<Command>) -> bool {
    matches!(
        Device::null().submit(&CommandList { commands }),
        Err(RhiError::Validation(_))
    )
}

#[test]
fn draws_need_a_render_pass_and_a_render_pipeline() {
    let draw = Command::Draw {
        vertex_count: 3,
        instance_count: 1,
        first_vertex: 0,
        first_instance: 0,
    };
    assert!(rejected(vec![draw.clone()]));
    assert!(rejected(vec![
        Command::BeginRenderPass(RenderPassDesc::default()),
        draw,
        Command::EndRenderPass
    ]));
}

fn render_pipeline(device: &mut Device) -> RenderPipelineHandle {
    let shader = device
        .create_shader(
            "@vertex fn vs() -> @builtin(position) vec4f { return vec4f(0.0); }
             @fragment fn fs() -> @location(0) vec4f { return vec4f(1.0); }",
        )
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
                blend: BlendMode::Replace,
            }],
            primitive: PrimitiveState::default(),
            depth: None,
        })
        .unwrap()
}

#[test]
fn an_indirect_draw_of_several_blocks_is_valid_when_its_arguments_fit_the_buffer() {
    let mut device = Device::null();
    let pipeline = render_pipeline(&mut device);
    let args = buffer(&mut device, BufferUsage::INDIRECT);
    let draw = |count| {
        let mut list = CommandList::new();
        list.push(Command::BeginRenderPass(RenderPassDesc::default()))
            .push(Command::SetRenderPipeline(pipeline))
            .push(Command::DrawIndirect {
                buffer: args,
                offset: 0,
                count,
            })
            .push(Command::EndRenderPass);
        list
    };
    assert_eq!(device.submit(&draw(4)), Ok(()));
    assert!(
        device.submit(&draw(5)).is_err(),
        "five blocks do not fit 64 bytes"
    );
}

/// A render pass drawing with `DrawIndirectCount` over 2 blocks of `args`, the count at byte 32.
fn draw_indirect_count(device: &mut Device, args: BufferHandle) -> Result<()> {
    let pipeline = render_pipeline(device);
    device.submit(
        CommandList::new()
            .push(Command::BeginRenderPass(RenderPassDesc::default()))
            .push(Command::SetRenderPipeline(pipeline))
            .push(Command::DrawIndirectCount {
                buffer: args,
                offset: 0,
                count_buffer: args,
                count_offset: 32,
                max_count: 2,
            })
            .push(Command::EndRenderPass),
    )
}

#[test]
fn draw_indirect_count_needs_the_capability_and_indirect_buffers_in_range() {
    let mut device = Device::null();
    let args = buffer(&mut device, BufferUsage::INDIRECT);
    assert!(matches!(
        draw_indirect_count(&mut device, args),
        Err(RhiError::Validation(_))
    ));

    let mut caps = Capabilities::baseline(BackendKind::Null, "null");
    caps.draw_indirect_count = true;
    let mut device = Device::new(Box::new(NullBackend::with_capabilities(caps)));
    let args = device
        .create_buffer(&BufferDesc {
            size: 36,
            usage: BufferUsage::INDIRECT,
        })
        .unwrap();
    assert_eq!(draw_indirect_count(&mut device, args), Ok(()));
    let short = device
        .create_buffer(&BufferDesc {
            size: 32,
            usage: BufferUsage::INDIRECT,
        })
        .unwrap();
    assert!(matches!(
        draw_indirect_count(&mut device, short),
        Err(RhiError::Validation(_))
    ));
    let storage = device
        .create_buffer(&BufferDesc {
            size: 36,
            usage: BufferUsage::STORAGE,
        })
        .unwrap();
    assert!(matches!(
        draw_indirect_count(&mut device, storage),
        Err(RhiError::Validation(_))
    ));
}

#[test]
fn dispatches_need_a_compute_pass_and_a_compute_pipeline() {
    let dispatch = Command::Dispatch { x: 1, y: 1, z: 1 };
    assert!(rejected(vec![dispatch.clone()]));
    assert!(rejected(vec![
        Command::BeginComputePass(ComputePassDesc::default()),
        dispatch,
        Command::EndComputePass
    ]));
}

#[test]
fn passes_do_not_nest_and_must_be_closed() {
    assert!(rejected(vec![Command::BeginComputePass(
        ComputePassDesc::default()
    )]));
    assert!(rejected(vec![Command::EndRenderPass]));
    assert!(rejected(vec![
        Command::BeginRenderPass(RenderPassDesc::default()),
        Command::BeginComputePass(ComputePassDesc::default()),
        Command::EndComputePass,
        Command::EndRenderPass,
    ]));
}

#[test]
fn transfers_and_barriers_are_rejected_inside_passes() {
    let mut device = Device::null();
    let b = buffer(&mut device, BufferUsage::COPY_DST);
    assert!(rejected(vec![
        Command::BeginComputePass(ComputePassDesc::default()),
        Command::ClearBuffer {
            buffer: b,
            offset: 0,
            size: 4
        },
        Command::EndComputePass,
    ]));
    assert!(rejected(vec![
        Command::BeginRenderPass(RenderPassDesc::default()),
        Command::Barrier {
            buffers: vec![],
            textures: vec![]
        },
        Command::EndRenderPass,
    ]));
}

#[test]
fn the_blend_constant_is_set_inside_render_passes_only() {
    let set = Command::SetBlendConstant([1.0, 0.5, 0.0, 1.0]);
    assert!(rejected(vec![set.clone()]));
    assert!(rejected(vec![
        Command::BeginComputePass(ComputePassDesc::default()),
        set.clone(),
        Command::EndComputePass,
    ]));
    assert_eq!(
        Device::null().submit(&CommandList {
            commands: vec![
                Command::BeginRenderPass(RenderPassDesc::default()),
                set,
                Command::EndRenderPass,
            ]
        }),
        Ok(())
    );
}

#[test]
fn viewport_and_scissor_are_set_inside_render_passes_only() {
    for set in [
        Command::SetViewport {
            x: 0,
            y: 0,
            width: 1,
            height: 1,
        },
        Command::SetScissor {
            x: 0,
            y: 0,
            width: 1,
            height: 1,
        },
    ] {
        assert!(rejected(vec![set.clone()]));
        assert!(rejected(vec![
            Command::BeginComputePass(ComputePassDesc::default()),
            set,
            Command::EndComputePass,
        ]));
    }
}

#[test]
fn viewports_and_scissors_lie_inside_the_attachment() {
    conformance::viewports_and_a_scissor_choose_the_texels_a_draw_reaches(&mut Device::null());
}

#[test]
fn texture_copies_need_regions_of_one_size_live_textures_and_no_open_pass() {
    let mut device = Device::null();
    let usage = TextureUsage::COPY_SRC | TextureUsage::COPY_DST;
    let mut texture = || {
        device
            .create_texture(&TextureDesc::d2(TextureFormat::Rgba8Unorm, 4, 4, usage))
            .unwrap()
    };
    let (a, b) = (texture(), texture());
    let copy = |dst: TextureHandle, dst_size| Command::CopyTextureToTexture {
        src: TextureRegion {
            texture: a,
            mip: 0,
            origin: [0; 3],
            size: [2, 2, 1],
        },
        dst: TextureRegion {
            texture: dst,
            mip: 0,
            origin: [1, 1, 0],
            size: dst_size,
        },
    };
    let mut submit = |commands| device.submit(&CommandList { commands });

    assert_eq!(submit(vec![copy(b, [2, 2, 1])]), Ok(()));
    assert!(matches!(
        submit(vec![copy(b, [2, 1, 1])]),
        Err(RhiError::Validation(_))
    ));
    assert!(matches!(
        submit(vec![
            Command::BeginRenderPass(RenderPassDesc::default()),
            copy(b, [2, 2, 1]),
            Command::EndRenderPass,
        ]),
        Err(RhiError::Validation(_))
    ));
    device.destroy(b).unwrap();
    assert_eq!(
        device.submit(&CommandList {
            commands: vec![copy(b, [2, 2, 1])]
        }),
        Err(RhiError::InvalidHandle("texture"))
    );
}

#[test]
fn timestamps_are_rejected_without_the_capability() {
    let mut device = Device::null();
    assert_eq!(device.capabilities().timestamps, Timestamps::None);
    let set = device.create_query_set(2).unwrap();
    assert!(rejected(vec![Command::WriteTimestamp {
        query_set: set,
        index: 0
    }]));
    let timestamps = Some(PassTimestamps {
        query_set: set,
        begin: Some(0),
        end: Some(1),
    });
    assert!(rejected(vec![
        Command::BeginComputePass(ComputePassDesc { timestamps }),
        Command::EndComputePass
    ]));
}

#[test]
fn surface_frames_are_valid_until_present() {
    struct NoWindow;
    impl raw_window_handle::HasWindowHandle for NoWindow {
        fn window_handle(
            &self,
        ) -> Result<raw_window_handle::WindowHandle<'_>, raw_window_handle::HandleError> {
            Err(raw_window_handle::HandleError::Unavailable)
        }
    }
    impl raw_window_handle::HasDisplayHandle for NoWindow {
        fn display_handle(
            &self,
        ) -> Result<raw_window_handle::DisplayHandle<'_>, raw_window_handle::HandleError> {
            Err(raw_window_handle::HandleError::Unavailable)
        }
    }

    let mut device = Device::null();
    let surface = device.create_surface(Box::new(NoWindow)).unwrap();
    assert!(
        device.acquire_frame(surface).is_err(),
        "acquiring before configure"
    );
    device
        .configure_surface(
            surface,
            &SurfaceConfig {
                width: 4,
                height: 4,
                vsync: true,
            },
        )
        .unwrap();

    let frame = device.acquire_frame(surface).unwrap();
    let pass = RenderPassDesc {
        color: vec![ColorAttachment {
            view: frame.view,
            load: LoadOp::Clear([0.0; 4]),
            store: StoreOp::Store,
        }],
        ..Default::default()
    };
    device
        .submit(
            CommandList::new()
                .push(Command::BeginRenderPass(pass.clone()))
                .push(Command::EndRenderPass),
        )
        .unwrap();
    device.present(surface).unwrap();

    let stale = device.submit(
        CommandList::new()
            .push(Command::BeginRenderPass(pass))
            .push(Command::EndRenderPass),
    );
    assert_eq!(stale, Err(RhiError::InvalidHandle("texture view")));
    assert!(
        device.present(surface).is_err(),
        "presenting without an acquired frame"
    );
}

fn storage_array(binding: u32, count: u32) -> BindGroupLayoutEntry {
    BindGroupLayoutEntry {
        binding,
        visibility: ShaderStages::COMPUTE,
        kind: BindingKind::StorageBuffer {
            read_only: true,
            dynamic_offset: false,
        },
        count: std::num::NonZeroU32::new(count),
    }
}

#[test]
fn a_texture_wider_than_the_device_limit_is_rejected() {
    let mut device = Device::null();
    let limit = device.capabilities().limits.max_texture_dimension_2d;
    let wide = |width| TextureDesc::d2(TextureFormat::Rgba8Unorm, width, 1, TextureUsage::SAMPLED);
    assert!(device.create_texture(&wide(limit)).is_ok());
    let over = device.create_texture(&wide(limit + 1));
    assert!(matches!(over, Err(RhiError::Validation(_))), "{over:?}");
}

fn bindless_null() -> Device {
    let mut caps = Capabilities::baseline(BackendKind::Null, "null");
    caps.bindless = true;
    caps.limits.max_binding_array_elements = 16;
    caps.limits.max_binding_array_sampler_elements = 16;
    Device::new(Box::new(NullBackend::with_capabilities(caps)))
}

#[test]
fn binding_arrays_are_rejected_without_the_bindless_capability() {
    let mut device = Device::null();
    assert!(!device.capabilities().bindless);
    assert!(matches!(
        device.create_bind_group_layout(&[storage_array(0, 4)]),
        Err(RhiError::Validation(_))
    ));
}

#[test]
fn binding_array_layouts_respect_limits_and_exclude_uniforms_and_dynamic_offsets() {
    let mut device = bindless_null();
    device
        .create_bind_group_layout(&[storage_array(0, 16)])
        .unwrap();
    let rejected = |device: &mut Device, entries: &[BindGroupLayoutEntry]| {
        matches!(
            device.create_bind_group_layout(entries),
            Err(RhiError::Validation(_))
        )
    };
    assert!(
        rejected(&mut device, &[storage_array(0, 17)]),
        "over the limit"
    );
    let uniform = BindGroupLayoutEntry {
        binding: 1,
        visibility: ShaderStages::COMPUTE,
        kind: BindingKind::UniformBuffer {
            dynamic_offset: false,
        },
        count: None,
    };
    assert!(rejected(&mut device, &[storage_array(0, 4), uniform]));
    let dynamic = BindGroupLayoutEntry {
        kind: BindingKind::StorageBuffer {
            read_only: true,
            dynamic_offset: true,
        },
        ..uniform
    };
    assert!(rejected(&mut device, &[storage_array(0, 4), dynamic]));
    assert!(rejected(
        &mut device,
        &[BindGroupLayoutEntry {
            count: std::num::NonZeroU32::new(2),
            ..uniform
        }]
    ));
}

#[test]
fn binding_array_writes_check_slot_range_and_resource_type() {
    let mut device = bindless_null();
    let plain = BindGroupLayoutEntry {
        count: None,
        ..storage_array(1, 1)
    };
    let layout = device
        .create_bind_group_layout(&[storage_array(0, 4), plain])
        .unwrap();
    let b = buffer(&mut device, BufferUsage::STORAGE);
    let group = device
        .create_bind_group(&BindGroupDesc {
            layout,
            entries: vec![
                BindGroupEntry {
                    binding: 0,
                    resource: BindingResource::BufferArray(vec![BufferBinding::whole(b); 2]),
                },
                BindGroupEntry {
                    binding: 1,
                    resource: BindingResource::whole(b),
                },
            ],
        })
        .unwrap();

    let write = |array_index, resource| BindGroupWrite {
        binding: 0,
        array_index,
        resource,
    };
    device
        .update_bind_group(group, &[write(3, BindingResource::whole(b))])
        .unwrap();
    device
        .update_bind_group(
            group,
            &[write(
                2,
                BindingResource::BufferArray(vec![BufferBinding::whole(b); 2]),
            )],
        )
        .unwrap();

    let invalid = |device: &mut Device, w: BindGroupWrite| {
        matches!(
            device.update_bind_group(group, &[w]),
            Err(RhiError::Validation(_))
        )
    };
    assert!(
        invalid(&mut device, write(4, BindingResource::whole(b))),
        "past the end"
    );
    assert!(
        invalid(
            &mut device,
            write(
                3,
                BindingResource::BufferArray(vec![BufferBinding::whole(b); 2])
            )
        ),
        "array runs past the end"
    );
    let sampler = device.create_sampler(&SamplerDesc::default()).unwrap();
    assert!(
        invalid(&mut device, write(0, BindingResource::Sampler(sampler))),
        "sampler into a buffer array"
    );
    let other = |binding| BindGroupWrite {
        binding,
        array_index: 0,
        resource: BindingResource::whole(b),
    };
    assert!(
        invalid(&mut device, other(1)),
        "binding that is not an array"
    );
    assert!(invalid(&mut device, other(7)), "binding not in the layout");

    device.destroy(b).unwrap();
    assert_eq!(
        device.update_bind_group(group, &[write(0, BindingResource::whole(b))]),
        Err(RhiError::InvalidHandle("buffer"))
    );
}

#[test]
fn async_readback_delivers_the_copied_bytes() {
    conformance::async_readback_after_submitted_work(&mut Device::null());
}

#[test]
fn the_device_counts_the_bytes_written_to_buffers_and_textures() {
    let mut device = Device::null();
    let b = buffer(&mut device, BufferUsage::STORAGE | BufferUsage::COPY_DST);
    assert_eq!(device.uploaded_bytes(), 0);
    device.write_buffer(b, 16, &[1; 24]).unwrap();
    device.write_buffer(b, 0, &[]).unwrap();
    let texture = device
        .create_texture(&TextureDesc::d2(
            TextureFormat::Rgba8Unorm,
            2,
            2,
            TextureUsage::SAMPLED | TextureUsage::COPY_DST,
        ))
        .unwrap();
    let region = TextureRegion {
        texture,
        mip: 0,
        origin: [0; 3],
        size: [2, 2, 1],
    };
    device.write_texture(region, &[7; 16], 8).unwrap();
    assert_eq!(device.uploaded_bytes(), 24 + 16);
    assert!(device.write_buffer(b, 60, &[0; 8]).is_err());
    assert_eq!(
        device.uploaded_bytes(),
        40,
        "a failed write uploads nothing"
    );
}

#[test]
fn rewrites_land_in_order_with_earlier_submits() {
    conformance::rewrites_land_in_order_with_earlier_submits(&mut Device::null());
}
