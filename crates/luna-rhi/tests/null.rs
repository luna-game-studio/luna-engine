use luna_rhi::*;

#[test]
fn buffer_bytes_round_trip_through_write_copy_and_read() {
    conformance::buffer_round_trip(&mut Device::null());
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
fn handles_are_never_zero() {
    let mut device = Device::null();
    assert_ne!(buffer(&mut device, BufferUsage::COPY_DST).0, 0);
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
