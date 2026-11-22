use luna_abi::status;
use luna_app::ApiCall;
use luna_ecs::{Entity, component};

use crate::renderer_handle;

pub const VIEW: &str = "luna.renderer.view.v1";

component! {
    /// Picks a pixel in a camera's visibility buffer. Opaque and cutout meshes write there.
    #[derive(Default)]
    pub struct RenderPick {
        pub point: [f32; 2],
        pub camera: Option<Entity>,
    }
}

component! {
    /// The rendered entity, reverse-Z depth and world position at the requested pixel.
    #[derive(Default)]
    pub struct RenderPickResult {
        pub entity: Option<Entity>,
        pub depth: f32,
        pub position: [f32; 3],
    }
}

component! {
    /// A point in the camera's output image, in pixels from its top-left edge.
    #[derive(Default)]
    pub struct CameraRayInput {
        pub camera: Option<Entity>,
        pub point: [f32; 2],
    }
}

component! {
    /// A ray in world space, with its origin at the camera and a unit direction.
    #[derive(Default)]
    pub struct CameraRay {
        pub origin: [f32; 3],
        pub direction: [f32; 3],
    }
}

luna_app::api! {
    /// Reads camera information from the most recently rendered view.
    pub mod view_api = "luna.renderer.view.v1", minor 0 {
        0 => #[since(0)] #[thread(chunk)] #[status(OK, INVALID, NOT_FOUND)]
            fn ray(CameraRayInput) -> CameraRay;
    }
}

pub(crate) fn serve(call: &mut ApiCall) -> i32 {
    let Ok(input) = call.input::<CameraRayInput>() else {
        return status::INVALID;
    };
    let ray = renderer_handle(call.registry.read())
        .and_then(|handle| {
            handle.with(|renderer| {
                if renderer.error.is_some() {
                    return Err(status::NOT_FOUND);
                }
                renderer
                    .gpu
                    .as_ref()
                    .ok_or(status::NOT_FOUND)?
                    .camera_ray(input.camera, input.point)
            })
        })
        .unwrap_or(Err(status::NOT_FOUND));
    match ray {
        Ok(ray) => call.output(&ray),
        Err(why) => why,
    }
}
