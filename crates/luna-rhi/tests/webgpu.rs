//! The conformance checks on the wgpu backend, natively on whatever adapter wgpu picks.
#![cfg(all(feature = "webgpu", not(target_arch = "wasm32")))]

use luna_rhi::*;

fn on_gpu(check: fn(&mut Device)) {
    on(|| pollster::block_on(Device::webgpu()), check);
}

/// The extended device: WebGPU limits plus binding arrays where the adapter has them.
fn on_extended(check: fn(&mut Device)) {
    on(
        || pollster::block_on(Device::webgpu_native_extended()),
        check,
    );
}

/// Runs one check at a time: wgpu devices created on parallel threads crash inside the Vulkan
/// loader when wgpu names objects.
fn on(device: impl FnOnce() -> Result<Device>, check: fn(&mut Device)) {
    static GPU: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = GPU.lock().unwrap_or_else(|e| e.into_inner());
    match device() {
        Ok(mut device) => {
            println!("adapter: {}", device.capabilities().adapter_name);
            check(&mut device);
        }
        Err(RhiError::NoAdapter) => println!("skipping: no GPU adapter"),
        Err(e) => panic!("device creation failed: {e}"),
    }
}

#[test]
fn buffer_round_trip() {
    on_gpu(conformance::buffer_round_trip);
}

#[test]
fn host_writes_land_intact_while_earlier_submits_run() {
    on_gpu(conformance::host_writes_land_intact_while_earlier_submits_run);
}

#[test]
fn compute_writes_storage_buffer() {
    on_gpu(conformance::compute_writes_storage_buffer);
}

#[test]
fn compute_writes_3d_storage_texture() {
    on_gpu(conformance::compute_writes_3d_storage_texture);
}

#[test]
fn dispatch_indirect_uses_gpu_written_arguments() {
    on_gpu(conformance::dispatch_indirect_uses_gpu_written_arguments);
}

#[test]
fn render_triangle_to_texture() {
    on_gpu(conformance::render_triangle_to_texture);
}

#[test]
fn viewports_and_a_scissor_choose_the_texels_a_draw_reaches() {
    on_gpu(conformance::viewports_and_a_scissor_choose_the_texels_a_draw_reaches);
}

#[test]
fn draw_indirect_pulls_vertices_from_storage() {
    on_gpu(conformance::draw_indirect_pulls_vertices_from_storage);
}

#[test]
fn multi_draw_indirect_draws_every_argument_block() {
    on_gpu(conformance::multi_draw_indirect_draws_every_argument_block);
}

#[test]
fn draw_indirect_count_reads_the_draw_count_from_a_buffer() {
    on_gpu(conformance::draw_indirect_count_reads_the_draw_count_from_a_buffer);
}

#[test]
fn r32uint_color_target_with_depth() {
    on_gpu(conformance::r32uint_color_target_with_depth);
}

#[test]
fn pass_timestamps() {
    on_gpu(conformance::pass_timestamps);
}

#[test]
fn render_target_is_sampled_then_copied() {
    on_gpu(conformance::render_target_is_sampled_then_copied);
}

#[test]
fn texture_upload_is_sampled_by_compute() {
    on_gpu(conformance::texture_upload_is_sampled_by_compute);
}

#[test]
fn dynamic_offset_selects_uniform_slice() {
    on_gpu(conformance::dynamic_offset_selects_uniform_slice);
}

#[test]
fn subtract_blend_takes_the_source_from_the_target() {
    on_gpu(conformance::subtract_blend_takes_the_source_from_the_target);
}

#[test]
fn multiply_blend_scales_the_target_by_the_source() {
    on_gpu(conformance::multiply_blend_scales_the_target_by_the_source);
}

#[test]
fn constant_blend_weighs_the_source_by_the_blend_constant() {
    on_gpu(conformance::constant_blend_weighs_the_source_by_the_blend_constant);
}

#[test]
fn copy_texture_to_texture_copies_a_region_into_an_array_layer() {
    on_gpu(conformance::copy_texture_to_texture_copies_a_region_into_an_array_layer);
}

#[test]
fn capabilities_report_webgpu_limits_and_no_native_only_features() {
    on_gpu(|device| {
        let caps = device.capabilities();
        assert_eq!(caps.backend, BackendKind::WebGpu);
        assert_eq!(caps.limits, Limits::WEBGPU_DEFAULT);
        assert!(!caps.draw_indirect_count && !caps.mesh_shader && caps.subgroups.is_none());
        assert_eq!(caps.int64_atomics, Int64Atomics::None);
        assert!(!caps.bindless);
    });
}

