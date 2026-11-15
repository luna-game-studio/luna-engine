+++
id = "luna-ui::UiListItem"
summary = "An item of the item list it is a child of; its text is its `luna-ui::text` blob."
+++

An item of the item list it is a child of; its text is its `luna-ui::text` blob. `icon` is a texture entity drawn with `icon_modulate`, cut to `icon_region` (x, y, width, height; a zero size takes the whole texture) and drawn sideways when `icon_transposed`. `custom_fg` replaces the text colour and `custom_bg` fills the item when their alpha is above 0. Only `selectable` items that are not `disabled` can be selected; a disabled item ignores clicks and draws at half alpha. `look` (`LOOK_*`) is written by `luna.ui`.
