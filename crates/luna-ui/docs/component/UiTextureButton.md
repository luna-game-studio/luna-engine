+++
id = "luna-ui::UiTextureButton"
summary = "A button drawn from one texture per state, with an optional `UiBitMap` click mask."
+++

A button drawn from textures (Godot's TextureButton): one per state (none falls back as Godot's do), `focused` drawn over it while the focus shows; `click_mask` a `UiBitMap` whose set bits are the only places the button is hit; `stretch_mode` takes the texture rect's `STRETCH_*` values.
