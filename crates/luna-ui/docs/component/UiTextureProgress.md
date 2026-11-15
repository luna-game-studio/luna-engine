+++
id = "luna-ui::UiTextureProgress"
summary = "A progress bar drawn from textures over the node's `UiRange`: `under`, `progress` filled to the value by `fill_mode`, then `over`."
+++

A texture progress bar over the node's `UiRange` (Godot's TextureProgressBar): texture entity `under` at the origin, `progress` filled to the value by `fill_mode` (`FILL_*`, from `progress_offset`; the radial modes sweep `radial_fill_degrees` from `radial_initial_angle`, clockwise from the top, around the texture's centre moved by `radial_center_offset`), then `over`, each tinted. With `nine_patch_stretch` the textures stretch over the node keeping `stretch_margins` (left, top, right, bottom) unscaled. Set the angles with `set_radial_initial_angle` and `set_fill_degrees`.
