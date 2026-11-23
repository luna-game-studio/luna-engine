//! Vulkan 1.3 backend on ash: dynamic rendering, synchronization2 barriers, one timeline semaphore
//! tracking submissions, gpu-allocator memory, and WGSL compiled to SPIR-V by naga.
//!
//! The backend tracks the image layout of every texture subresource as of the end of all recorded
//! work. A barrier's old layout comes from that tracking rather than from its `before` state, so a
//! wrong `before` never discards texels.

mod conv;
mod record;
mod staging;

use std::ffi::{CStr, CString, c_void};

use ash::vk;
use gpu_allocator::MemoryLocation;
use gpu_allocator::vulkan::{
    Allocation, AllocationCreateDesc, AllocationScheme, Allocator, AllocatorCreateDesc,
};

use crate::pool::Pool;
use crate::*;

fn vk_err(what: &'static str) -> impl Fn(vk::Result) -> RhiError {
    move |e| RhiError::Backend(format!("{what}: {e}"))
}

fn invalid(msg: impl Into<String>) -> RhiError {
    RhiError::Validation(msg.into())
}

/// Sets allocated per descriptor pool; a layout gets another pool when its pool is full.
const SETS_PER_POOL: u32 = 64;
/// The same for layouts with binding arrays, whose sets are large and few.
// shortcut: pools of freed bindless sets are not reused, fine while such groups are long-lived.
const ARRAY_SETS_PER_POOL: u32 = 1;
/// Host-visible bytes that host writes are copied through; a write that finds no room gets a
/// staging buffer of its own.
const STAGING_RING_SIZE: u64 = 4 << 20;

struct Buffer {
    raw: vk::Buffer,
    alloc: Allocation,
    size: u64,
    usage: BufferUsage,
}

struct Texture {
    raw: vk::Image,
    /// `None` for swapchain images.
    alloc: Option<Allocation>,
    desc: TextureDesc,
    /// Layout of each subresource (`mip * layers + layer`) once all recorded work has run.
    layouts: Vec<vk::ImageLayout>,
}

impl Texture {
    fn layers(&self) -> u32 {
        match self.desc.dimension {
            TextureDimension::D2 => self.desc.depth_or_layers,
            TextureDimension::D3 => 1,
        }
    }

    /// The range with `REMAINING` resolved, or an error when it leaves the texture.
    fn resolve(&self, r: TextureRange) -> Result<TextureRange> {
        let (mips, layers) = (self.desc.mip_count, self.layers());
        let count = |base: u32, count: u32, total: u32| {
            if count == TextureRange::REMAINING {
                total.saturating_sub(base)
            } else {
                count
            }
        };
        let r = TextureRange {
            mip_count: count(r.base_mip, r.mip_count, mips),
            layer_count: count(r.base_layer, r.layer_count, layers),
            ..r
        };
        let fits = |base: u32, count: u32, total: u32| {
            count > 0 && (base as u64 + count as u64) <= total as u64
        };
        if fits(r.base_mip, r.mip_count, mips) && fits(r.base_layer, r.layer_count, layers) {
            Ok(r)
        } else {
            Err(invalid(format!(
                "texture range {r:?} is outside the texture"
            )))
        }
    }

    /// Indices into `layouts` of a resolved range.
    fn subresources(&self, r: TextureRange) -> impl Iterator<Item = usize> + use<> {
        let layers = self.layers();
        (r.base_mip..r.base_mip + r.mip_count).flat_map(move |m| {
            (r.base_layer..r.base_layer + r.layer_count).map(move |l| (m * layers + l) as usize)
        })
    }

    /// The subresource range of one index into `layouts`.
    fn subresource(&self, index: usize) -> vk::ImageSubresourceRange {
        let layers = self.layers() as usize;
        vk::ImageSubresourceRange {
            aspect_mask: conv::aspect(self.desc.format),
            base_mip_level: (index / layers) as u32,
            level_count: 1,
            base_array_layer: (index % layers) as u32,
            layer_count: 1,
        }
    }

    /// The copy region of a `TextureRegion` and its resolved subresource range.
    fn copy_region(
        &self,
        region: &TextureRegion,
        buffer_offset: u64,
        bytes_per_row: u32,
    ) -> Result<(vk::BufferImageCopy, TextureRange)> {
        let bpp = self.desc.format.bytes_per_pixel();
        let [x, y, z] = region.origin;
        let [w, h, d] = region.size;
        let (layer, layers, z, depth) = match self.desc.dimension {
            TextureDimension::D2 => (z, d, 0, 1),
            TextureDimension::D3 => (0, 1, z, d),
        };
        let range = self.resolve(TextureRange {
            base_mip: region.mip,
            mip_count: 1,
            base_layer: layer,
            layer_count: layers,
        })?;
        let extent = |size: u32| (size >> region.mip).max(1) as u64;
        let inside = x as u64 + w as u64 <= extent(self.desc.width)
            && y as u64 + h as u64 <= extent(self.desc.height)
            && (self.desc.dimension == TextureDimension::D2
                || z as u64 + depth as u64 <= extent(self.desc.depth_or_layers));
        if !inside || !bytes_per_row.is_multiple_of(bpp) || bytes_per_row < w * bpp {
            return Err(invalid(format!(
                "copy region {region:?} with {bytes_per_row} bytes per row does not fit the texture"
            )));
        }
        let copy = vk::BufferImageCopy {
            buffer_offset,
            buffer_row_length: bytes_per_row / bpp,
            buffer_image_height: h,
            image_subresource: vk::ImageSubresourceLayers {
                aspect_mask: conv::aspect(self.desc.format),
                mip_level: region.mip,
                base_array_layer: layer,
                layer_count: layers,
            },
            image_offset: vk::Offset3D {
                x: x as i32,
                y: y as i32,
                z: z as i32,
            },
            image_extent: vk::Extent3D {
                width: w,
                height: h,
                depth,
            },
        };
        Ok((copy, range))
    }
}

struct View {
    raw: vk::ImageView,
    texture: TextureHandle,
    format: TextureFormat,
    /// Resolved against the texture.
    range: TextureRange,
    extent: vk::Extent2D,
}

struct Shader {
    raw: vk::ShaderModule,
    entries: Vec<(String, naga::ShaderStage)>,
}

struct BindGroupLayout {
    raw: vk::DescriptorSetLayout,
    entries: Vec<BindGroupLayoutEntry>,
    /// The pool new sets of this layout come from.
    pool: vk::DescriptorPool,
}

struct BindGroup {
    set: vk::DescriptorSet,
    pool: vk::DescriptorPool,
    /// The layout's entries, to validate updates.
    entries: Vec<BindGroupLayoutEntry>,
}

/// Descriptor infos for consecutive slots of one binding.
enum Infos {
    Buffers(Vec<vk::DescriptorBufferInfo>),
    Images(Vec<vk::DescriptorImageInfo>),
}

/// One `vkUpdateDescriptorSets` write before it points at its infos.
struct Write {
    binding: u32,
    first: u32,
    ty: vk::DescriptorType,
    infos: Infos,
}

struct Pipeline {
    raw: vk::Pipeline,
    layout: vk::PipelineLayout,
    set_count: u32,
}

struct QuerySet {
    raw: vk::QueryPool,
    count: u32,
}

struct Surface {
    raw: vk::SurfaceKHR,
    _window: Box<dyn SurfaceWindow>,
    swapchain: vk::SwapchainKHR,
    format: TextureFormat,
    extent: vk::Extent2D,
    images: Vec<vk::Image>,
    /// Signalled for presentation, one per swapchain image.
    present_semaphores: Vec<vk::Semaphore>,
    /// A ring of acquire semaphores with the timeline value of the submission that waited on each.
    acquire_semaphores: Vec<(vk::Semaphore, u64)>,
    next_acquire: usize,
    frame: Option<(u32, SurfaceFrame)>,
}

/// The staging ring's buffer, persistently mapped.
struct Staging {
    raw: vk::Buffer,
    alloc: Allocation,
    ring: staging::Ring,
}

/// An object to destroy once the GPU no longer uses it.
enum Garbage {
    Buffer(vk::Buffer, Allocation),
    Image(vk::Image, Allocation),
    View(vk::ImageView),
    Sampler(vk::Sampler),
    Set(vk::DescriptorPool, vk::DescriptorSet),
    Pipeline(Pipeline),
    QueryPool(vk::QueryPool),
    CommandBuffer(vk::CommandBuffer),
}

pub struct VulkanBackend {
    caps: Capabilities,
    /// The most argument blocks one indirect draw command takes; none on a device without
    /// multi-draw, where each block is a command of its own.
    multi_draw: Option<u32>,
    naga_caps: naga::valid::Capabilities,
    entry: ash::Entry,
    instance: ash::Instance,
    debug: Option<(ash::ext::debug_utils::Instance, vk::DebugUtilsMessengerEXT)>,
    surface_fn: Option<ash::khr::surface::Instance>,
    physical: vk::PhysicalDevice,
    device: ash::Device,
    swapchain_fn: Option<ash::khr::swapchain::Device>,
    queue: vk::Queue,
    queue_family: u32,
    /// `None` only during teardown, so it is dropped before the device.
    allocator: Option<Allocator>,
    command_pool: vk::CommandPool,
    descriptor_pools: Vec<vk::DescriptorPool>,
    /// Signalled with the value of each submission when it completes.
    timeline: vk::Semaphore,
    submitted: u64,
    /// The timeline values where the frames still in flight ended, oldest first.
    frame_ends: std::collections::VecDeque<u64>,
    /// Host writes recorded since the last submission; they run first in the next one.
    upload: Option<vk::CommandBuffer>,
    /// Buffer ranges the upload commands copied into since their last barrier.
    upload_writes: Vec<(vk::Buffer, std::ops::Range<u64>)>,
    /// Created by the first host write.
    staging: Option<Staging>,
    /// Freed once the next submission completes.
    pending: Vec<Garbage>,
    /// Freed once the timeline reaches the value.
    garbage: Vec<(u64, Garbage)>,
    /// Asynchronous readbacks: delivered from the first `usize` bytes of their staging buffer
    /// once the timeline reaches the value.
    reads: Vec<(u64, vk::Buffer, Allocation, usize, PendingRead)>,
    /// Binary semaphores (swapchain acquires) the next submission waits on.
    waits: Vec<vk::Semaphore>,
    buffers: Pool<Buffer>,
    textures: Pool<Texture>,
    views: Pool<View>,
    samplers: Pool<vk::Sampler>,
    shaders: Pool<Shader>,
    bind_group_layouts: Pool<BindGroupLayout>,
    pipeline_layouts: Pool<Vec<BindGroupLayoutHandle>>,
    bind_groups: Pool<BindGroup>,
    compute_pipelines: Pool<Pipeline>,
    render_pipelines: Pool<Pipeline>,
    query_sets: Pool<QuerySet>,
    surfaces: Pool<Surface>,
}

unsafe extern "system" fn on_debug_message(
    severity: vk::DebugUtilsMessageSeverityFlagsEXT,
    _ty: vk::DebugUtilsMessageTypeFlagsEXT,
    data: *const vk::DebugUtilsMessengerCallbackDataEXT<'_>,
    _user: *mut c_void,
) -> vk::Bool32 {
    use vk::DebugUtilsMessageSeverityFlagsEXT as S;
    let message = unsafe { data.as_ref().and_then(|d| d.message_as_c_str()) }
        .map(CStr::to_string_lossy)
        .unwrap_or_default();
    let level = if severity.contains(S::ERROR) {
        log::Level::Error
    } else if severity.contains(S::WARNING) {
        log::Level::Warn
    } else if severity.contains(S::INFO) {
        log::Level::Debug
    } else {
        log::Level::Trace
    };
    log::log!(target: "luna_rhi::vulkan", level, "{message}");
    vk::FALSE
}

