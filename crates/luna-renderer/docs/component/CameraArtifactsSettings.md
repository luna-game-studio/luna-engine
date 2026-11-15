+++
id = "luna-renderer::CameraArtifactsSettings"
summary = "What the camera adds to the image: vignette, film grain, chromatic aberration, fade and lens flares, a post-process setting group."
+++

`vignette` is off at 0 and `vignette_shape` narrows it; `grain` / `grain_size` / `grain_speed` add animated film grain, its particle `grain_size` of the frame's height across (1.6 pixels at 1080 rows by default); `chromatic_aberration` splits the colour channels towards the edges, red and blue each read that share of the frame's height away from green at the frame's edges; `fade` takes the frame to black; `lens_flare` (0 off) is how strongly the sun flares in the lens, as ghosts along the line from the sun through the middle of the frame, drawn only while the sun is in view and nothing solid covers it. Read and blended as `luna-renderer::BloomSettings` is.
