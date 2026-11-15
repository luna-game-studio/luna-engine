+++
id = "luna-ui::UiFont"
summary = "A font resource entity (Godot's FontFile and FontVariation)."
+++

A font resource entity (Godot's FontFile and FontVariation). Its faces come from the `font_data` blob, or from `base` (another font entity) with these settings on top. An imported font named by a field, a font's `fallbacks`, a theme item or override, a rich text path or, as a script pack, by its `scripts` blob stays loaded; one only a script variable or a module's own state names is held with `luna-scene::Preload`. While an imported font is unloaded, its face leaves the font database and its text is laid out in the built-in face until it loads again.