/// Device features as queried, with `p_next` cleared so the structs can be chained again.
struct Features {
    core: vk::PhysicalDeviceFeatures,
    v11: vk::PhysicalDeviceVulkan11Features<'static>,
    v12: vk::PhysicalDeviceVulkan12Features<'static>,
    v13: vk::PhysicalDeviceVulkan13Features<'static>,
    mesh: vk::PhysicalDeviceMeshShaderFeaturesEXT<'static>,
    image_int64: vk::PhysicalDeviceShaderImageAtomicInt64FeaturesEXT<'static>,
}

impl Features {
    fn query(instance: &ash::Instance, physical: vk::PhysicalDevice, exts: &Extensions) -> Self {
        let mut v11 = vk::PhysicalDeviceVulkan11Features::default();
        let mut v12 = vk::PhysicalDeviceVulkan12Features::default();
        let mut v13 = vk::PhysicalDeviceVulkan13Features::default();
        let mut mesh = vk::PhysicalDeviceMeshShaderFeaturesEXT::default();
        let mut image_int64 = vk::PhysicalDeviceShaderImageAtomicInt64FeaturesEXT::default();
        let core = {
            let mut f2 = vk::PhysicalDeviceFeatures2::default()
                .push_next(&mut v11)
                .push_next(&mut v12)
                .push_next(&mut v13);
            if exts.mesh_shader {
                f2 = f2.push_next(&mut mesh);
            }
            if exts.image_int64 {
                f2 = f2.push_next(&mut image_int64);
            }
            unsafe { instance.get_physical_device_features2(physical, &mut f2) };
            f2.features
        };
        let null = std::ptr::null_mut();
        Features {
            core,
            v11: vk::PhysicalDeviceVulkan11Features {
                p_next: null,
                ..v11
            },
            v12: vk::PhysicalDeviceVulkan12Features {
                p_next: null,
                ..v12
            },
            v13: vk::PhysicalDeviceVulkan13Features {
                p_next: null,
                ..v13
            },
            mesh: vk::PhysicalDeviceMeshShaderFeaturesEXT {
                p_next: null,
                ..mesh
            },
            image_int64: vk::PhysicalDeviceShaderImageAtomicInt64FeaturesEXT {
                p_next: null,
                ..image_int64
            },
        }
    }
}

/// Optional device extensions the physical device has.
struct Extensions {
    swapchain: bool,
    mesh_shader: bool,
    image_int64: bool,
}

