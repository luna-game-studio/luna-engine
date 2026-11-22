+++
id = "luna-renderer::RenderPickResult"
summary = "The visible entity, reverse-Z depth and world position at a requested pixel."
see_also = ["luna-renderer::RenderPick"]
+++

Read this component from the request entity after the next native frame. `entity` is empty for background pixels or points outside the camera image. For a hit, `depth` is the stored reverse-Z depth, and `position` is the world coordinate obtained by unprojecting it at the sampled pixel.
