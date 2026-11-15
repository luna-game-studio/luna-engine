+++
id = "luna.ui.rich_text.v1.pop"
summary = "Closes the innermost tag of rich text label `node`'s document, those up to its innermost context, or all of them."
+++

Closes tags of rich text label `node`'s document: with `mode` 0 the innermost one (Godot's `pop`), 1 those up to and including the innermost context (`pop_context`), 2 all of them (`pop_all`). Emits nothing. `NOT_FOUND` if `node` is no rich text label.