/// Picks a Vulkan 1.3 device with a graphics + compute queue: discrete, then integrated, virtual,
/// CPU. `LUNA_VK_DEVICE=<substring>` keeps only devices whose name contains it (any case).
fn pick_device(instance: &ash::Instance) -> Result<(vk::PhysicalDevice, u32)> {
    let filter = std::env::var("LUNA_VK_DEVICE")
        .ok()
        .map(|s| s.to_lowercase());
    let devices =
        unsafe { instance.enumerate_physical_devices() }.map_err(vk_err("enumerating devices"))?;
    let mut best: Option<(u32, vk::PhysicalDevice, u32)> = None;
    for physical in devices {
        let props = unsafe { instance.get_physical_device_properties(physical) };
        let name = props
            .device_name_as_c_str()
            .map(|n| n.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        if props.api_version < vk::API_VERSION_1_3
            || filter.as_ref().is_some_and(|f| !name.contains(f))
        {
            continue;
        }
        let families = unsafe { instance.get_physical_device_queue_family_properties(physical) };
        let Some(family) = families.iter().position(|q| {
            q.queue_flags
                .contains(vk::QueueFlags::GRAPHICS | vk::QueueFlags::COMPUTE)
        }) else {
            continue;
        };
        let rank = match props.device_type {
            vk::PhysicalDeviceType::DISCRETE_GPU => 0,
            vk::PhysicalDeviceType::INTEGRATED_GPU => 1,
            vk::PhysicalDeviceType::VIRTUAL_GPU => 2,
            vk::PhysicalDeviceType::CPU => 3,
            _ => 4,
        };
        if best.is_none_or(|(r, ..)| rank < r) {
            best = Some((rank, physical, family as u32));
        }
    }
    best.map(|(_, p, f)| (p, f)).ok_or(RhiError::NoAdapter)
}

impl VulkanBackend {
    /// Loads the Vulkan loader, picks a device and creates it. `NoAdapter` when there is no loader
    /// or no Vulkan 1.3 device. The Khronos validation layer is used when it is installed; with
    /// `validation` in `LUNA_VK_REQUIRE` (a comma-separated list of what this machine's Vulkan
    /// must have) a machine without the layer gets an error instead of an unvalidated device.
    pub fn new() -> Result<Self> {
        Self::create(true)
    }

    /// For tests, to reach the one-draw-per-block loop on hardware that has multi-draw: as
    /// `new`, with the device's multi-draw-indirect feature left off.
    #[doc(hidden)]
    pub fn new_without_multi_draw() -> Result<Self> {
        Self::create(false)
    }

    fn create(with_multi_draw: bool) -> Result<Self> {
        let _opening = crate::OPENING.lock().unwrap_or_else(|e| e.into_inner());
        let entry = unsafe { ash::Entry::load() }.map_err(|_| RhiError::NoAdapter)?;
        let validation = c"VK_LAYER_KHRONOS_validation";
        let layers: Vec<_> = unsafe { entry.enumerate_instance_layer_properties() }
            .unwrap_or_default()
            .iter()
            .any(|l| l.layer_name_as_c_str() == Ok(validation))
            .then_some(validation.as_ptr())
            .into_iter()
            .collect();
        // Where runs are meant to be validated, one must not pass because the layer went missing.
        let required = std::env::var("LUNA_VK_REQUIRE").unwrap_or_default();
        if layers.is_empty() && required.split(',').any(|w| w.trim() == "validation") {
            return Err(RhiError::Backend(
                "`LUNA_VK_REQUIRE` names `validation`, and the Khronos validation layer is not \
                 installed"
                    .into(),
            ));
        }
        let available = unsafe { entry.enumerate_instance_extension_properties(None) }
            .map_err(vk_err("enumerating instance extensions"))?;
        let has = |n: &CStr| {
            available
                .iter()
                .any(|e| e.extension_name_as_c_str() == Ok(n))
        };
        // Every window-system surface extension present, so any window can get a surface later.
        let wanted = [
            ash::ext::debug_utils::NAME,
            ash::khr::surface::NAME,
            ash::khr::xlib_surface::NAME,
            ash::khr::xcb_surface::NAME,
            ash::khr::wayland_surface::NAME,
            ash::khr::win32_surface::NAME,
            ash::khr::android_surface::NAME,
            ash::ext::metal_surface::NAME,
        ];
        let extensions: Vec<_> = wanted
            .iter()
            .filter(|n| has(n))
            .map(|n| n.as_ptr())
            .collect();
        let app = vk::ApplicationInfo::default()
            .application_name(c"luna-engine")
            .engine_name(c"luna-engine")
            .api_version(vk::API_VERSION_1_3);
        let instance = unsafe {
            entry.create_instance(
                &vk::InstanceCreateInfo::default()
                    .application_info(&app)
                    .enabled_layer_names(&layers)
                    .enabled_extension_names(&extensions),
                None,
            )
        }
        .map_err(|e| match e {
            vk::Result::ERROR_INCOMPATIBLE_DRIVER => RhiError::NoAdapter,
            e => vk_err("creating the instance")(e),
        })?;

        let debug = has(ash::ext::debug_utils::NAME).then(|| {
            use vk::DebugUtilsMessageSeverityFlagsEXT as S;
            use vk::DebugUtilsMessageTypeFlagsEXT as T;
            let utils = ash::ext::debug_utils::Instance::new(&entry, &instance);
            let info = vk::DebugUtilsMessengerCreateInfoEXT::default()
                .message_severity(S::ERROR | S::WARNING | S::INFO)
                .message_type(T::GENERAL | T::VALIDATION | T::PERFORMANCE)
                .pfn_user_callback(Some(on_debug_message));
            let messenger =
                unsafe { utils.create_debug_utils_messenger(&info, None) }.unwrap_or_default();
            (utils, messenger)
        });
        let surface_fn = has(ash::khr::surface::NAME)
            .then(|| ash::khr::surface::Instance::new(&entry, &instance));

        // From here on a failure must still destroy the instance.
        let destroy_instance = |e: RhiError| {
            unsafe {
                if let Some((utils, messenger)) = &debug {
                    utils.destroy_debug_utils_messenger(*messenger, None);
                }
                instance.destroy_instance(None);
            }
            e
        };
        let (physical, queue_family) = pick_device(&instance).map_err(destroy_instance)?;

        let device_exts = unsafe { instance.enumerate_device_extension_properties(physical) }
            .map_err(vk_err("enumerating device extensions"))
            .map_err(destroy_instance)?;
        let has = |n: &CStr| {
            device_exts
                .iter()
                .any(|e| e.extension_name_as_c_str() == Ok(n))
        };
        let exts = Extensions {
            swapchain: has(ash::khr::swapchain::NAME),
            mesh_shader: has(ash::ext::mesh_shader::NAME),
            image_int64: has(ash::ext::shader_image_atomic_int64::NAME),
        };
        let mut found = Features::query(&instance, physical, &exts);
        if !with_multi_draw {
            found.core.multi_draw_indirect = vk::FALSE;
        }
        let multi_draw = (found.core.multi_draw_indirect == vk::TRUE).then(|| {
            let props = unsafe { instance.get_physical_device_properties(physical) };
            props.limits.max_draw_indirect_count
        });

        // Enable everything the device has, except buffer robustness (shaders bounds-check
        // buffers instead) and mesh/int64-image sub-features that need extensions not enabled
        // here. Image robustness is a Vulkan 1.3 requirement and covers image loads.
        let mut core = found.core;
        core.robust_buffer_access = vk::FALSE;
        let mut v11 = found.v11;
        let mut v12 = found.v12;
        v12.buffer_device_address_capture_replay = vk::FALSE;
        v12.buffer_device_address_multi_device = vk::FALSE;
        let mut v13 = found.v13;
        let mut mesh = vk::PhysicalDeviceMeshShaderFeaturesEXT::default()
            .mesh_shader(found.mesh.mesh_shader == vk::TRUE)
            .task_shader(found.mesh.task_shader == vk::TRUE);
        let mut image_int64 = vk::PhysicalDeviceShaderImageAtomicInt64FeaturesEXT::default()
            .shader_image_int64_atomics(found.image_int64.shader_image_int64_atomics == vk::TRUE);
        let mut names = vec![];
        let mut features = vk::PhysicalDeviceFeatures2::default()
            .features(core)
            .push_next(&mut v11)
            .push_next(&mut v12)
            .push_next(&mut v13);
        if exts.swapchain {
            names.push(ash::khr::swapchain::NAME.as_ptr());
        }
        if exts.mesh_shader && found.mesh.mesh_shader == vk::TRUE {
            names.push(ash::ext::mesh_shader::NAME.as_ptr());
            features = features.push_next(&mut mesh);
        }
        if exts.image_int64 && found.image_int64.shader_image_int64_atomics == vk::TRUE {
            names.push(ash::ext::shader_image_atomic_int64::NAME.as_ptr());
            features = features.push_next(&mut image_int64);
        }
        let priorities = [1.0];
        let queues = [vk::DeviceQueueCreateInfo::default()
            .queue_family_index(queue_family)
            .queue_priorities(&priorities)];
        let device = unsafe {
            instance.create_device(
                physical,
                &vk::DeviceCreateInfo::default()
                    .queue_create_infos(&queues)
                    .enabled_extension_names(&names)
                    .push_next(&mut features),
                None,
            )
        }
        .map_err(vk_err("creating the device"))
        .map_err(destroy_instance)?;

        let caps = Self::capabilities_of(&instance, physical, queue_family, &found);
        let naga_caps = {
            use naga::valid::Capabilities as N;
            let on = |b: vk::Bool32| b == vk::TRUE;
            let mut n = N::EARLY_DEPTH_TEST | N::SUBGROUP | N::SUBGROUP_BARRIER;
            n.set(N::SHADER_INT64, on(found.core.shader_int64));
            n.set(N::SHADER_INT16, on(found.core.shader_int16));
            n.set(N::FLOAT64, on(found.core.shader_float64));
            n.set(N::CLIP_DISTANCES, on(found.core.shader_clip_distance));
            n.set(N::CUBE_ARRAY_TEXTURES, on(found.core.image_cube_array));
            n.set(
                N::SHADER_INT64_ATOMIC_MIN_MAX | N::SHADER_INT64_ATOMIC_ALL_OPS,
                caps.int64_atomics == Int64Atomics::All,
            );
            n.set(N::TEXTURE_INT64_ATOMIC, caps.image_int64_atomics);
            n.set(N::SHADER_FLOAT16, caps.shader_f16);
            n.set(
                N::TEXTURE_AND_SAMPLER_BINDING_ARRAY
                    | N::STORAGE_TEXTURE_BINDING_ARRAY
                    | N::STORAGE_BUFFER_BINDING_ARRAY
                    | N::TEXTURE_AND_SAMPLER_BINDING_ARRAY_NON_UNIFORM_INDEXING
                    | N::STORAGE_BUFFER_BINDING_ARRAY_NON_UNIFORM_INDEXING,
                caps.bindless,
            );
            n.set(
                N::STORAGE_TEXTURE_BINDING_ARRAY_NON_UNIFORM_INDEXING,
                caps.bindless && on(found.v12.shader_storage_image_array_non_uniform_indexing),
            );
            n
        };

        let queue = unsafe { device.get_device_queue(queue_family, 0) };
        let swapchain_fn = exts
            .swapchain
            .then(|| ash::khr::swapchain::Device::new(&instance, &device));
        // From here on `Drop` cleans up after a failure; destroying null handles is a no-op.
        let mut backend = VulkanBackend {
            caps,
            multi_draw,
            naga_caps,
            entry,
            instance,
            debug,
            surface_fn,
            physical,
            device,
            swapchain_fn,
            queue,
            queue_family,
            allocator: None,
            command_pool: vk::CommandPool::null(),
            descriptor_pools: Vec::new(),
            timeline: vk::Semaphore::null(),
            submitted: 0,
            frame_ends: Default::default(),
            upload: None,
            upload_writes: Vec::new(),
            staging: None,
            pending: Vec::new(),
            garbage: Vec::new(),
            reads: Vec::new(),
            waits: Vec::new(),
            buffers: Pool::new("buffer"),
            textures: Pool::new("texture"),
            views: Pool::new("texture view"),
            samplers: Pool::new("sampler"),
            shaders: Pool::new("shader"),
            bind_group_layouts: Pool::new("bind group layout"),
            pipeline_layouts: Pool::new("pipeline layout"),
            bind_groups: Pool::new("bind group"),
            compute_pipelines: Pool::new("compute pipeline"),
            render_pipelines: Pool::new("render pipeline"),
            query_sets: Pool::new("query set"),
            surfaces: Pool::new("surface"),
        };
        let d = &backend.device;
        backend.command_pool = unsafe {
            d.create_command_pool(
                &vk::CommandPoolCreateInfo::default()
                    .queue_family_index(queue_family)
                    .flags(vk::CommandPoolCreateFlags::TRANSIENT),
                None,
            )
        }
        .map_err(vk_err("creating a command pool"))?;
        let mut timeline_info = vk::SemaphoreTypeCreateInfo::default()
            .semaphore_type(vk::SemaphoreType::TIMELINE)
            .initial_value(0);
        backend.timeline = unsafe {
            d.create_semaphore(
                &vk::SemaphoreCreateInfo::default().push_next(&mut timeline_info),
                None,
            )
        }
        .map_err(vk_err("creating the timeline semaphore"))?;
        backend.allocator = Some(
            Allocator::new(&AllocatorCreateDesc {
                instance: backend.instance.clone(),
                device: backend.device.clone(),
                physical_device: physical,
                debug_settings: Default::default(),
                buffer_device_address: false,
                allocation_sizes: Default::default(),
            })
            .map_err(|e| RhiError::Backend(e.to_string()))?,
        );
        Ok(backend)
    }

    /// Raw Vulkan feature bits and limits of the device, as enabled at creation.
    fn capabilities_of(
        instance: &ash::Instance,
        physical: vk::PhysicalDevice,
        queue_family: u32,
        f: &Features,
    ) -> Capabilities {
        let on = |b: vk::Bool32| b == vk::TRUE;
        let mut v12 = vk::PhysicalDeviceVulkan12Properties::default();
        let mut v13 = vk::PhysicalDeviceVulkan13Properties::default();
        let props = {
            let mut p2 = vk::PhysicalDeviceProperties2::default()
                .push_next(&mut v12)
                .push_next(&mut v13);
            unsafe { instance.get_physical_device_properties2(physical, &mut p2) };
            p2.properties
        };
        let families = unsafe { instance.get_physical_device_queue_family_properties(physical) };
        let l = props.limits;
        let timestamps = families[queue_family as usize].timestamp_valid_bits > 0
            && on(l.timestamp_compute_and_graphics);
        let bindless = Self::has_bindless(f);
        let array_limit = |n: u32| if bindless { n } else { 0 };
        Capabilities {
            draw_indirect_count: on(f.v12.draw_indirect_count),
            indirect_first_instance: on(f.core.draw_indirect_first_instance),
            immediate_size: l.max_push_constants_size,
            bindless,
            subgroups: Some(SubgroupSize {
                min: v13.min_subgroup_size,
                max: v13.max_subgroup_size,
            }),
            int64_atomics: if on(f.v12.shader_buffer_int64_atomics) {
                Int64Atomics::All
            } else {
                Int64Atomics::None
            },
            shared_int64_atomics: on(f.v12.shader_shared_int64_atomics),
            image_int64_atomics: on(f.image_int64.shader_image_int64_atomics),
            mesh_shader: on(f.mesh.mesh_shader),
            timestamps: if timestamps {
                Timestamps::Anywhere
            } else {
                Timestamps::None
            },
            timestamp_period_ns: l.timestamp_period,
            async_compute: families.iter().any(|q| {
                q.queue_flags.contains(vk::QueueFlags::COMPUTE)
                    && !q.queue_flags.contains(vk::QueueFlags::GRAPHICS)
            }),
            shader_f16: on(f.v12.shader_float16) && on(f.v11.storage_buffer16_bit_access),
            limits: Limits {
                max_bind_groups: l.max_bound_descriptor_sets,
                max_buffer_size: v13.max_buffer_size,
                max_storage_buffer_binding_size: l.max_storage_buffer_range as u64,
                max_storage_buffers_per_stage: l.max_per_stage_descriptor_storage_buffers,
                max_compute_workgroup_storage_size: l.max_compute_shared_memory_size,
                max_compute_invocations_per_workgroup: l.max_compute_work_group_invocations,
                max_compute_workgroups_per_dimension: *l
                    .max_compute_work_group_count
                    .iter()
                    .min()
                    .unwrap(),
                max_texture_dimension_2d: l.max_image_dimension2_d,
                max_color_attachments: l.max_color_attachments,
                max_binding_array_elements: array_limit(
                    v12.max_per_stage_descriptor_update_after_bind_storage_buffers
                        .min(v12.max_per_stage_descriptor_update_after_bind_sampled_images)
                        .min(v12.max_per_stage_descriptor_update_after_bind_storage_images)
                        .min(v12.max_per_stage_update_after_bind_resources),
                ),
                max_binding_array_sampler_elements: array_limit(
                    v12.max_per_stage_descriptor_update_after_bind_samplers,
                ),
            },
            ..Capabilities::baseline(
                BackendKind::Vulkan,
                &props
                    .device_name_as_c_str()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default(),
            )
        }
    }

    /// The descriptor indexing features `Capabilities::bindless` stands for.
    fn has_bindless(f: &Features) -> bool {
        let on = |b: vk::Bool32| b == vk::TRUE;
        let v = &f.v12;
        on(v.runtime_descriptor_array)
            && on(v.descriptor_binding_partially_bound)
            && on(v.descriptor_binding_update_unused_while_pending)
            && on(v.descriptor_binding_sampled_image_update_after_bind)
            && on(v.descriptor_binding_storage_image_update_after_bind)
            && on(v.descriptor_binding_storage_buffer_update_after_bind)
            && on(v.shader_sampled_image_array_non_uniform_indexing)
            && on(v.shader_storage_buffer_array_non_uniform_indexing)
    }

    fn allocate(
        &mut self,
        requirements: vk::MemoryRequirements,
        location: MemoryLocation,
        linear: bool,
    ) -> Result<Allocation> {
        self.allocator
            .as_mut()
            .unwrap()
            .allocate(&AllocationCreateDesc {
                name: "luna-rhi",
                requirements,
                location,
                linear,
                allocation_scheme: AllocationScheme::GpuAllocatorManaged,
            })
            .map_err(|e| RhiError::Backend(e.to_string()))
    }

    fn raw_buffer(
        &mut self,
        size: u64,
        usage: vk::BufferUsageFlags,
        location: MemoryLocation,
    ) -> Result<(vk::Buffer, Allocation)> {
        let raw = unsafe {
            self.device.create_buffer(
                &vk::BufferCreateInfo::default()
                    .size(size.max(4))
                    .usage(usage)
                    .sharing_mode(vk::SharingMode::EXCLUSIVE),
                None,
            )
        }
        .map_err(vk_err("creating a buffer"))?;
        let requirements = unsafe { self.device.get_buffer_memory_requirements(raw) };
        let bound = self
            .allocate(requirements, location, true)
            .and_then(|alloc| {
                unsafe {
                    self.device
                        .bind_buffer_memory(raw, alloc.memory(), alloc.offset())
                }
                .map_err(vk_err("binding buffer memory"))
                .map(|()| alloc)
            });
        match bound {
            Ok(alloc) => Ok((raw, alloc)),
            Err(e) => {
                unsafe { self.device.destroy_buffer(raw, None) };
                Err(e)
            }
        }
    }

    /// A begun one-time command buffer.
    fn begin_commands(&self) -> Result<vk::CommandBuffer> {
        let cb = unsafe {
            self.device.allocate_command_buffers(
                &vk::CommandBufferAllocateInfo::default()
                    .command_pool(self.command_pool)
                    .level(vk::CommandBufferLevel::PRIMARY)
                    .command_buffer_count(1),
            )
        }
        .map_err(vk_err("allocating a command buffer"))?[0];
        unsafe {
            self.device.begin_command_buffer(
                cb,
                &vk::CommandBufferBeginInfo::default()
                    .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT),
            )
        }
        .map_err(vk_err("beginning a command buffer"))?;
        Ok(cb)
    }

    fn upload_commands(&mut self) -> Result<vk::CommandBuffer> {
        if let Some(cb) = self.upload {
            return Ok(cb);
        }
        let cb = self.begin_commands()?;
        // Earlier submissions may still read or write what these copies overwrite.
        let barrier = [vk::MemoryBarrier2::default()
            .src_stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)
            .src_access_mask(vk::AccessFlags2::MEMORY_READ | vk::AccessFlags2::MEMORY_WRITE)
            .dst_stage_mask(vk::PipelineStageFlags2::ALL_TRANSFER)
            .dst_access_mask(vk::AccessFlags2::TRANSFER_WRITE)];
        unsafe {
            self.device
                .cmd_pipeline_barrier2(cb, &vk::DependencyInfo::default().memory_barriers(&barrier))
        };
        self.upload = Some(cb);
        self.upload_writes.clear();
        Ok(cb)
    }

    /// Submits pending uploads, then `cb`, signalling `signal` (a binary semaphore) when given.
    /// Returns the timeline value that marks completion.
    fn flush(
        &mut self,
        cb: Option<vk::CommandBuffer>,
        signal: Option<vk::Semaphore>,
    ) -> Result<u64> {
        let mut cbs = Vec::new();
        if let Some(upload) = self.upload.take() {
            // Host writes become visible to everything after them.
            let barrier = [vk::MemoryBarrier2::default()
                .src_stage_mask(vk::PipelineStageFlags2::ALL_TRANSFER)
                .src_access_mask(vk::AccessFlags2::TRANSFER_WRITE)
                .dst_stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)
                .dst_access_mask(vk::AccessFlags2::MEMORY_READ | vk::AccessFlags2::MEMORY_WRITE)];
            unsafe {
                self.device.cmd_pipeline_barrier2(
                    upload,
                    &vk::DependencyInfo::default().memory_barriers(&barrier),
                );
                self.device.end_command_buffer(upload)
            }
            .map_err(vk_err("ending the upload command buffer"))?;
            cbs.push(upload);
        }
        cbs.extend(cb);
        let value = self.submitted + 1;
        let cb_infos: Vec<_> = cbs
            .iter()
            .map(|&cb| vk::CommandBufferSubmitInfo::default().command_buffer(cb))
            .collect();
        let waits: Vec<_> = self
            .waits
            .drain(..)
            .map(|s| {
                vk::SemaphoreSubmitInfo::default()
                    .semaphore(s)
                    .stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)
            })
            .collect();
        let mut signals = vec![
            vk::SemaphoreSubmitInfo::default()
                .semaphore(self.timeline)
                .value(value)
                .stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS),
        ];
        signals.extend(signal.map(|s| {
            vk::SemaphoreSubmitInfo::default()
                .semaphore(s)
                .stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)
        }));
        let submit = vk::SubmitInfo2::default()
            .command_buffer_infos(&cb_infos)
            .wait_semaphore_infos(&waits)
            .signal_semaphore_infos(&signals);
        unsafe {
            self.device
                .queue_submit2(self.queue, &[submit], vk::Fence::null())
        }
        .map_err(vk_err("submitting"))?;
        self.submitted = value;
        if let Some(staging) = &mut self.staging {
            staging.ring.submitted(value);
        }
        self.garbage.extend(
            cbs.into_iter()
                .map(|cb| (value, Garbage::CommandBuffer(cb))),
        );
        self.garbage
            .extend(self.pending.drain(..).map(|g| (value, g)));
        Ok(value)
    }

    /// Submits a copy of `size` bytes of `buffer` from `offset` into a new host-visible
    /// staging buffer after all submitted work; returns the timeline value that marks it done.
    fn copy_to_staging(
        &mut self,
        buffer: BufferHandle,
        offset: u64,
        size: u64,
    ) -> Result<(u64, vk::Buffer, Allocation)> {
        let src = self.buffer_range(buffer, offset, size, BufferUsage::COPY_SRC)?;
        let (staging, alloc) = self.raw_buffer(
            size,
            vk::BufferUsageFlags::TRANSFER_DST,
            MemoryLocation::GpuToCpu,
        )?;
        let copied = self.begin_commands().and_then(|cb| {
            let before = [vk::MemoryBarrier2::default()
                .src_stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)
                .src_access_mask(vk::AccessFlags2::MEMORY_WRITE)
                .dst_stage_mask(vk::PipelineStageFlags2::ALL_TRANSFER)
                .dst_access_mask(vk::AccessFlags2::TRANSFER_READ)];
            let after = [vk::MemoryBarrier2::default()
                .src_stage_mask(vk::PipelineStageFlags2::ALL_TRANSFER)
                .src_access_mask(vk::AccessFlags2::TRANSFER_WRITE)
                .dst_stage_mask(vk::PipelineStageFlags2::HOST)
                .dst_access_mask(vk::AccessFlags2::HOST_READ)];
            unsafe {
                self.device.cmd_pipeline_barrier2(
                    cb,
                    &vk::DependencyInfo::default().memory_barriers(&before),
                );
                self.device.cmd_copy_buffer(
                    cb,
                    src,
                    staging,
                    &[vk::BufferCopy {
                        src_offset: offset,
                        dst_offset: 0,
                        size,
                    }],
                );
                self.device.cmd_pipeline_barrier2(
                    cb,
                    &vk::DependencyInfo::default().memory_barriers(&after),
                );
                self.device.end_command_buffer(cb)
            }
            .map_err(vk_err("recording a readback"))?;
            self.flush(Some(cb), None)
        });
        match copied {
            Ok(value) => Ok((value, staging, alloc)),
            Err(e) => {
                self.destroy_now(Garbage::Buffer(staging, alloc));
                Err(e)
            }
        }
    }

    fn wait(&mut self, value: u64) -> Result<()> {
        let semaphores = [self.timeline];
        let values = [value];
        unsafe {
            self.device.wait_semaphores(
                &vk::SemaphoreWaitInfo::default()
                    .semaphores(&semaphores)
                    .values(&values),
                u64::MAX,
            )
        }
        .map_err(vk_err("waiting for the GPU"))?;
        self.retire()
    }

    /// Destroys garbage whose submissions have completed.
    fn retire(&mut self) -> Result<()> {
        let done = unsafe { self.device.get_semaphore_counter_value(self.timeline) }
            .map_err(vk_err("reading the timeline"))?;
        let (ready, later): (Vec<_>, Vec<_>) = std::mem::take(&mut self.garbage)
            .into_iter()
            .partition(|(v, _)| *v <= done);
        self.garbage = later;
        for (_, g) in ready {
            self.destroy_now(g);
        }
        if let Some(staging) = &mut self.staging {
            staging.ring.release(done);
        }
        Ok(())
    }

    /// Copies `data` into host-visible memory that the next submission reads; returns that
    /// buffer and the offset of the bytes in it.
    fn stage(&mut self, data: &[u8]) -> Result<(vk::Buffer, u64)> {
        if self.staging.is_none() {
            let (raw, alloc) = self.raw_buffer(
                STAGING_RING_SIZE,
                vk::BufferUsageFlags::TRANSFER_SRC,
                MemoryLocation::CpuToGpu,
            )?;
            self.staging = Some(Staging {
                raw,
                alloc,
                ring: staging::Ring::new(STAGING_RING_SIZE),
            });
        }
        let len = data.len() as u64;
        let mut at = self.staging.as_mut().unwrap().ring.alloc(len);
        if at.is_none() {
            self.retire()?;
            at = self.staging.as_mut().unwrap().ring.alloc(len);
        }
        if let Some(at) = at {
            let staging = self.staging.as_mut().unwrap();
            staging.alloc.mapped_slice_mut().unwrap()[at as usize..][..data.len()]
                .copy_from_slice(data);
            return Ok((staging.raw, at));
        }
        let (raw, mut alloc) = self.raw_buffer(
            len,
            vk::BufferUsageFlags::TRANSFER_SRC,
            MemoryLocation::CpuToGpu,
        )?;
        alloc.mapped_slice_mut().unwrap()[..data.len()].copy_from_slice(data);
        self.pending.push(Garbage::Buffer(raw, alloc));
        Ok((raw, 0))
    }

    /// Frees `g` after all work recorded so far, including pending uploads, has completed.
    fn defer(&mut self, g: Garbage) {
        if self.upload.is_some() {
            self.pending.push(g);
        } else {
            self.garbage.push((self.submitted, g));
        }
    }

    fn destroy_now(&mut self, g: Garbage) {
        let d = &self.device;
        let allocator = self.allocator.as_mut().unwrap();
        // Freeing only fails for allocations this allocator did not make.
        unsafe {
            match g {
                Garbage::Buffer(b, a) => {
                    d.destroy_buffer(b, None);
                    let _ = allocator.free(a);
                }
                Garbage::Image(i, a) => {
                    d.destroy_image(i, None);
                    let _ = allocator.free(a);
                }
                Garbage::View(v) => d.destroy_image_view(v, None),
                Garbage::Sampler(s) => d.destroy_sampler(s, None),
                Garbage::Set(pool, set) => {
                    let _ = d.free_descriptor_sets(pool, &[set]);
                }
                Garbage::Pipeline(p) => {
                    d.destroy_pipeline(p.raw, None);
                    d.destroy_pipeline_layout(p.layout, None);
                }
                Garbage::QueryPool(q) => d.destroy_query_pool(q, None),
                Garbage::CommandBuffer(cb) => d.free_command_buffers(self.command_pool, &[cb]),
            }
        }
    }

    fn buffer_range(
        &self,
        buffer: BufferHandle,
        offset: u64,
        size: u64,
        usage: BufferUsage,
    ) -> Result<vk::Buffer> {
        let b = self.buffers.get(buffer.0)?;
        if !b.usage.contains(usage) {
            return Err(invalid(format!("buffer lacks usage {usage:?}")));
        }
        if !offset.is_multiple_of(4) || !size.is_multiple_of(4) {
            return Err(invalid("buffer offset and size must be multiples of 4"));
        }
        match offset.checked_add(size) {
            Some(end) if end <= b.size => Ok(b.raw),
            _ => Err(invalid(format!(
                "range {offset}+{size} is outside a {}-byte buffer",
                b.size
            ))),
        }
    }

    fn set_layouts(&self, layout: PipelineLayoutHandle) -> Result<Vec<vk::DescriptorSetLayout>> {
        self.pipeline_layouts
            .get(layout.0)?
            .iter()
            .map(|g| self.bind_group_layouts.get(g.0).map(|l| l.raw))
            .collect()
    }

    fn shader_stage(
        &self,
        entry: &ShaderEntry,
        stage: naga::ShaderStage,
    ) -> Result<(vk::ShaderModule, CString)> {
        let shader = self.shaders.get(entry.shader.0)?;
        if !shader
            .entries
            .iter()
            .any(|(n, s)| *n == entry.entry && *s == stage)
        {
            return Err(invalid(format!(
                "shader has no {stage:?} entry point named {:?}",
                entry.entry
            )));
        }
        let name = CString::new(entry.entry.as_str())
            .map_err(|_| invalid("entry point name contains a NUL byte"))?;
        Ok((shader.raw, name))
    }

    /// A pipeline layout of its own for one pipeline, so destroying the RHI pipeline layout or
    /// bind group layouts never invalidates a pipeline.
    fn raw_pipeline_layout(
        &self,
        layout: PipelineLayoutHandle,
    ) -> Result<(vk::PipelineLayout, u32)> {
        let sets = self.set_layouts(layout)?;
        let raw = unsafe {
            self.device.create_pipeline_layout(
                &vk::PipelineLayoutCreateInfo::default().set_layouts(&sets),
                None,
            )
        }
        .map_err(vk_err("creating a pipeline layout"))?;
        Ok((raw, sets.len() as u32))
    }

    fn new_descriptor_pool(
        &mut self,
        entries: &[BindGroupLayoutEntry],
    ) -> Result<vk::DescriptorPool> {
        let arrays = entries.iter().any(|e| e.count.is_some());
        let (sets, flags) = if arrays {
            (
                ARRAY_SETS_PER_POOL,
                vk::DescriptorPoolCreateFlags::FREE_DESCRIPTOR_SET
                    | vk::DescriptorPoolCreateFlags::UPDATE_AFTER_BIND,
            )
        } else {
            (
                SETS_PER_POOL,
                vk::DescriptorPoolCreateFlags::FREE_DESCRIPTOR_SET,
            )
        };
        let mut sizes: Vec<vk::DescriptorPoolSize> = Vec::new();
        for e in entries {
            let ty = conv::descriptor_type(e.kind);
            let count = sets * e.count.map_or(1, |n| n.get());
            match sizes.iter_mut().find(|s| s.ty == ty) {
                Some(s) => s.descriptor_count += count,
                None => sizes.push(vk::DescriptorPoolSize {
                    ty,
                    descriptor_count: count,
                }),
            }
        }
        if sizes.is_empty() {
            // Empty layouts still need a valid pool.
            sizes.push(vk::DescriptorPoolSize {
                ty: vk::DescriptorType::SAMPLER,
                descriptor_count: 1,
            });
        }
        let pool = unsafe {
            self.device.create_descriptor_pool(
                &vk::DescriptorPoolCreateInfo::default()
                    .flags(flags)
                    .max_sets(sets)
                    .pool_sizes(&sizes),
                None,
            )
        }
        .map_err(vk_err("creating a descriptor pool"))?;
        self.descriptor_pools.push(pool);
        Ok(pool)
    }

    /// The descriptor write of `resource` into slots `first..` of `entry`'s binding, after
    /// checking its handles and buffer ranges. The resource kind was validated against `entry`.
    fn write(
        &self,
        entry: &BindGroupLayoutEntry,
        first: u32,
        resource: &BindingResource,
    ) -> Result<Write> {
        let buffer = |b: BufferHandle, offset: u64, size: Option<u64>| {
            let found = self.buffers.get(b.0)?;
            let range = size.unwrap_or(found.size.saturating_sub(offset));
            if offset.checked_add(range).is_none_or(|end| end > found.size) {
                return Err(invalid(format!(
                    "binding {} is outside its buffer",
                    entry.binding
                )));
            }
            Ok(vk::DescriptorBufferInfo {
                buffer: found.raw,
                offset,
                range,
            })
        };
        let image_layout = if matches!(entry.kind, BindingKind::StorageTexture { .. }) {
            vk::ImageLayout::GENERAL
        } else {
            vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL
        };
        let view = |v: &TextureViewHandle| {
            Ok(vk::DescriptorImageInfo {
                sampler: vk::Sampler::null(),
                image_view: self.views.get(v.0)?.raw,
                image_layout,
            })
        };
        let sampler = |s: &SamplerHandle| {
            Ok(vk::DescriptorImageInfo {
                sampler: *self.samplers.get(s.0)?,
                ..Default::default()
            })
        };
        let infos = match resource {
            &BindingResource::Buffer {
                buffer: b,
                offset,
                size,
            } => Infos::Buffers(vec![buffer(b, offset, size)?]),
            BindingResource::BufferArray(a) => Infos::Buffers(
                a.iter()
                    .map(|b| buffer(b.buffer, b.offset, b.size))
                    .collect::<Result<_>>()?,
            ),
            BindingResource::TextureView(v) => Infos::Images(vec![view(v)?]),
            BindingResource::TextureViewArray(a) => {
                Infos::Images(a.iter().map(view).collect::<Result<_>>()?)
            }
            BindingResource::Sampler(s) => Infos::Images(vec![sampler(s)?]),
            BindingResource::SamplerArray(a) => {
                Infos::Images(a.iter().map(sampler).collect::<Result<_>>()?)
            }
        };
        Ok(Write {
            binding: entry.binding,
            first,
            ty: conv::descriptor_type(entry.kind),
            infos,
        })
    }

    fn update_set(&self, set: vk::DescriptorSet, writes: &[Write]) {
        let raw: Vec<_> = writes
            .iter()
            .filter_map(|w| {
                let raw = vk::WriteDescriptorSet::default()
                    .dst_set(set)
                    .dst_binding(w.binding)
                    .dst_array_element(w.first)
                    .descriptor_type(w.ty);
                // Empty arrays bind nothing; Vulkan rejects zero-descriptor writes.
                match &w.infos {
                    Infos::Buffers(b) if !b.is_empty() => Some(raw.buffer_info(b)),
                    Infos::Images(i) if !i.is_empty() => Some(raw.image_info(i)),
                    _ => None,
                }
            })
            .collect();
        unsafe { self.device.update_descriptor_sets(&raw, &[]) };
    }

    fn image_view(
        &self,
        texture: TextureHandle,
        dimension: ViewDimension,
        range: TextureRange,
    ) -> Result<View> {
        let t = self.textures.get(texture.0)?;
        let range = t.resolve(range)?;
        let raw = unsafe {
            self.device.create_image_view(
                &vk::ImageViewCreateInfo::default()
                    .image(t.raw)
                    .view_type(conv::view_type(dimension))
                    .format(conv::format(t.desc.format))
                    .subresource_range(vk::ImageSubresourceRange {
                        aspect_mask: conv::aspect(t.desc.format),
                        base_mip_level: range.base_mip,
                        level_count: range.mip_count,
                        base_array_layer: range.base_layer,
                        layer_count: range.layer_count,
                    }),
                None,
            )
        }
        .map_err(vk_err("creating a texture view"))?;
        Ok(View {
            raw,
            texture,
            format: t.desc.format,
            range,
            extent: vk::Extent2D {
                width: (t.desc.width >> range.base_mip).max(1),
                height: (t.desc.height >> range.base_mip).max(1),
            },
        })
    }

    fn surface_mut(&mut self, surface: SurfaceHandle) -> Result<&mut Surface> {
        self.surfaces.get_mut(surface.0)
    }

    fn destroy_swapchain(&self, s: &Surface) {
        unsafe {
            for &sem in &s.present_semaphores {
                self.device.destroy_semaphore(sem, None);
            }
            if let Some(f) = &self.swapchain_fn {
                f.destroy_swapchain(s.swapchain, None);
            }
        }
    }

    /// Removes the frame's texture and view handles; the image belongs to the swapchain.
    fn release_frame(&mut self, frame: SurfaceFrame) {
        if let Ok(view) = self.views.remove(frame.view.0) {
            self.defer(Garbage::View(view.raw));
        }
        let _ = self.textures.remove(frame.texture.0);
    }
}

