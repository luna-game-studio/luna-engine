+++
id = "luna_physics_hair_add_module"
summary = "Adds and enables the `luna.physics_hair` module (GPU hair on the renderer's device); needs `luna.physics`."
+++

Adds and enables the `luna.physics_hair` module (GPU hair on the renderer's device); needs `luna.physics`. Without `luna.renderer` it first adds one that renders offscreen (1 x 1) on the first GPU found (and `luna.scene`, which the renderer needs), so the hair has a device; without a GPU hair is not simulated.

## Params

- `app`: The App.
