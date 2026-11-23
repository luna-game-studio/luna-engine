//! Render hardware interface: Copy handles, recorded command lists and a small object-safe
//! `Backend` trait with a null backend, a WebGPU (wgpu) backend and a native Vulkan (ash) backend.

mod caps;
mod command;
pub mod conformance;
mod null;
mod pool;
mod types;
mod validate;
#[cfg(all(feature = "vulkan", not(target_arch = "wasm32")))]
mod vulkan;
#[cfg(feature = "webgpu")]
mod webgpu;

pub use caps::*;
pub use command::*;
pub use null::NullBackend;
pub use types::*;
#[cfg(all(feature = "vulkan", not(target_arch = "wasm32")))]
pub use vulkan::VulkanBackend;
#[cfg(feature = "webgpu")]
pub use webgpu::WgpuBackend;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RhiError {
    NoAdapter,
    /// The handle was never created on this device or was destroyed; names the handle kind.
    InvalidHandle(&'static str),
    Validation(String),
    Unsupported(&'static str),
    Backend(String),
}

impl std::fmt::Display for RhiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RhiError::NoAdapter => write!(f, "no suitable GPU adapter"),
            RhiError::InvalidHandle(kind) => write!(f, "invalid or destroyed {kind} handle"),
            RhiError::Validation(msg) => write!(f, "validation failed: {msg}"),
            RhiError::Unsupported(what) => write!(f, "unsupported: {what}"),
            RhiError::Backend(msg) => write!(f, "backend error: {msg}"),
        }
    }
}

impl std::error::Error for RhiError {}

pub type Result<T, E = RhiError> = std::result::Result<T, E>;

/// How many frames may be submitted and not yet finished: [`Backend::begin_frame`] of frame N
/// waits until frame N - 2 has finished.
pub const FRAMES_IN_FLIGHT: usize = 2;

/// One graphics API implementation. Object-safe so `Device` can hold any backend.
pub trait Backend: Send + Sync {
    fn capabilities(&self) -> &Capabilities;

    fn create_buffer(&mut self, desc: &BufferDesc) -> Result<BufferHandle>;
    fn create_texture(&mut self, desc: &TextureDesc) -> Result<TextureHandle>;
    fn create_texture_view(&mut self, desc: &TextureViewDesc) -> Result<TextureViewHandle>;
    fn create_sampler(&mut self, desc: &SamplerDesc) -> Result<SamplerHandle>;
    /// Compiles WGSL source.
    fn create_shader(&mut self, wgsl: &str) -> Result<ShaderHandle>;
    fn create_bind_group_layout(
        &mut self,
        entries: &[BindGroupLayoutEntry],
    ) -> Result<BindGroupLayoutHandle>;
    fn create_pipeline_layout(
        &mut self,
        groups: &[BindGroupLayoutHandle],
    ) -> Result<PipelineLayoutHandle>;
    fn create_bind_group(&mut self, desc: &BindGroupDesc) -> Result<BindGroupHandle>;
    /// Rewrites slots of binding arrays in an existing group. Visible to the next `submit`; a slot
    /// must not be rewritten while submitted work may still read it.
    fn update_bind_group(
        &mut self,
        group: BindGroupHandle,
        writes: &[BindGroupWrite],
    ) -> Result<()>;
    fn create_compute_pipeline(
        &mut self,
        desc: &ComputePipelineDesc,
    ) -> Result<ComputePipelineHandle>;
    fn create_render_pipeline(&mut self, desc: &RenderPipelineDesc)
    -> Result<RenderPipelineHandle>;
    /// A set of `count` timestamp queries.
    fn create_query_set(&mut self, count: u32) -> Result<QuerySetHandle>;
    fn destroy(&mut self, handle: AnyHandle) -> Result<()>;

    /// Takes effect before the next `submit`. Needs `COPY_DST`.
    fn write_buffer(&mut self, buffer: BufferHandle, offset: u64, data: &[u8]) -> Result<()>;
    /// Takes effect before the next `submit`. Needs `COPY_DST`.
    fn write_texture(&mut self, dst: TextureRegion, data: &[u8], bytes_per_row: u32) -> Result<()>;
    /// Waits for all submitted work, then returns the bytes. Needs `COPY_SRC`. Blocking, so not on wasm32.
    fn read_buffer(&mut self, buffer: BufferHandle, offset: u64, size: u64) -> Result<Vec<u8>>;
    /// Starts copying the bytes back after the submitted work without waiting; the only readback
    /// on wasm32. The result lands in the [`PendingRead`] during a later [`Backend::poll`]
    /// (natively) or browser task (wasm32). Needs `COPY_SRC`; `size` a multiple of 4. Backends
    /// without it read at once.
    fn read_buffer_async(
        &mut self,
        buffer: BufferHandle,
        offset: u64,
        size: u64,
    ) -> Result<PendingRead> {
        let read = PendingRead::default();
        read.finish(self.read_buffer(buffer, offset, size));
        Ok(read)
    }
    /// Delivers the results of finished asynchronous work without waiting.
    fn poll(&mut self) {}
    /// The first error the device reported on its own rather than through the call that caused
    /// it: on the web every validation error, which the browser reports asynchronously. It stays
    /// once reported.
    fn device_error(&self) -> Option<RhiError> {
        None
    }

    /// Starts a frame: what is submitted from here to the next call belongs to it. Waits until
    /// the frame [`FRAMES_IN_FLIGHT`] back has finished on the GPU, so the CPU never runs further
    /// ahead than that, with a window or without.
    fn begin_frame(&mut self) -> Result<()> {
        Ok(())
    }