impl Backend for VulkanBackend {
    fn capabilities(&self) -> &Capabilities {
        &self.caps
    }

    fn create_buffer(&mut self, desc: &BufferDesc) -> Result<BufferHandle> {
        let (raw, alloc) = self.raw_buffer(
            desc.size,
            conv::buffer_usage(desc.usage),
            MemoryLocation::GpuOnly,
        )?;
        Ok(BufferHandle(self.buffers.insert(Buffer {
            raw,
            alloc,
            size: desc.size,
            usage: desc.usage,
        })))
    }

    fn create_texture(&mut self, desc: &TextureDesc) -> Result<TextureHandle> {
        validate::check_texture(&self.caps, desc)?;
        let (image_type, depth, layers) = match desc.dimension {
            TextureDimension::D2 => (vk::ImageType::TYPE_2D, 1, desc.depth_or_layers),
            TextureDimension::D3 => (vk::ImageType::TYPE_3D, desc.depth_or_layers, 1),
        };
        let flags =
            if image_type == vk::ImageType::TYPE_2D && layers >= 6 && desc.width == desc.height {
                vk::ImageCreateFlags::CUBE_COMPATIBLE
            } else {
                vk::ImageCreateFlags::empty()
            };
        let raw = unsafe {
            self.device.create_image(
                &vk::ImageCreateInfo::default()
                    .flags(flags)
                    .image_type(image_type)
                    .format(conv::format(desc.format))
                    .extent(vk::Extent3D {
                        width: desc.width,
                        height: desc.height,
                        depth,
                    })
                    .mip_levels(desc.mip_count)
                    .array_layers(layers)
                    .samples(vk::SampleCountFlags::TYPE_1)
                    .tiling(vk::ImageTiling::OPTIMAL)
                    .usage(conv::texture_usage(desc.usage, desc.format))
                    .sharing_mode(vk::SharingMode::EXCLUSIVE)
                    .initial_layout(vk::ImageLayout::UNDEFINED),
                None,
            )
        }
        .map_err(vk_err("creating a texture"))?;
        let requirements = unsafe { self.device.get_image_memory_requirements(raw) };
        let bound = self
            .allocate(requirements, MemoryLocation::GpuOnly, false)
            .and_then(|alloc| {
                unsafe {
                    self.device
                        .bind_image_memory(raw, alloc.memory(), alloc.offset())
                }
                .map_err(vk_err("binding texture memory"))
                .map(|()| alloc)
            });
        let alloc = match bound {
            Ok(a) => a,
            Err(e) => {
                unsafe { self.device.destroy_image(raw, None) };
                return Err(e);
            }
        };
        Ok(TextureHandle(self.textures.insert(Texture {
            raw,
            alloc: Some(alloc),
            desc: *desc,
            layouts: vec![vk::ImageLayout::UNDEFINED; (desc.mip_count * layers) as usize],
        })))
    }

