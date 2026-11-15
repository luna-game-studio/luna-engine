+++
id = "luna-renderer::Fog"
summary = "Fog in the air of the whole scene: every view sees the sky, opaque and see-through surfaces and strands through it."
+++

A scene has one fog; with several, the one on the entity with the lowest id is used, and no `Transform` is read. `density` is how much of the light the fog takes per meter at `height` (world meters); above that height it thins by `exp(-height_falloff * (y - height))`, and `height_falloff` 0 keeps it as thick at every height. It fills each view ray from `start_distance` meters out to `cutoff_distance` meters out (0 for no end), and hides at most `max_opacity` (0 to 1) of what is behind it. A ray that meets nothing holds all the fog along it, so the sky at the horizon of an even fog is the fog's own light, while fog that thins with height leaves the sky straight up nearly as it is. The fog's own light is `color`, plus the sun scattered towards the eye (brightest looking towards it, and, while `shadows` is on, as it is by default, none where the sun cannot reach the air, so a beam through a gap is bright and the air behind a wall is not) and every point and spot light whose range, and a spot's cone, hold the air the ray crosses: a lamp glows in fog, out to its range. That light is read at eight points along each ray. With no fog the ground of the sky's indirect light bounces the colour a fog has by default.

## Example: Thick fog in a valley whose floor is 40 meters up, thinning above it

```eval
import { Fog } from "luna.renderer";
const fog = luna.registry.spawn([
    [Fog, { density: 0.08, color: [0.6, 0.65, 0.7], height: 40, height_falloff: 0.3, max_opacity: 1 }],
]);
return luna.registry.get(fog, Fog);
```
