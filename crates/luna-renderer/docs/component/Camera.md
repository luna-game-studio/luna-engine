+++
id = "luna-renderer::Camera"
summary = "A perspective camera looking down its local -Z with vertical field of view `fov_y` (radians)."
+++

A perspective camera looking down its local -Z with vertical field of view `fov_y` (radians); views wider than 16:9 keep the horizontal field of view of 16:9 instead. Nonzero `active` marks a camera that renders: without `target` it is the main camera (the first such one in entity order), drawn to the frame output; with `target`, a `luna-renderer::GpuTexture` entity of `format` 0 (`rgba8unorm`) and a `usage` holding 4 (render target), it renders a view of its own into that texture every frame, sized to it (the scene only: no overlay, UI or slot passes). Passes and UI drawing later in the frame sample the finished view. `render.stats` counts the views in `views`.