    fn create_texture_view(&mut self, desc: &TextureViewDesc) -> Result<TextureViewHandle> {
        let view = self.image_view(desc.texture, desc.dimension, desc.range)?;
        Ok(TextureViewHandle(self.views.insert(view)))
    }

    fn create_sampler(&mut self, desc: &SamplerDesc) -> Result<SamplerHandle> {
        let address = conv::address(desc.address_mode);
        let raw = unsafe {
            self.device.create_sampler(
                &vk::SamplerCreateInfo::default()
                    .mag_filter(conv::filter(desc.mag_filter))
                    .min_filter(conv::filter(desc.min_filter))
                    .mipmap_mode(match desc.mip_filter {
                        Filter::Nearest => vk::SamplerMipmapMode::NEAREST,
                        Filter::Linear => vk::SamplerMipmapMode::LINEAR,
                    })
                    .address_mode_u(address)
                    .address_mode_v(address)
                    .address_mode_w(address)
                    .compare_enable(desc.compare.is_some())
                    .compare_op(desc.compare.map_or(vk::CompareOp::NEVER, conv::compare))
                    .max_lod(vk::LOD_CLAMP_NONE),
                None,
            )
        }
        .map_err(vk_err("creating a sampler"))?;
        Ok(SamplerHandle(self.samplers.insert(raw)))
    }

