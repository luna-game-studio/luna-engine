+++
id = "luna-ui::UiNinePatch"
summary = "A nine-patch of texture entity `texture`: `region` in texels, `patch_margins` drawn unscaled, the centre stretched or tiled."
+++

A nine-patch of texture entity `texture`: `region` in texels (all zero = the whole texture), `patch_margins` (left, top, right, bottom) drawn unscaled and making the minimum size, the middle bands stretched or tiled per axis (`axis_stretch`, horizontal then vertical: 0 stretch, 1 tile, 2 tile fit). Change the texture with `set_nine_patch_texture` to emit `texture_changed`.
