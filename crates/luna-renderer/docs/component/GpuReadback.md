+++
id = "luna-renderer::GpuReadback"
summary = "Copies `size` bytes (a multiple of 4) from byte `offset` of `GpuBuffer` entity `source` back every frame, after the frame's passes ran."
+++

Copies `size` bytes (a multiple of 4) from byte `offset` of `GpuBuffer` entity `source` back every frame, after the frame's passes ran. Each copy lands in this entity's blob `luna-renderer::readback` some frames later; the newest that arrived replaces the blob.