    fn create_shader(&mut self, wgsl: &str) -> Result<ShaderHandle> {
        use naga::back::spv;
        use naga::proc::{BoundsCheckPolicies, BoundsCheckPolicy};
        let module = naga::front::wgsl::parse_str(wgsl)
            .map_err(|e| RhiError::Backend(e.emit_to_string(wgsl)))?;
        // shortcut: assumes every subgroup stage and operation, true on Vulkan 1.3 desktop drivers.
        let info = naga::valid::Validator::new(naga::valid::ValidationFlags::all(), self.naga_caps)
            .subgroup_stages(naga::valid::ShaderStages::all())
            .subgroup_operations(naga::valid::SubgroupOperationSet::all())
            .validate(&module)
            .map_err(|e| RhiError::Backend(e.emit_to_string(wgsl)))?;
        // SPIR-V 1.3: naga puts ArrayStride on every array type, which 1.4+ forbids on
        // function-local arrays. Buffer and index accesses are clamped in the shader; image
        // loads rely on robustImageAccess.
        let options = spv::Options {
            lang_version: (1, 3),
            flags: spv::WriterFlags::LABEL_VARYINGS | spv::WriterFlags::FORCE_POINT_SIZE,
            bounds_check_policies: BoundsCheckPolicies {
                index: BoundsCheckPolicy::Restrict,
                buffer: BoundsCheckPolicy::Restrict,
                image_load: BoundsCheckPolicy::Unchecked,
                binding_array: BoundsCheckPolicy::Unchecked,
            },
            ..Default::default()
        };
        let words = spv::write_vec(&module, &info, &options, None)
            .map_err(|e| RhiError::Backend(e.to_string()))?;
        let raw = unsafe {
            self.device
                .create_shader_module(&vk::ShaderModuleCreateInfo::default().code(&words), None)
        }
        .map_err(vk_err("creating a shader module"))?;
        let entries = module
            .entry_points
            .iter()
            .map(|e| (e.name.clone(), e.stage))
            .collect();
        Ok(ShaderHandle(self.shaders.insert(Shader { raw, entries })))
    }

    fn create_bind_group_layout(
        &mut self,
        entries: &[BindGroupLayoutEntry],
    ) -> Result<BindGroupLayoutHandle> {
        validate::check_layout(&self.caps, entries)?;
        let bindings: Vec<_> = entries
            .iter()
            .map(|e| {
                vk::DescriptorSetLayoutBinding::default()
                    .binding(e.binding)
                    .descriptor_type(conv::descriptor_type(e.kind))
                    .descriptor_count(e.count.map_or(1, |n| n.get()))
                    .stage_flags(conv::shader_stages(e.visibility))
            })
            .collect();
        let binding_flags: Vec<_> = entries
            .iter()
            .map(|e| match e.count {
                Some(_) => {
                    vk::DescriptorBindingFlags::PARTIALLY_BOUND
                        | vk::DescriptorBindingFlags::UPDATE_AFTER_BIND
                        | vk::DescriptorBindingFlags::UPDATE_UNUSED_WHILE_PENDING
                }
                None => vk::DescriptorBindingFlags::empty(),
            })
            .collect();
        let mut flags_info =
            vk::DescriptorSetLayoutBindingFlagsCreateInfo::default().binding_flags(&binding_flags);
        let mut info = vk::DescriptorSetLayoutCreateInfo::default().bindings(&bindings);
        if entries.iter().any(|e| e.count.is_some()) {
            info = info
                .flags(vk::DescriptorSetLayoutCreateFlags::UPDATE_AFTER_BIND_POOL)
                .push_next(&mut flags_info);
        }
        let raw = unsafe { self.device.create_descriptor_set_layout(&info, None) }
            .map_err(vk_err("creating a bind group layout"))?;
        let pool = match self.new_descriptor_pool(entries) {
            Ok(p) => p,
            Err(e) => {
                unsafe { self.device.destroy_descriptor_set_layout(raw, None) };
                return Err(e);
            }
        };
        Ok(BindGroupLayoutHandle(self.bind_group_layouts.insert(
            BindGroupLayout {
                raw,
                entries: entries.to_vec(),
                pool,
            },
        )))
    }

    fn create_pipeline_layout(
        &mut self,
        groups: &[BindGroupLayoutHandle],
    ) -> Result<PipelineLayoutHandle> {
        for g in groups {
            self.bind_group_layouts.get(g.0)?;
        }
        Ok(PipelineLayoutHandle(
            self.pipeline_layouts.insert(groups.to_vec()),
        ))
    }

    fn create_bind_group(&mut self, desc: &BindGroupDesc) -> Result<BindGroupHandle> {
        let layout = self.bind_group_layouts.get(desc.layout.0)?;
        if desc.entries.len() != layout.entries.len() {
            return Err(invalid(format!(
                "bind group has {} entries, its layout {}",
                desc.entries.len(),
                layout.entries.len()
            )));
        }
        let writes = desc
            .entries
            .iter()
            .map(|e| {
                let entry = validate::check_binding(&layout.entries, e.binding, 0, &e.resource)?;
                self.write(entry, 0, &e.resource)
            })
            .collect::<Result<Vec<_>>>()?;

        let (raw_layout, entries) = (layout.raw, layout.entries.clone());
        let allocate = |pool| unsafe {
            self.device.allocate_descriptor_sets(
                &vk::DescriptorSetAllocateInfo::default()
                    .descriptor_pool(pool)
                    .set_layouts(&[raw_layout]),
            )
        };
        let (set, pool) = match allocate(layout.pool) {
            Ok(sets) => (sets[0], layout.pool),
            Err(vk::Result::ERROR_OUT_OF_POOL_MEMORY | vk::Result::ERROR_FRAGMENTED_POOL) => {
                let pool = self.new_descriptor_pool(&entries)?;
                self.bind_group_layouts.get_mut(desc.layout.0)?.pool = pool;
                let set = unsafe {
                    self.device.allocate_descriptor_sets(
                        &vk::DescriptorSetAllocateInfo::default()
                            .descriptor_pool(pool)
                            .set_layouts(&[raw_layout]),
                    )
                }
                .map_err(vk_err("allocating a bind group"))?[0];
                (set, pool)
            }
            Err(e) => return Err(vk_err("allocating a bind group")(e)),
        };
        self.update_set(set, &writes);
        Ok(BindGroupHandle(self.bind_groups.insert(BindGroup {
            set,
            pool,
            entries,
        })))
    }

    fn update_bind_group(
        &mut self,
        group: BindGroupHandle,
        writes: &[BindGroupWrite],
    ) -> Result<()> {
        let g = self.bind_groups.get(group.0)?;
        let writes = writes
            .iter()
            .map(|w| {
                let entry = validate::check_write(&g.entries, w)?;
                self.write(entry, w.array_index, &w.resource)
            })
            .collect::<Result<Vec<_>>>()?;
        // Update-after-bind: recorded work sees the new descriptors from its next submission.
        self.update_set(g.set, &writes);
        Ok(())
    }

    fn create_compute_pipeline(
        &mut self,
        desc: &ComputePipelineDesc,
    ) -> Result<ComputePipelineHandle> {
        let (module, name) = self.shader_stage(&desc.compute, naga::ShaderStage::Compute)?;
        let (layout, set_count) = self.raw_pipeline_layout(desc.layout)?;
        let info = vk::ComputePipelineCreateInfo::default()
            .stage(
                vk::PipelineShaderStageCreateInfo::default()
                    .stage(vk::ShaderStageFlags::COMPUTE)
                    .module(module)
                    .name(&name),
            )
            .layout(layout);
        let raw = unsafe {
            self.device
                .create_compute_pipelines(vk::PipelineCache::null(), &[info], None)
        };
        match raw {
            Ok(p) => Ok(ComputePipelineHandle(self.compute_pipelines.insert(
                Pipeline {
                    raw: p[0],
                    layout,
                    set_count,
                },
            ))),
            Err((_, e)) => {
                unsafe { self.device.destroy_pipeline_layout(layout, None) };
                Err(vk_err("creating a compute pipeline")(e))
            }
        }
    }

    fn create_render_pipeline(
        &mut self,
        desc: &RenderPipelineDesc,
    ) -> Result<RenderPipelineHandle> {
        let (vs, vs_name) = self.shader_stage(&desc.vertex, naga::ShaderStage::Vertex)?;
        let fs = desc
            .fragment
            .as_ref()
            .map(|f| self.shader_stage(f, naga::ShaderStage::Fragment))
            .transpose()?;
        let mut stages = vec![
            vk::PipelineShaderStageCreateInfo::default()
                .stage(vk::ShaderStageFlags::VERTEX)
                .module(vs)
                .name(&vs_name),
        ];
        if let Some((module, name)) = &fs {
            stages.push(
                vk::PipelineShaderStageCreateInfo::default()
                    .stage(vk::ShaderStageFlags::FRAGMENT)
                    .module(*module)
                    .name(name),
            );
        }
        let bindings: Vec<_> = desc
            .vertex_buffers
            .iter()
            .enumerate()
            .map(|(slot, b)| vk::VertexInputBindingDescription {
                binding: slot as u32,
                stride: b.stride as u32,
                input_rate: match b.step {
                    StepMode::Vertex => vk::VertexInputRate::VERTEX,
                    StepMode::Instance => vk::VertexInputRate::INSTANCE,
                },
            })
            .collect();
        let attributes: Vec<_> = desc
            .vertex_buffers
            .iter()
            .enumerate()
            .flat_map(|(slot, b)| {
                b.attributes
                    .iter()
                    .map(move |a| vk::VertexInputAttributeDescription {
                        location: a.location,
                        binding: slot as u32,
                        format: conv::vertex_format(a.format),
                        offset: a.offset as u32,
                    })
            })
            .collect();
        let vertex_input = vk::PipelineVertexInputStateCreateInfo::default()
            .vertex_binding_descriptions(&bindings)
            .vertex_attribute_descriptions(&attributes);
        let input_assembly = vk::PipelineInputAssemblyStateCreateInfo::default()
            .topology(conv::topology(desc.primitive.topology));
        let viewport = vk::PipelineViewportStateCreateInfo::default()
            .viewport_count(1)
            .scissor_count(1);
        let rasterization = vk::PipelineRasterizationStateCreateInfo::default()
            .polygon_mode(vk::PolygonMode::FILL)
            .cull_mode(match desc.primitive.cull {
                CullMode::None => vk::CullModeFlags::NONE,
                CullMode::Front => vk::CullModeFlags::FRONT,
                CullMode::Back => vk::CullModeFlags::BACK,
            })
            .front_face(match desc.primitive.front_face {
                FrontFace::Ccw => vk::FrontFace::COUNTER_CLOCKWISE,
                FrontFace::Cw => vk::FrontFace::CLOCKWISE,
            })
            .line_width(1.0);
        let multisample = vk::PipelineMultisampleStateCreateInfo::default()
            .rasterization_samples(vk::SampleCountFlags::TYPE_1);
        let depth_stencil = match desc.depth {
            Some(d) => vk::PipelineDepthStencilStateCreateInfo::default()
                .depth_test_enable(true)
                .depth_write_enable(d.write)
                .depth_compare_op(conv::compare(d.compare)),
            None => vk::PipelineDepthStencilStateCreateInfo::default(),
        };
        let blends: Vec<_> = desc
            .color_targets
            .iter()
            .map(|t| conv::blend(t.blend))
            .collect();
        let color_blend = vk::PipelineColorBlendStateCreateInfo::default().attachments(&blends);
        let dynamic = vk::PipelineDynamicStateCreateInfo::default().dynamic_states(&[
            vk::DynamicState::VIEWPORT,
            vk::DynamicState::SCISSOR,
            vk::DynamicState::BLEND_CONSTANTS,
        ]);
        let color_formats: Vec<_> = desc
            .color_targets
            .iter()
            .map(|t| conv::format(t.format))
            .collect();
        let mut rendering = vk::PipelineRenderingCreateInfo::default()
            .color_attachment_formats(&color_formats)
            .depth_attachment_format(
                desc.depth
                    .map_or(vk::Format::UNDEFINED, |d| conv::format(d.format)),
            );

        let (layout, set_count) = self.raw_pipeline_layout(desc.layout)?;
        let info = vk::GraphicsPipelineCreateInfo::default()
            .stages(&stages)
            .vertex_input_state(&vertex_input)
            .input_assembly_state(&input_assembly)
            .viewport_state(&viewport)
            .rasterization_state(&rasterization)
            .multisample_state(&multisample)
            .depth_stencil_state(&depth_stencil)
            .color_blend_state(&color_blend)
            .dynamic_state(&dynamic)
            .layout(layout)
            .push_next(&mut rendering);
        let raw = unsafe {
            self.device
                .create_graphics_pipelines(vk::PipelineCache::null(), &[info], None)
        };
        match raw {
            Ok(p) => Ok(RenderPipelineHandle(self.render_pipelines.insert(
                Pipeline {
                    raw: p[0],
                    layout,
                    set_count,
                },
            ))),
            Err((_, e)) => {
                unsafe { self.device.destroy_pipeline_layout(layout, None) };
                Err(vk_err("creating a render pipeline")(e))
            }
        }
    }

