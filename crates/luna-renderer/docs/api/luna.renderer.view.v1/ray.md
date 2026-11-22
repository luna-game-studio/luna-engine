+++
id = "luna.renderer.view.v1.ray"
summary = "Returns a world-space ray through a pixel of the most recently drawn camera image."
see_also = ["luna-renderer::Camera"]
+++

Give the rendered `camera` entity or omit it for the main view. The `point` is measured from the top-left of the camera's output image in pixels, with pixel centers at half-integer coordinates. The ray uses the projection and the eye used in that frame. It starts at the camera and has a unit `direction`. Returns `INVALID` outside the image and `NOT_FOUND` before the view has drawn a frame.

## Example: Get the ray through a pixel of the main view

```eval
import { view } from "luna.renderer";
return luna.api(view).ray({ point: [16.5, 16.5] });
```
