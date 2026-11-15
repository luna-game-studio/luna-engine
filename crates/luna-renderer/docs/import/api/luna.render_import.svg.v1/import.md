+++
id = "luna.render_import.svg.v1.import"
summary = "Rasterizes the SVG document in blob `luna-scene::source` of `source` and makes `asset` a `luna-renderer::Texture`."
+++

Rasterizes the SVG document in blob `luna-scene::source` of `source` with resvg at the size `luna-renderer::SvgImport` on `settings` names (0 for the document's size; one side 0 keeps the document's aspect ratio) and gives `asset` the component `luna-renderer::Texture { width, height }` and the straight-alpha texels as blob `luna-renderer::pixels`. Text in the document is not drawn. Works in the browser too. `INVALID` for bytes that are not an SVG document.
