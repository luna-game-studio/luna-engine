+++
id = "luna-ui::UiTexture"
summary = "A texture resource entity; its pixels are the `luna-ui::pixels` blob (`width * height * 4` bytes)."
+++

A texture resource entity; its pixels are the `luna-ui::pixels` blob (`width * height * 4` bytes, RGBA8, sRGB-encoded, straight alpha), or an SVG in `luna-ui::svg` rasterised at its size. One with neither on an entity that is a `luna-renderer::Texture` of the same size draws that texture's texels (nothing while they are unloaded), held once: the renderer's GPU copy serves the scene and the UI where passes read binding arrays, and elsewhere the UI's GPU side copies them. Each GPU copy the UI draws from is an entry of the VRAM cache (`luna-resource::ResourceSettings`), kept while the UI shows it and evicted after the idle time or under the budget otherwise.
