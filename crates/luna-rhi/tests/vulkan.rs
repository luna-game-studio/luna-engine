//! The conformance checks and Vulkan-specific behavior on the ash backend, on the default Vulkan
//! device (`LUNA_VK_DEVICE` / `VK_ICD_FILENAMES` select another). Vulkan validation errors reported
//! through debug-utils fail the test that caused them. They are reported only where the Khronos
//! validation layer is installed: `LUNA_VK_REQUIRE=validation,bindless,…` makes its absence, a
//! missing device or a missing capability a failure instead of a quieter run.
#![cfg(all(feature = "vulkan", not(target_arch = "wasm32")))]

use std::cell::RefCell;
use std::sync::{Mutex, MutexGuard};

use luna_rhi::*;

thread_local! {
    static ERRORS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

/// Collects error-level log records per thread; Vulkan reports validation messages on the calling thread.
struct ErrorLog;

impl log::Log for ErrorLog {
    fn enabled(&self, metadata: &log::Metadata) -> bool {
        metadata.level() <= log::Level::Warn
    }
    fn log(&self, record: &log::Record) {
        if !self.enabled(record.metadata()) {
            return;
        }
        // Printed now too, in case the check panics before the errors are asserted.
        eprintln!("{}: {}", record.level(), record.args());
        if record.level() == log::Level::Error {
            ERRORS.with(|e| e.borrow_mut().push(record.args().to_string()));
        }
    }
    fn flush(&self) {}
}

static LOGGER: ErrorLog = ErrorLog;

fn on_gpu(check: impl FnOnce(&mut Device)) {
    on(Device::vulkan, check);
}

/// Held while a test has a device open: one device at a time per process (devices opened on
/// parallel threads can leave every test thread parked inside the driver).
fn one_at_a_time() -> MutexGuard<'static, ()> {
    static GPU: Mutex<()> = Mutex::new(());
    GPU.lock().unwrap_or_else(|e| e.into_inner())
}

fn on(device: fn() -> Result<Device>, check: impl FnOnce(&mut Device)) {
    let _gpu = one_at_a_time();
    let _ = log::set_logger(&LOGGER).map(|()| log::set_max_level(log::LevelFilter::Warn));
    match device() {
        Ok(mut device) => {
            println!("adapter: {}", device.capabilities().adapter_name);
            check(&mut device);
            drop(device);
            let errors = ERRORS.with(|e| e.take());
            assert!(errors.is_empty(), "Vulkan reported errors: {errors:#?}");
        }
        Err(RhiError::NoAdapter) if required().is_empty() => {
            println!("skipping: no Vulkan 1.3 device")
        }
        Err(e) => panic!("device creation failed: {e}"),
    }
}

