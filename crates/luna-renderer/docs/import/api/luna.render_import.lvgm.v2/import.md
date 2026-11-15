+++
id = "luna.render_import.lvgm.v2.import"
summary = "Takes the cooked LVGM mesh in blob `luna-scene::source` of `source` as it is and makes `asset` a `luna-renderer::Mesh`."
+++

Reads the cooked virtual geometry mesh (LVGM bytes, as the luna-vgeo builder writes them) in blob `luna-scene::source` of `source` and gives `asset` the component `luna-renderer::Mesh` and those bytes as blob `luna-renderer::mesh`. It has no settings. Works in the browser too, since nothing is built. `INVALID` for bytes that are not a valid LVGM mesh.
