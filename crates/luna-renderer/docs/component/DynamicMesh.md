+++
id = "luna-renderer::DynamicMesh"
summary = "A triangle mesh drawn every frame from the entity's blobs `luna-renderer::dynamic_vertices` and `luna-renderer::dynamic_indices`."
+++

A triangle mesh drawn every frame from the entity's blobs `luna-renderer::dynamic_vertices` and `luna-renderer::dynamic_indices` with `Material` entity `material` (none: the default material; its textures are not sampled: dynamic meshes have no texture coordinates). A mesh with an index past its vertices, or a count that is not a multiple of three, is not drawn. It casts shadows from every light that casts one, and with motion vectors on it writes its own motion from the vertices it had the frame before (none on its first frame or when its vertex count changes). The material's blend holds: a cutout is kept or dropped whole by its alpha against its cutoff, as a cluster cutout without an image is, and casts as it is drawn; a mesh that blends or adds is drawn in the forward pass, ordered among the see-through clusters as a whole by its middle, and casts no shadow and writes no motion.
