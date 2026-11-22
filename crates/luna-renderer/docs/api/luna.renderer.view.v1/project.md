+++
id = "luna.renderer.view.v1.project"
summary = "Projects a world-space point into the most recently drawn camera image."
see_also = ["luna.renderer.view.v1.ray"]
+++

Give a rendered `camera` entity or omit it for the main view. The returned `point` is measured from the image's top-left edge in pixels. Points outside the sides of the image project beyond its edges. Points behind the near plane and views that have yet to draw return `NOT_FOUND`. Non-finite points return `INVALID`.

## Example: Project the world origin into the main view

```eval
import { view } from "luna.renderer";
return luna.api(view).project({ position: [0, 0, 0] });
```
