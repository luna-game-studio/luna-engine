+++
id = "luna.ui.api.v1.theme_resolve"
summary = "Resolves a theme item through the node's overrides, theme type and inherited themes."
+++

Pass the `item` symbol and use 0 in `theme_type` for the node's own type. The `data_type` selects which output to read. Use `color` for 0 (color), `value` for 1 (constant) and 3 (font size), and `entity` for 2 (font), 4 (icon) and 5 (style box). Missing items use the usual theme fallback.

A calling chunk system declares reads of `UiNode`, `UiStyle`, `UiWindow`, `UiSettings`, `UiTheme`, `UiThemeFallbacks` and `Hierarchy`, plus blob reads of `luna-ui::theme_items`, `luna-ui::theme_overrides` and `luna-ui::theme_variations`.
