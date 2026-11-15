+++
id = "luna-renderer::MotionBlurSettings"
summary = "Motion blur, a post-process setting group."
+++

`motion_blur` (0 off) is a shutter time in seconds: it smears the image along each pixel's motion since the last frame by the motion per second of the scene's clock (`Time.delta`, a sixtieth of a second when it does not step) times the shutter, so the smear is as long at any frame rate (1/60 smears one frame's motion at 60 frames a second), up to `motion_blur_max` of the frame's height (0.022 by default, 24 pixels at 1080 rows). The motion comes from the motion-vector pass, one compute pass writing, per pixel, where that pixel's surface was in the previous frame (`current_ndc - previous_ndc`; the sky moves with a camera that turns); a view records it when motion blur, TAA or reflections averaged over frames read it, or when the motion debug view shows it. Read and blended as `luna-renderer::BloomSettings` is.
