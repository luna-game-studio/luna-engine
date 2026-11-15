+++
id = "luna-ui::UiFont"
summary = "A font resource entity (Godot's FontFile and FontVariation)."
+++

A font resource entity (Godot's FontFile and FontVariation). Its faces come from the `luna-ui::font_data` blob, or from `base` (another font entity) with these settings on top. An imported font stays loaded while a field, a font's `fallbacks`, a theme item or override or a rich text path names it, or while it has a `luna-ui::scripts` blob (the writing systems, ISO 15924 codes such as `Hani`, it is the fallback for when no font of a text's stack has a character), which no other entity names; one only a script variable or a module's own state names is held with `luna-scene::Preload`. While an imported font is unloaded, its face leaves the font database and its text is laid out in the built-in face until it loads again.
