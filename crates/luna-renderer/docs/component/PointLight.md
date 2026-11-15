+++
id = "luna-renderer::PointLight"
summary = "Light emitted from the entity's `GlobalTransform` position, fading out at `range`."
+++

`color` times `intensity` is what the lamp delivers to a surface facing it one meter away; at distance `d` it is `intensity` over `d` squared, inside a window `(1 - (d / range)^4)^2` that takes it to exactly zero at `range`, which is in meters. A glTF point light's candela are taken as `intensity` unchanged. The shadow is the light's own, as a `SpotLight`'s is: with `cast_shadows` on and `shadow_strength` above 0 (both by default) it is drawn every way around the light into six tiles of the renderer's shadow atlas, one a quarter turn wide down each axis, and `shadow_bias` meters are added to the offset that keeps a surface out of its own shadow (0 by default); opaque and see-through surfaces both take it. The six are a block three tiles across and two down of the atlas's eight, so one point light and two spots cast at once; point and spot lights are ranked together, and a point light that ranks in but finds no free block is left out and counted in `shadow_casters_left_out` while the lights below it still take tiles.
