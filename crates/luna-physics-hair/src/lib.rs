//! Hair simulated on the GPU, modeled on Jolt Physics' hair: guide strands are Cosserat rods
//! solved with XPBD in WGSL compute shaders (Vulkan and WebGPU), with long range attachments, a
//! velocity/density grid for hair-vs-hair interaction, skinned roots, a pull towards the modeled
//! (global) pose and collision with the bodies of a `PhysicsWorld` (convex shapes as polyhedra,
//! the triangles of meshes and height fields). Rendered strands follow the guide strands.
//!
//! Usage: fill a [`HairSettings`], call `init_render_and_simulation_strands` and `init`, share it
//! in an `Arc` and create a [`Hair`] per groom. Then either run it on a `luna-rhi` device
//! (`init_compute` on the settings, [`HairShaders`] once per device, `init` and `update` every
//! frame) or take each update as data with [`Hair::step`]: buffer contents and dispatches of the
//! kernels' WGSL ([`Kernel::source`]) for the caller to run, such as render passes.

mod draw;
mod gpu;
mod hair;
mod math;
mod object_stream;
mod settings;
mod shaders;
mod state;
mod validate;

pub use draw::{HairDrawSettings, RenderStrandColor};
pub use gpu::{HairBuffer, HairDispatch, HairStep, SettingsBuffers, buffer_size};
pub use hair::{Hair, HairStateRead};

pub use object_stream::register_object_stream_types;
pub use settings::*;
pub use shaders::{HairShaders, Kernel};

use luna_rhi::{Device, RhiError};

impl HairSettings {
    /// Uploads the read-only data the simulation needs; call after `init`, before creating hairs.
    pub fn init_compute(&mut self, device: &mut Device) -> Result<(), RhiError> {
        self.destroy_compute(device)?;
        self.compute = Some(gpu::create_settings_buffers(self, device)?);
        Ok(())
    }

    /// Frees what `init_compute` uploaded.
    pub fn destroy_compute(&mut self, device: &mut Device) -> Result<(), RhiError> {
        if let Some(buffers) = self.compute.take() {
            for b in buffers.all() {
                device.destroy(b)?;
            }
        }
        Ok(())
    }
}
