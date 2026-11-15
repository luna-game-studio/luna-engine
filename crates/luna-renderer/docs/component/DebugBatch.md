+++
id = "luna-renderer::DebugBatch"
summary = "Triangles kept for the batch draws of line sets: `BATCH_VERTICES_BLOB` and `BATCH_INDICES_BLOB`."
+++

Triangles kept for the batch draws of line sets: `BATCH_VERTICES_BLOB` and `BATCH_INDICES_BLOB`. A batch with an index past its vertices or a count that is not a multiple of 3 is not drawn. Despawning it frees it.
