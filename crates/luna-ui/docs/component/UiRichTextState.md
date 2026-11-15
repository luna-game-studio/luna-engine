+++
id = "luna-ui::UiRichTextState"
summary = "A rich text label's layout, written by `luna.ui`: content size, scroll, wrap width, counts, selection, hovered link, effect time, progress."
+++

A rich text label's layout, written by `luna.ui`: the content's size, the scroll position, the width lines wrap at, wrapped lines, paragraphs, characters, whether it follows the end and whether the scroll bar shows; the `selection` (Godot's `get_selection_from` and `get_selection_to`: first and last character, -1 for none), the `hovered` link item (-1 for none), the effects' time `fx_time` in seconds (it runs while the label shows, has effects and is laid out), how much is laid out (`loaded`, 1 when finished) and the context `menu` once made.
