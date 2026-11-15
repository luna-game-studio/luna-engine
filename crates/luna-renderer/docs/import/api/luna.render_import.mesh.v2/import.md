+++
id = "luna.render_import.mesh.v2.import"
summary = "Reads the Wavefront OBJ text in blob `luna-scene::source` of `source`."
+++

Reads the Wavefront OBJ text in blob `luna-scene::source` of `source`, scales its positions by `luna-renderer::MeshImport.scale` on `settings`, builds it into a virtual geometry mesh and gives `asset` the component `luna-renderer::Mesh` and the mesh as blob `luna-renderer::mesh`. `INVALID` for text that is not an OBJ mesh; `FAILED` in the browser, which has no mesh builder.
