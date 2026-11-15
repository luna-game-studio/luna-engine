+++
id = "luna.ui.text_edit.v1.add_gutter"
summary = "Adds a gutter to text edit `node` at index `at` (negative or past the end: last; Godot's `add_gutter`)."
+++

Adds a gutter to text edit `node` at index `at` (negative or past the end: last; Godot's `add_gutter`): a drawn string gutter 24 units wide whose lines show nothing, the cells of later gutters moving right with theirs. Returns its `index` and emits `gutter_added`, cause api. Its name, type, width and flags are the `luna-ui::gutters` blob. `NOT_FOUND` if `node` is no text edit.
