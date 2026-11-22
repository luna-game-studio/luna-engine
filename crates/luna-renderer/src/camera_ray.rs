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

component! {
    /// A world-space point to project into a camera's output image.
    pub struct CameraProjectionInput {
        pub camera: Option<Entity>,
        pub position: [f32; 3],
    }
}

component! {
    /// The projected point in pixels from the top-left edge of the output image.
    #[derive(Default)]
    pub struct CameraProjection {
        pub point: [f32; 2],
    }
}

luna_app::api! {
    /// Reads camera information from the most recently rendered view.
    pub mod view_api = "luna.renderer.view.v1", minor 1 {
        0 => #[since(0)] #[thread(chunk)] #[status(OK, INVALID, NOT_FOUND)]
            fn ray(CameraRayInput) -> CameraRay;
        1 => #[since(1)] #[thread(chunk)] #[status(OK, INVALID, NOT_FOUND)]
            fn project(CameraProjectionInput) -> CameraProjection;
    }
}

pub(crate) fn serve(call: &mut ApiCall) -> i32 {
    renderer_handle(call.registry.read())
        .and_then(|handle| {
            handle.with(|renderer| {
                let Some(gpu) = renderer.gpu.as_ref().filter(|_| renderer.error.is_none()) else {
                    return status::NOT_FOUND;
                };
                if call.entry == 1 {
                    let Ok(input) = call.input::<CameraProjectionInput>() else {
                        return status::INVALID;
                    };
                    match gpu.camera_project(input.camera, input.position) {
                        Ok(projection) => call.output(&projection),
                        Err(why) => why,
                    }
                } else {
                    let Ok(input) = call.input::<CameraRayInput>() else {
                        return status::INVALID;
                    };
                    match gpu.camera_ray(input.camera, input.point) {
                        Ok(ray) => call.output(&ray),
                        Err(why) => why,
                    }
                }
            })
        })
        .unwrap_or(status::NOT_FOUND)
}