    /// Translates and runs a list that already passed `CommandList::validate`.
    fn submit(&mut self, list: &CommandList) -> Result<()>;
    fn wait_idle(&mut self) -> Result<()>;

    fn create_surface(&mut self, window: Box<dyn SurfaceWindow>) -> Result<SurfaceHandle>;
    /// Returns the format the frames will have.
    fn configure_surface(
        &mut self,
        surface: SurfaceHandle,
        config: &SurfaceConfig,
    ) -> Result<TextureFormat>;
    fn acquire_frame(&mut self, surface: SurfaceHandle) -> Result<SurfaceFrame>;
    fn present(&mut self, surface: SurfaceHandle) -> Result<()>;
}

/// Bytes on their way back from the GPU (see [`Backend::read_buffer_async`]).
#[derive(Clone, Default)]
pub struct PendingRead(std::sync::Arc<std::sync::Mutex<Option<Result<Vec<u8>>>>>);

impl PendingRead {
    /// The bytes, or why the read failed, once it finished; `None` before and after taking them.
    pub fn take(&self) -> Option<Result<Vec<u8>>> {
        self.0.lock().unwrap().take()
    }

    /// Delivers the result; backends call it.
    pub fn finish(&self, result: Result<Vec<u8>>) {
        *self.0.lock().unwrap() = Some(result);
    }
}

/// Held while a backend opens its device: the Vulkan loader with the validation layer crashes when
/// devices open on several threads at once (inside the naming of a new device's first objects).
#[cfg(all(
    any(feature = "webgpu", feature = "vulkan"),
    not(target_arch = "wasm32")
))]
static OPENING: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// The engine's GPU device. Derefs to the backend; `submit` validates the list first.
pub struct Device {
    backend: Box<dyn Backend>,
    uploaded: u64,
    bind_groups: u64,
}

impl Device {
    pub fn new(backend: Box<dyn Backend>) -> Self {
        Device {
            backend,
            uploaded: 0,
            bind_groups: 0,
        }
    }

    /// Bytes written with `write_buffer` and `write_texture` since the device was made.
    pub fn uploaded_bytes(&self) -> u64 {
        self.uploaded
    }

    /// Bind groups created with `create_bind_group` since the device was made.
    pub fn created_bind_groups(&self) -> u64 {
        self.bind_groups
    }

    /// [`Backend::create_bind_group`], counted in [`Device::created_bind_groups`].
    pub fn create_bind_group(&mut self, desc: &BindGroupDesc) -> Result<BindGroupHandle> {
        let group = self.backend.create_bind_group(desc)?;
        self.bind_groups += 1;
        Ok(group)
    }

    /// [`Backend::write_buffer`], counted in [`Device::uploaded_bytes`].
    pub fn write_buffer(&mut self, buffer: BufferHandle, offset: u64, data: &[u8]) -> Result<()> {
        self.backend.write_buffer(buffer, offset, data)?;
        self.uploaded += data.len() as u64;
        Ok(())
    }

    /// [`Backend::write_texture`], counted in [`Device::uploaded_bytes`].
    pub fn write_texture(
        &mut self,
        dst: TextureRegion,
        data: &[u8],
        bytes_per_row: u32,
    ) -> Result<()> {
        self.backend.write_texture(dst, data, bytes_per_row)?;
        self.uploaded += data.len() as u64;
        Ok(())
    }

    pub fn null() -> Self {
        Device::new(Box::new(NullBackend::new()))
    }

    /// wgpu on the browser's WebGPU (wasm32) or on Vulkan (native), restricted to WebGPU features and limits.
    #[cfg(feature = "webgpu")]
    pub async fn webgpu() -> Result<Self> {
        Ok(Device::new(Box::new(WgpuBackend::new().await?)))
    }

    /// As `webgpu`, plus binding arrays (`bindless`) when the adapter has them, which only
    /// native adapters do.
    #[cfg(feature = "webgpu")]
    pub async fn webgpu_native_extended() -> Result<Self> {
        Ok(Device::new(Box::new(WgpuBackend::new_extended().await?)))
    }

    /// Native Vulkan 1.3 on the preferred device: discrete, integrated, then CPU;
    /// `LUNA_VK_DEVICE=<name substring>` picks another.
    #[cfg(all(feature = "vulkan", not(target_arch = "wasm32")))]
    pub fn vulkan() -> Result<Self> {
        Ok(Device::new(Box::new(VulkanBackend::new()?)))
    }

    /// For tests, to reach the one-draw-per-block loop on hardware that has multi-draw: as
    /// `vulkan`, with the device's multi-draw-indirect feature left off.
    #[doc(hidden)]
    #[cfg(all(feature = "vulkan", not(target_arch = "wasm32")))]
    pub fn vulkan_without_multi_draw() -> Result<Self> {
        Ok(Device::new(Box::new(
            VulkanBackend::new_without_multi_draw()?,
        )))
    }

    pub fn submit(&mut self, list: &CommandList) -> Result<()> {
        list.validate(self.backend.capabilities())?;
        self.backend.submit(list)
    }

    pub fn destroy(&mut self, handle: impl Into<AnyHandle>) -> Result<()> {
        self.backend.destroy(handle.into())
    }
}

impl std::ops::Deref for Device {
    type Target = dyn Backend;
    fn deref(&self) -> &Self::Target {
        &*self.backend
    }
}

impl std::ops::DerefMut for Device {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut *self.backend
    }
}
