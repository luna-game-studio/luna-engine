+++
id = "luna.render_import.image.v2.import"
summary = "Decodes the PNG or JPEG image in blob `luna-scene::source` of `source` to RGBA8 and makes `asset` a `luna-renderer::Texture`."
+++

Decodes the PNG or JPEG image in blob `luna-scene::source` of `source` to RGBA8, applies `luna-renderer::ImageImport` on `settings` (`flip_y` turns the rows upside down; a `max_size` above 0 scales the image down, keeping its aspect ratio, until its longer side is `max_size`, each texel the mean of the texels it covers), and gives `asset` the component `luna-renderer::Texture { width, height }` and the texels as blob `luna-renderer::pixels`. Registered for `.png`, `.jpg` and `.jpeg`. `INVALID` for bytes that are not a PNG or JPEG image.
