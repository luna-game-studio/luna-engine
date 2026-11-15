+++
id = "luna-renderer::ImageImport"
summary = "The image importer's settings: a size limit and a vertical flip."
+++

The settings of `luna.render_import.image`, written in an import description or a preset (`ImageImport = { max_size = 1024 }`). `max_size` (0 for no limit) scales the image down, keeping its aspect ratio, until its longer side is `max_size`, each texel the mean of the texels it covers; `flip_y` turns the rows upside down, for tools that write them bottom to top.
