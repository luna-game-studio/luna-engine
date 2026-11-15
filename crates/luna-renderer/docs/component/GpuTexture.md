+++
id = "luna-renderer::GpuTexture"
summary = "A `width` x `height` GPU texture of `format` (`GpuTexture::RGBA8`, ...) that passes use as `usage`."
+++

A `width` x `height` GPU texture of `format` (`GpuTexture::RGBA8`, ...) that passes use as `usage`: `GpuTexture::SAMPLED`, `GpuTexture::STORAGE` and `GpuTexture::RENDER_TARGET`, or-ed. Its optional `luna-renderer::pixels` blob (texels rows top to bottom, exactly `width * height` of them) is uploaded whenever it is set.