    fn create_query_set(&mut self, count: u32) -> Result<QuerySetHandle> {
        if self.caps.timestamps == Timestamps::None {
            return Err(RhiError::Unsupported("timestamp queries"));
        }
        let raw = unsafe {
            self.device.create_query_pool(
                &vk::QueryPoolCreateInfo::default()
                    .query_type(vk::QueryType::TIMESTAMP)
                    .query_count(count),
                None,
            )
        }
        .map_err(vk_err("creating a query set"))?;
        Ok(QuerySetHandle(
            self.query_sets.insert(QuerySet { raw, count }),
        ))
    }

    fn destroy(&mut self, handle: AnyHandle) -> Result<()> {
        use AnyHandle::*;
        let g = match handle {
            BufferHandle(h) => {
                let b = self.buffers.remove(h.0)?;
                Garbage::Buffer(b.raw, b.alloc)
            }
            TextureHandle(h) => {
                let t = self.textures.get(h.0)?;
                if t.alloc.is_none() {
                    return Err(invalid("surface frame textures are released by present"));
                }
                let t = self.textures.remove(h.0)?;
                Garbage::Image(t.raw, t.alloc.unwrap())
            }
            TextureViewHandle(h) => Garbage::View(self.views.remove(h.0)?.raw),
            SamplerHandle(h) => Garbage::Sampler(self.samplers.remove(h.0)?),
            // Modules and set layouts are not used after the objects created from them exist.
            ShaderHandle(h) => {
                let s = self.shaders.remove(h.0)?;
                unsafe { self.device.destroy_shader_module(s.raw, None) };
                return Ok(());
            }
            BindGroupLayoutHandle(h) => {
                let l = self.bind_group_layouts.remove(h.0)?;
                unsafe { self.device.destroy_descriptor_set_layout(l.raw, None) };
                return Ok(());
            }
            PipelineLayoutHandle(h) => return self.pipeline_layouts.remove(h.0).map(drop),
            BindGroupHandle(h) => {
                let g = self.bind_groups.remove(h.0)?;
                Garbage::Set(g.pool, g.set)
            }
            ComputePipelineHandle(h) => Garbage::Pipeline(self.compute_pipelines.remove(h.0)?),
            RenderPipelineHandle(h) => Garbage::Pipeline(self.render_pipelines.remove(h.0)?),
            QuerySetHandle(h) => Garbage::QueryPool(self.query_sets.remove(h.0)?.raw),
            SurfaceHandle(h) => {
                let mut s = self.surfaces.remove(h.0)?;
                if let Some((_, frame)) = s.frame.take() {
                    self.release_frame(frame);
                }
                unsafe { self.device.device_wait_idle() }.map_err(vk_err("waiting for idle"))?;
                self.retire()?;
                self.destroy_swapchain(&s);
                unsafe {
                    for (sem, _) in &s.acquire_semaphores {
                        self.device.destroy_semaphore(*sem, None);
                    }
                    if let Some(f) = &self.surface_fn {
                        f.destroy_surface(s.raw, None);
                    }
                }
                return Ok(());
            }
        };
        self.defer(g);
        Ok(())
    }

    fn write_buffer(&mut self, buffer: BufferHandle, offset: u64, data: &[u8]) -> Result<()> {
        let dst = self.buffer_range(buffer, offset, data.len() as u64, BufferUsage::COPY_DST)?;
        if data.is_empty() {
            return Ok(());
        }
        let (staging, at) = self.stage(data)?;
        let cb = self.upload_commands()?;
        let range = offset..offset + data.len() as u64;
        let overlaps = |(b, r): &(vk::Buffer, std::ops::Range<u64>)| {
            *b == dst && r.start < range.end && range.start < r.end
        };
        if self.upload_writes.iter().any(overlaps) {
            // A later write to the same bytes lands after the earlier one.
            let barrier = [vk::MemoryBarrier2::default()
                .src_stage_mask(vk::PipelineStageFlags2::ALL_TRANSFER)
                .src_access_mask(vk::AccessFlags2::TRANSFER_WRITE)
                .dst_stage_mask(vk::PipelineStageFlags2::ALL_TRANSFER)
                .dst_access_mask(vk::AccessFlags2::TRANSFER_WRITE)];
            unsafe {
                self.device.cmd_pipeline_barrier2(
                    cb,
                    &vk::DependencyInfo::default().memory_barriers(&barrier),
                )
            };
            self.upload_writes.clear();
        }
        self.upload_writes.push((dst, range));
        unsafe {
            self.device.cmd_copy_buffer(
                cb,
                staging,
                dst,
                &[vk::BufferCopy {
                    src_offset: at,
                    dst_offset: offset,
                    size: data.len() as u64,
                }],
            )
        };
        Ok(())
    }

    /// Leaves the written subresources in `CopyDst`.
    fn write_texture(&mut self, dst: TextureRegion, data: &[u8], bytes_per_row: u32) -> Result<()> {
        let t = self.textures.get(dst.texture.0)?;
        if !t.desc.usage.contains(TextureUsage::COPY_DST) {
            return Err(invalid("texture lacks usage COPY_DST"));
        }
        let (mut copy, range) = t.copy_region(&dst, 0, bytes_per_row)?;
        let [w, h, d] = dst.size;
        let rows = h as u64 * d as u64;
        let needed = bytes_per_row as u64 * rows.saturating_sub(1)
            + (w * t.desc.format.bytes_per_pixel()) as u64;
        if rows == 0 || w == 0 {
            return Ok(());
        }
        if (data.len() as u64) < needed {
            return Err(invalid(format!(
                "texture write needs {needed} bytes, got {}",
                data.len()
            )));
        }
        let image = t.raw;
        let subresources: Vec<usize> = t.subresources(range).collect();
        let (staging, at) = self.stage(data)?;
        copy.buffer_offset = at;
        let cb = self.upload_commands()?;
        let t = self.textures.get_mut(dst.texture.0)?;
        // The texture's earlier use is unknown here, so wait for all earlier work.
        let barriers: Vec<_> = subresources
            .iter()
            .map(|&s| {
                vk::ImageMemoryBarrier2::default()
                    .src_stage_mask(vk::PipelineStageFlags2::ALL_COMMANDS)
                    .src_access_mask(vk::AccessFlags2::MEMORY_WRITE)
                    .dst_stage_mask(vk::PipelineStageFlags2::ALL_TRANSFER)
                    .dst_access_mask(vk::AccessFlags2::TRANSFER_WRITE)
                    .old_layout(t.layouts[s])
                    .new_layout(vk::ImageLayout::TRANSFER_DST_OPTIMAL)
                    .image(image)
                    .subresource_range(t.subresource(s))
            })
            .collect();
        for &s in &subresources {
            t.layouts[s] = vk::ImageLayout::TRANSFER_DST_OPTIMAL;
        }
        unsafe {
            self.device.cmd_pipeline_barrier2(
                cb,
                &vk::DependencyInfo::default().image_memory_barriers(&barriers),
            );
            self.device.cmd_copy_buffer_to_image(
                cb,
                staging,
                image,
                vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                &[copy],
            );
        }
        Ok(())
    }

    fn read_buffer(&mut self, buffer: BufferHandle, offset: u64, size: u64) -> Result<Vec<u8>> {
        if size == 0 {
            self.buffer_range(buffer, offset, size, BufferUsage::COPY_SRC)?;
            return Ok(Vec::new());
        }
        let (value, staging, alloc) = self.copy_to_staging(buffer, offset, size)?;
        let data = self
            .wait(value)
            .map(|()| alloc.mapped_slice().unwrap()[..size as usize].to_vec());
        self.destroy_now(Garbage::Buffer(staging, alloc));
        data
    }

    fn read_buffer_async(
        &mut self,
        buffer: BufferHandle,
        offset: u64,
        size: u64,
    ) -> Result<PendingRead> {
        let read = PendingRead::default();
        if size == 0 {
            self.buffer_range(buffer, offset, size, BufferUsage::COPY_SRC)?;
            read.finish(Ok(Vec::new()));
            return Ok(read);
        }
        let (value, staging, alloc) = self.copy_to_staging(buffer, offset, size)?;
        self.reads
            .push((value, staging, alloc, size as usize, read.clone()));
        Ok(read)
    }

    fn poll(&mut self) {
        let Ok(done) = (unsafe { self.device.get_semaphore_counter_value(self.timeline) }) else {
            return;
        };
        let (ready, later): (Vec<_>, Vec<_>) = std::mem::take(&mut self.reads)
            .into_iter()
            .partition(|r| r.0 <= done);
        self.reads = later;
        for (_, staging, alloc, size, read) in ready {
            read.finish(Ok(alloc.mapped_slice().unwrap()[..size].to_vec()));
            self.destroy_now(Garbage::Buffer(staging, alloc));
        }
    }

    fn begin_frame(&mut self) -> Result<()> {
        // Everything submitted so far belongs to the frame before this one.
        self.frame_ends.push_back(self.submitted);
        if self.frame_ends.len() < FRAMES_IN_FLIGHT {
            return Ok(());
        }
        let oldest = self.frame_ends.pop_front().unwrap();
        self.wait(oldest)
    }

    fn submit(&mut self, list: &CommandList) -> Result<()> {
        validate::check_rects(list, |v| {
            let extent = self.views.get(v.0)?.extent;
            Ok([extent.width, extent.height])
        })?;
        self.retire()?;
        let cb = self.begin_commands()?;
        match record::record(self, cb, list) {
            Ok(layouts) => {
                unsafe { self.device.end_command_buffer(cb) }
                    .map_err(vk_err("ending a command buffer"))?;
                for (texture, layouts) in layouts {
                    self.textures.get_mut(texture)?.layouts = layouts;
                }
                self.flush(Some(cb), None).map(drop)
            }
            Err(e) => {
                unsafe { self.device.free_command_buffers(self.command_pool, &[cb]) };
                Err(e)
            }
        }
    }

    fn wait_idle(&mut self) -> Result<()> {
        if self.upload.is_some() {
            self.flush(None, None)?;
        }
        self.wait(self.submitted)
    }

