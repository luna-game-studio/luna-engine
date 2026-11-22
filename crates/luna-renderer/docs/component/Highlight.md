+++
id = "luna-renderer::Highlight"
summary = "Draws a colored outline around the silhouette of a visible mesh instance."
see_also = ["luna-renderer::MeshInstance", "luna-renderer::RenderPickResult"]
+++

Put this component on the mesh instance. The renderer draws an outline around its visible silhouette in lit views. `color` is linear RGBA. An alpha of zero hides the outline. This component is transient.

## Example: Outline the mesh at a picked pixel

```eval
import { Highlight, RenderPickResult } from "luna.renderer";
for (const request of luna.registry.query(RenderPickResult)) {
  const hit = luna.registry.get(request, RenderPickResult);
  if (hit.entity) luna.registry.insert(hit.entity, Highlight, { color: [1.0, 0.6, 0.1, 1.0] });
}
```
