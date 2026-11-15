+++
id = "luna-ui::UiNinePatch"
summary = "A nine-patch of texture entity `texture`: `region` in texels, `patch_margins` drawn unscaled, the centre stretched or tiled."
+++

A nine-patch of texture entity `texture`: `region` in texels (all zero = the whole texture), `patch_margins` (left, top, right, bottom) drawn unscaled and making the minimum size, the middle bands stretched or tiled per axis (`style::AXIS_*`, horizontal then vertical). Change the texture with `set_nine_patch_texture` to emit `texture_changed`.
