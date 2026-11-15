+++
id = "luna-renderer::GpuTexture"
summary = "A `width` x `height` GPU texture of `format` (0 `rgba8unorm`, 1 `rgba16float`, 2 `r32float`, 3 `r32uint`, 4 `depth32float`) that passes use as `usage`."
+++

A `width` x `height` GPU texture of `format` (0 `rgba8unorm`, 1 `rgba16float`, 2 `r32float`, 3 `r32uint`, 4 `depth32float`) that passes use as `usage`: 1 sampled, 2 storage and 4 render target, or-ed. Its optional `luna-renderer::pixels` blob (texels rows top to bottom, exactly `width * height` of them) is uploaded whenever it is set.