    fn create_surface(&mut self, window: Box<dyn SurfaceWindow>) -> Result<SurfaceHandle> {
        let surface_fn = self
            .surface_fn
            .as_ref()
            .ok_or(RhiError::Unsupported("surfaces (no VK_KHR_surface)"))?;
        if self.swapchain_fn.is_none() {
            return Err(RhiError::Unsupported("surfaces (no VK_KHR_swapchain)"));
        }
        let display = window
            .display_handle()
            .map_err(|e| RhiError::Backend(e.to_string()))?
            .as_raw();
        let handle = window
            .window_handle()
            .map_err(|e| RhiError::Backend(e.to_string()))?
            .as_raw();
        let raw = unsafe {
            ash_window::create_surface(&self.entry, &self.instance, display, handle, None)
        }
        .map_err(vk_err("creating a surface"))?;
        let supported = unsafe {
            surface_fn.get_physical_device_surface_support(self.physical, self.queue_family, raw)
        }
        .unwrap_or(false);
        if !supported {
            unsafe { surface_fn.destroy_surface(raw, None) };
            return Err(RhiError::Unsupported(
                "presenting to this surface from the device's queue",
            ));
        }
        Ok(SurfaceHandle(self.surfaces.insert(Surface {
            raw,
            _window: window,
            swapchain: vk::SwapchainKHR::null(),
            format: TextureFormat::Bgra8Unorm,
            extent: vk::Extent2D::default(),
            images: Vec::new(),
            present_semaphores: Vec::new(),
            acquire_semaphores: Vec::new(),
            next_acquire: 0,
            frame: None,
        })))
    }

    fn configure_surface(
        &mut self,
        surface: SurfaceHandle,
        config: &SurfaceConfig,
    ) -> Result<TextureFormat> {
        let raw = {
            let s = self.surfaces.get(surface.0)?;
            if s.frame.is_some() {
                return Err(invalid(
                    "cannot configure a surface while a frame is acquired",
                ));
            }
            s.raw
        };
        // The old swapchain's images may still be in flight.
        self.wait_idle()?;
        let surface_fn = self.surface_fn.as_ref().unwrap();
        let swapchain_fn = self.swapchain_fn.as_ref().unwrap();
        let caps =
            unsafe { surface_fn.get_physical_device_surface_capabilities(self.physical, raw) }
                .map_err(vk_err("querying surface capabilities"))?;
        let formats = unsafe { surface_fn.get_physical_device_surface_formats(self.physical, raw) }
            .map_err(vk_err("querying surface formats"))?;
        let modes =
            unsafe { surface_fn.get_physical_device_surface_present_modes(self.physical, raw) }
                .map_err(vk_err("querying present modes"))?;
        let (ours, theirs) = conv::FORMATS
            .iter()
            .find(|(_, f)| {
                formats
                    .iter()
                    .any(|s| s.format == *f && s.color_space == vk::ColorSpaceKHR::SRGB_NONLINEAR)
            })
            .copied()
            .ok_or(RhiError::Unsupported("no surface format the RHI knows"))?;
        let mode = if config.vsync {
            vk::PresentModeKHR::FIFO
        } else {
            [vk::PresentModeKHR::MAILBOX, vk::PresentModeKHR::IMMEDIATE]
                .into_iter()
                .find(|m| modes.contains(m))
                .unwrap_or(vk::PresentModeKHR::FIFO)
        };
        let extent = if caps.current_extent.width != u32::MAX {
            caps.current_extent
        } else {
            vk::Extent2D {
                width: config
                    .width
                    .clamp(caps.min_image_extent.width, caps.max_image_extent.width),
                height: config
                    .height
                    .clamp(caps.min_image_extent.height, caps.max_image_extent.height),
            }
        };
        let mut count = caps.min_image_count + 1;
        if caps.max_image_count > 0 {
            count = count.min(caps.max_image_count);
        }
        let alpha = [
            vk::CompositeAlphaFlagsKHR::OPAQUE,
            vk::CompositeAlphaFlagsKHR::INHERIT,
            vk::CompositeAlphaFlagsKHR::PRE_MULTIPLIED,
            vk::CompositeAlphaFlagsKHR::POST_MULTIPLIED,
        ]
        .into_iter()
        .find(|a| caps.supported_composite_alpha.contains(*a))
        .unwrap_or(vk::CompositeAlphaFlagsKHR::OPAQUE);
        let usage = vk::ImageUsageFlags::COLOR_ATTACHMENT
            | (caps.supported_usage_flags & vk::ImageUsageFlags::TRANSFER_DST);

        let old = self.surfaces.get(surface.0)?.swapchain;
        let swapchain = unsafe {
            swapchain_fn.create_swapchain(
                &vk::SwapchainCreateInfoKHR::default()
                    .surface(raw)
                    .min_image_count(count)
                    .image_format(theirs)
                    .image_color_space(vk::ColorSpaceKHR::SRGB_NONLINEAR)
                    .image_extent(extent)
                    .image_array_layers(1)
                    .image_usage(usage)
                    .image_sharing_mode(vk::SharingMode::EXCLUSIVE)
                    .pre_transform(caps.current_transform)
                    .composite_alpha(alpha)
                    .present_mode(mode)
                    .clipped(true)
                    .old_swapchain(old),
                None,
            )
        }
        .map_err(vk_err("creating a swapchain"))?;
        let images = unsafe { swapchain_fn.get_swapchain_images(swapchain) }
            .map_err(vk_err("getting swapchain images"))?;
        let semaphore = || unsafe {
            self.device
                .create_semaphore(&vk::SemaphoreCreateInfo::default(), None)
        };
        let present_semaphores = images
            .iter()
            .map(|_| semaphore())
            .collect::<Result<Vec<_>, _>>()
            .map_err(vk_err("creating a semaphore"))?;
        let have = self.surfaces.get(surface.0)?.acquire_semaphores.len();
        let more = (have..images.len() + 1)
            .map(|_| semaphore().map(|s| (s, 0)))
            .collect::<Result<Vec<_>, _>>()
            .map_err(vk_err("creating a semaphore"))?;

        let s = self.surfaces.get_mut(surface.0)?;
        let old_present = std::mem::replace(&mut s.present_semaphores, present_semaphores);
        s.swapchain = swapchain;
        s.images = images;
        s.format = ours;
        s.extent = extent;
        s.acquire_semaphores.extend(more);
        unsafe {
            for sem in old_present {
                self.device.destroy_semaphore(sem, None);
            }
            if old != vk::SwapchainKHR::null() {
                swapchain_fn.destroy_swapchain(old, None);
            }
        }
        Ok(ours)
    }

    fn acquire_frame(&mut self, surface: SurfaceHandle) -> Result<SurfaceFrame> {
        let s = self.surfaces.get(surface.0)?;
        if s.swapchain == vk::SwapchainKHR::null() || s.frame.is_some() {
            return Err(invalid(
                "surface is not configured or a frame is already acquired",
            ));
        }
        let (semaphore, last_use) = s.acquire_semaphores[s.next_acquire];
        let (swapchain, format, extent) = (s.swapchain, s.format, s.extent);
        // The semaphore is reusable once the submission that waited on it has completed.
        self.wait(last_use)?;
        let (index, _suboptimal) = unsafe {
            self.swapchain_fn.as_ref().unwrap().acquire_next_image(
                swapchain,
                u64::MAX,
                semaphore,
                vk::Fence::null(),
            )
        }
        .map_err(vk_err("acquiring a surface frame"))?;
        let image = self.surfaces.get(surface.0)?.images[index as usize];
        self.waits.push(semaphore);
        let texture = TextureHandle(self.textures.insert(Texture {
            raw: image,
            alloc: None,
            desc: TextureDesc::d2(
                format,
                extent.width,
                extent.height,
                TextureUsage::RENDER_TARGET | TextureUsage::COPY_DST,
            ),
            layouts: vec![vk::ImageLayout::UNDEFINED],
        }));
        let view = match self.image_view(texture, ViewDimension::D2, TextureRange::ALL) {
            Ok(v) => TextureViewHandle(self.views.insert(v)),
            Err(e) => {
                let _ = self.textures.remove(texture.0);
                return Err(e);
            }
        };
        let frame = SurfaceFrame { texture, view };
        let next = self.submitted + 1;
        let s = self.surface_mut(surface)?;
        s.acquire_semaphores[s.next_acquire].1 = next;
        s.next_acquire = (s.next_acquire + 1) % s.acquire_semaphores.len();
        s.frame = Some((index, frame));
        Ok(frame)
    }

    fn present(&mut self, surface: SurfaceHandle) -> Result<()> {
        let s = self.surface_mut(surface)?;
        let (index, frame) = s
            .frame
            .take()
            .ok_or(invalid("no acquired frame to present"))?;
        let (swapchain, semaphore) = (s.swapchain, s.present_semaphores[index as usize]);
        // An empty submission orders presentation after all work so far.
        self.flush(None, Some(semaphore))?;
        self.release_frame(frame);
        let waits = [semaphore];
        let swapchains = [swapchain];
        let indices = [index];
        unsafe {
            self.swapchain_fn.as_ref().unwrap().queue_present(
                self.queue,
                &vk::PresentInfoKHR::default()
                    .wait_semaphores(&waits)
                    .swapchains(&swapchains)
                    .image_indices(&indices),
            )
        }
        .map(drop)
        .map_err(vk_err("presenting"))
    }
}

impl Drop for VulkanBackend {
    fn drop(&mut self) {
        unsafe {
            let _ = self.device.device_wait_idle();
            if let Some(cb) = self.upload.take() {
                self.device.free_command_buffers(self.command_pool, &[cb]);
            }
            for s in self.surfaces.drain().collect::<Vec<_>>() {
                if let Some((_, frame)) = s.frame {
                    self.release_frame(frame);
                }
                self.destroy_swapchain(&s);
                for (sem, _) in &s.acquire_semaphores {
                    self.device.destroy_semaphore(*sem, None);
                }
                if let Some(f) = &self.surface_fn {
                    f.destroy_surface(s.raw, None);
                }
            }
            let mut all: Vec<_> = self.garbage.drain(..).map(|(_, g)| g).collect();
            all.append(&mut self.pending);
            all.extend(self.staging.take().map(|s| Garbage::Buffer(s.raw, s.alloc)));
            all.extend(
                self.reads
                    .drain(..)
                    .map(|(_, staging, alloc, _, _)| Garbage::Buffer(staging, alloc)),
            );
            all.extend(self.views.drain().map(|v| Garbage::View(v.raw)));
            all.extend(
                self.buffers
                    .drain()
                    .map(|b| Garbage::Buffer(b.raw, b.alloc)),
            );
            all.extend(
                self.textures
                    .drain()
                    .filter_map(|t| t.alloc.map(|a| Garbage::Image(t.raw, a))),
            );
            all.extend(self.samplers.drain().map(Garbage::Sampler));
            all.extend(self.compute_pipelines.drain().map(Garbage::Pipeline));
            all.extend(self.render_pipelines.drain().map(Garbage::Pipeline));
            all.extend(self.query_sets.drain().map(|q| Garbage::QueryPool(q.raw)));
            for g in all {
                self.destroy_now(g);
            }
            for s in self.shaders.drain().collect::<Vec<_>>() {
                self.device.destroy_shader_module(s.raw, None);
            }
            for l in self.bind_group_layouts.drain().collect::<Vec<_>>() {
                self.device.destroy_descriptor_set_layout(l.raw, None);
            }
            // Destroying the pools frees every bind group.
            for p in self.descriptor_pools.drain(..) {
                self.device.destroy_descriptor_pool(p, None);
            }
            self.device.destroy_command_pool(self.command_pool, None);
            self.device.destroy_semaphore(self.timeline, None);
            drop(self.allocator.take());
            self.device.destroy_device(None);
            if let Some((utils, messenger)) = &self.debug {
                utils.destroy_debug_utils_messenger(*messenger, None);
            }
            self.instance.destroy_instance(None);
        }
    }
}