/// What `LUNA_VK_REQUIRE` says this machine's Vulkan must have: `validation` (device creation
/// checks that one) and capability names, separated by commas. Naming anything also makes a
/// machine without a Vulkan device fail these tests instead of skipping them.
fn required() -> Vec<String> {
    let list = std::env::var("LUNA_VK_REQUIRE").unwrap_or_default();
    let words = list.split(',').map(str::trim).filter(|w| !w.is_empty());
    words.map(String::from).collect()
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
fn multi_draw_indirect_draws_every_argument_block_without_the_device_feature() {
    on(
        Device::vulkan_without_multi_draw,
        conformance::multi_draw_indirect_draws_every_argument_block,
    );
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
fn binding_array_indexes_storage_buffers_non_uniformly() {
    on_gpu(conformance::binding_array_indexes_storage_buffers_non_uniformly);
}

#[test]
fn binding_array_samples_textures_non_uniformly() {
    on_gpu(conformance::binding_array_samples_textures_non_uniformly);
}

#[test]
fn update_bind_group_changes_the_next_submit() {
    on_gpu(conformance::update_bind_group_changes_the_next_submit);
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
fn capabilities_report_raw_vulkan_features() {
    on_gpu(|device| {
        let caps = device.capabilities();
        assert_eq!(caps.backend, BackendKind::Vulkan);
        assert_eq!(caps.timestamps, Timestamps::Anywhere);
        assert!(caps.limits.max_bind_groups >= 4);
        assert!(caps.limits.max_storage_buffer_binding_size >= 128 << 20);
        let subgroups = caps.subgroups.expect("Vulkan 1.3 reports subgroup sizes");
        println!(
            "bindless: {}, binding array elements: {}, samplers: {}",
            caps.bindless,
            caps.limits.max_binding_array_elements,
            caps.limits.max_binding_array_sampler_elements
        );
        // What holds on any adapter: the report agrees with itself.
        let limits = caps.limits;
        assert_eq!(
            (
                limits.max_binding_array_elements > 0,
                limits.max_binding_array_sampler_elements > 0
            ),
            (caps.bindless, caps.bindless),
            "binding arrays have room exactly where the device has them"
        );
        assert!(subgroups.min <= subgroups.max);
        assert_ne!(
            caps.int64_atomics,
            Int64Atomics::MinMax,
            "Vulkan has every 64-bit atomic on buffers or none"
        );
        // What this machine must have.
        for word in required() {
            let present = match word.as_str() {
                // Device creation has refused already when the layer is missing.
                "validation" => true,
                "bindless" => caps.bindless,
                "draw_indirect_count" => caps.draw_indirect_count,
                "int64_atomics" => caps.int64_atomics == Int64Atomics::All,
                "shared_int64_atomics" => caps.shared_int64_atomics,
                "image_int64_atomics" => caps.image_int64_atomics,
                "mesh_shader" => caps.mesh_shader,
                other => panic!(
                    "`LUNA_VK_REQUIRE` names `{other}`; it knows validation, bindless, \
                     draw_indirect_count, int64_atomics, shared_int64_atomics, \
                     image_int64_atomics and mesh_shader"
                ),
            };
            assert!(
                present,
                "`LUNA_VK_REQUIRE` names `{word}`, which {} does not have: {caps:?}",
                caps.adapter_name
            );
        }
    });
}

#[test]
fn a_device_opened_without_the_validation_layer_is_an_error_where_it_is_required() {
    let _gpu = one_at_a_time();
    if matches!(Device::vulkan(), Err(RhiError::NoAdapter)) {
        println!("skipping: no Vulkan 1.3 device");
        return;
    }
    // In a process of its own, so the variables reach no other test. The loader looks for
    // explicit layers below `VK_LAYER_PATH` only, and finds none there.
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "buffer_round_trip"])
        .env("LUNA_VK_REQUIRE", "validation")
        .env("VK_LAYER_PATH", "/nonexistent")
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(!out.status.success(), "it ran unvalidated: {text}");
    assert!(text.contains("validation layer is not installed"), "{text}");
}

#[test]
fn shaders_using_int64_atomics_compile_when_supported() {
    on_gpu(|device| {
        let source = "@group(0) @binding(0) var<storage, read_write> v: atomic<u64>;
             @compute @workgroup_size(1) fn main() { atomicMax(&v, 7lu); }";
        let result = device.create_shader(source);
        if device.capabilities().int64_atomics == Int64Atomics::All {
            result.unwrap();
        } else {
            assert!(result.is_err());
        }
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

#[test]
fn render_pass_on_a_texture_without_a_color_target_barrier_is_rejected() {
    on_gpu(|device| {
        let texture = device
            .create_texture(&TextureDesc::d2(
                TextureFormat::Rgba8Unorm,
                4,
                4,
                TextureUsage::RENDER_TARGET,
            ))
            .unwrap();
        let view = device
            .create_texture_view(&TextureViewDesc::whole(texture))
            .unwrap();
        let mut list = CommandList::new();
        list.push(Command::BeginRenderPass(RenderPassDesc {
            color: vec![ColorAttachment {
                view,
                load: LoadOp::Clear([0.0; 4]),
                store: StoreOp::Store,
            }],
            ..Default::default()
        }))
        .push(Command::EndRenderPass);
        assert!(matches!(device.submit(&list), Err(RhiError::Validation(_))));

        // The rejected list left no state behind: the same pass works after the barrier.
        let mut fixed = CommandList::new();
        fixed.push(Command::Barrier {
            buffers: vec![],
            textures: vec![TextureBarrier {
                texture,
                range: TextureRange::ALL,
                before: ResourceState::Undefined,
                after: ResourceState::ColorTarget,
            }],
        });
        fixed.commands.extend(list.commands);
        device.submit(&fixed).unwrap();
        device.wait_idle().unwrap();
    });
}

#[test]
fn host_transfers_check_usage_and_bounds() {
    on_gpu(|device| {
        let b = device
            .create_buffer(&BufferDesc {
                size: 16,
                usage: BufferUsage::COPY_DST,
            })
            .unwrap();
        assert!(matches!(
            device.write_buffer(b, 12, &[0; 8]),
            Err(RhiError::Validation(_))
        ));
        assert!(matches!(
            device.read_buffer(b, 0, 4),
            Err(RhiError::Validation(_))
        ));
        device.destroy(b).unwrap();
        assert_eq!(
            device.write_buffer(b, 0, &[0; 4]),
            Err(RhiError::InvalidHandle("buffer"))
        );
    });
}

#[test]
fn a_handle_from_a_dropped_device_is_rejected_by_a_new_one() {
    let desc = BufferDesc {
        size: 16,
        usage: BufferUsage::COPY_DST,
    };
    let mut old = None;
    on_gpu(|device| old = Some(device.create_buffer(&desc).unwrap()));
    on_gpu(|device| {
        let new = device.create_buffer(&desc).unwrap();
        let old = old.expect("the first device made a buffer");
        assert_ne!(old, new);
        assert_eq!(
            device.write_buffer(old, 0, &[0; 4]),
            Err(RhiError::InvalidHandle("buffer"))
        );
        device.write_buffer(new, 0, &[0; 4]).unwrap();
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