#[test]
fn binding_array_indexes_storage_buffers_non_uniformly() {
    on_extended(conformance::binding_array_indexes_storage_buffers_non_uniformly);
}

#[test]
fn binding_array_samples_textures_non_uniformly() {
    on_extended(conformance::binding_array_samples_textures_non_uniformly);
}

#[test]
fn update_bind_group_changes_the_next_submit() {
    on_extended(conformance::update_bind_group_changes_the_next_submit);
}

#[test]
fn extended_device_reports_bindless_with_array_limits() {
    on_extended(|device| {
        let caps = device.capabilities();
        println!("bindless: {}, limits: {:?}", caps.bindless, caps.limits);
        if caps.bindless {
            assert!(caps.limits.max_binding_array_elements >= 1 << 16);
            assert!(caps.limits.max_binding_array_sampler_elements >= 2);
        }
        assert_eq!(
            caps.limits.max_bind_groups,
            Limits::WEBGPU_DEFAULT.max_bind_groups
        );
    });
}

#[test]
fn extended_device_still_runs_the_portable_checks() {
    on_extended(conformance::compute_writes_storage_buffer);
    on_extended(conformance::texture_upload_is_sampled_by_compute);
    on_extended(conformance::dynamic_offset_selects_uniform_slice);
    on_extended(conformance::viewports_and_a_scissor_choose_the_texels_a_draw_reaches);
    on_extended(conformance::subtract_blend_takes_the_source_from_the_target);
    on_extended(conformance::multiply_blend_scales_the_target_by_the_source);
    on_extended(conformance::constant_blend_weighs_the_source_by_the_blend_constant);
    on_extended(conformance::copy_texture_to_texture_copies_a_region_into_an_array_layer);
}

#[test]
fn invalid_wgsl_is_an_error_not_a_panic() {
    on_gpu(|device| {
        assert!(matches!(
            device.create_shader("fn broken( {"),
            Err(RhiError::Backend(_))
        ));
    });
}

#[test]
fn the_cpu_runs_at_most_frames_in_flight_ahead_of_the_gpu() {
    on_gpu(conformance::the_cpu_runs_at_most_frames_in_flight_ahead_of_the_gpu);
}

#[test]
fn async_readback() {
    on_gpu(conformance::async_readback_after_submitted_work);
}

#[test]
fn async_readback_does_not_wait() {
    on_gpu(conformance::async_readback_does_not_wait_for_the_gpu);
}

#[test]
fn rewrites_land_in_order_with_earlier_submits() {
    on_gpu(conformance::rewrites_land_in_order_with_earlier_submits);
}

#[test]
fn cube_texture_honours_a_cube_view() {
    on_gpu(conformance::cube_texture_honours_a_cube_view);
}

#[test]
fn cube_view_is_sampled_by_direction() {
    on_gpu(conformance::cube_view_is_sampled_by_direction);
}

#[test]
fn an_error_raised_outside_any_call_stays_the_device_error() {
    // Without error scopes every error goes to the device's uncaptured-error handler, as on the web.
    let unscoped = || pollster::block_on(WgpuBackend::new()).map(|b| b.without_error_scopes());
    on(
        || unscoped().map(|b| Device::new(Box::new(b))),
        |device| {
            assert_eq!(device.device_error(), None);
            device
                .create_shader("fn broken( {")
                .expect("the error arrives through the handler, not the call");
            let first = device
                .device_error()
                .expect("the invalid shader is the device's error");
            assert!(
                first.to_string().contains("create_shader_module"),
                "{first}"
            );
            device.create_shader("fn other( {").unwrap();
            assert_eq!(device.device_error(), Some(first), "the first error stays");
        },
    );
}

#[test]
fn devices_open_on_parallel_threads() {
    let threads: Vec<_> = (0..8)
        .map(|_| {
            std::thread::spawn(|| {
                for _ in 0..4 {
                    match pollster::block_on(Device::webgpu()) {
                        Ok(device) => drop(device),
                        Err(RhiError::NoAdapter) => return,
                        Err(e) => panic!("device creation failed: {e}"),
                    }
                }
            })
        })
        .collect();
    for thread in threads {
        thread.join().expect("a thread opening devices");
    }
}
