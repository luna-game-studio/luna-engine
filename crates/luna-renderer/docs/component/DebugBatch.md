+++
id = "luna-renderer::DebugBatch"
summary = "Triangles kept for the batch draws of line sets: the blobs `luna-renderer::batch_vertices` and `luna-renderer::batch_indices`."
+++

Triangles kept for the batch draws of line sets: the blobs `luna-renderer::batch_vertices` and `luna-renderer::batch_indices`. A batch with an index past its vertices or a count that is not a multiple of 3 is not drawn. Despawning it frees it.
