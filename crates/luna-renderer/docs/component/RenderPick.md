+++
id = "luna-renderer::RenderPick"
summary = "Requests the visible entity at a pixel of a rendered view."
see_also = ["luna-renderer::RenderPickResult", "luna.renderer.view.v1.ray"]
+++

Set `camera` to the rendered camera or leave it empty for the main view. `point` is in pixels from the top-left of the view output, with a half-integer at the center of each pixel. On native builds, the next frame consumes the request and writes `luna-renderer::RenderPickResult` to the same entity.

## Example: Pick a pixel of the main view

```eval
import { RenderPick } from "luna.renderer";
return luna.registry.spawn([[RenderPick, { point: [32.5, 32.5] }]]);
```
