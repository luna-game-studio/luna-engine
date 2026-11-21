+++
id = "luna.ui.line_edit.v2.select"
summary = "Selects characters `from`..`to` of a line edit (0, 0 deselects; `to` below 0 is the end)."
+++

Selects columns `from`..`to` of line edit `node` (characters, not bytes) when selecting is enabled: `from` 0 and `to` 0 deselects, `to` below 0 or past the end is the end, `from` is clamped to the text and an empty range changes nothing. The caret stays where it is. Emits nothing. `NOT_FOUND` if `node` is no line edit.
