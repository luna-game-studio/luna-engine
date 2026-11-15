+++
id = "luna-renderer::LineSet"
summary = "Debug geometry drawn over the lit frame every frame until it changes or the entity is despawned: the entity's `LINES_BLOB`, `TRIANGLES_BLOB`."
+++

Debug geometry drawn over the lit frame every frame until it changes or the entity is despawned: the entity's `LINES_BLOB`, `TRIANGLES_BLOB`, `TEXT_BLOB` and `BATCH_DRAWS_BLOB`. Colors are sRGB RGBA8, alpha blended. `depth_test` hides what is behind the scene; `cast_shadow` makes its triangles and batch draws cast a shadow onto the scene from every light that casts one, as the scene's own geometry does (its lines cast none and are not drawn).
