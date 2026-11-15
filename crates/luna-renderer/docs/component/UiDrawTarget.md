+++
id = "luna-renderer::UiDrawTarget"
summary = "On a `UiDrawTexture` entity: the UI samples render target `texture` (a `GpuTexture`) as drawn this frame instead of a pixels blob."
+++

On a `UiDrawTexture` entity: its texels are those of `GpuTexture` entity `texture`, an `rgba8unorm` or `rgba16float` render target (another root's target, a camera's), as drawn this frame, not a pixels blob. A list drawing into that same texture samples nothing there.
