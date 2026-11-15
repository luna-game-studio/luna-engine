+++
id = "luna-renderer::GltfImport"
summary = "The glTF importer's settings: a scale, whether to keep cameras and lights, and a size limit for embedded textures."
+++

The settings of `luna.render_import.gltf`, written in an import description or a preset (`GltfImport.scale = 0.01` for a file exported in centimetres). `scale` (1 by default) multiplies mesh positions, node translations and light ranges; `cameras` and `lights` (true by default) keep the file's perspective cameras and `KHR_lights_punctual` lights; `max_texture_size` (0 for no limit) scales embedded images down, keeping their aspect ratio, until the longer side fits. External images are assets of their own with their own settings.
