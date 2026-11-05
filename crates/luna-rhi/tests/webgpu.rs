//! The conformance checks on the wgpu backend, natively on whatever adapter wgpu picks.
#![cfg(all(feature = "webgpu", not(target_arch = "wasm32")))]

use luna_rhi::*;

fn on_gpu(check: fn(&mut Device)) {
    match pollster::block_on(Device::webgpu()) {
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
fn compute_writes_storage_buffer() {
    on_gpu(conformance::compute_writes_storage_buffer);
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
fn draw_indirect_pulls_vertices_from_storage() {
    on_gpu(conformance::draw_indirect_pulls_vertices_from_storage);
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
fn capabilities_report_webgpu_limits_and_no_native_only_features() {
    on_gpu(|device| {
        let caps = device.capabilities();
        assert_eq!(caps.backend, BackendKind::WebGpu);
        assert_eq!(caps.limits, Limits::WEBGPU_DEFAULT);
        assert!(!caps.draw_indirect_count && !caps.mesh_shader && caps.subgroups.is_none());
        assert_eq!(caps.int64_atomics, Int64Atomics::None);
    });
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
