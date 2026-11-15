+++
id = "luna-renderer::LineSet"
summary = "Debug geometry drawn over the lit frame every frame until it changes or the entity is despawned: the entity's line, triangle, text and batch blobs."
+++

Debug geometry drawn over the lit frame every frame until it changes or the entity is despawned: the entity's blobs `luna-renderer::lines`, `luna-renderer::triangles`, `luna-renderer::text` and `luna-renderer::batch_draws`. Colors are sRGB RGBA8, alpha blended. `depth_test` hides what is behind the scene; `cast_shadow` makes its triangles and batch draws cast a shadow onto the scene from every light that casts one, as the scene's own geometry does (its lines cast none and are not drawn over the frame either: a set that casts a shadow draws no lines).
