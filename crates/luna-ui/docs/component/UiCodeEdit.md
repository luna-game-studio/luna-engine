+++
id = "luna-ui::UiCodeEdit"
summary = "A code edit's options (Godot's CodeEdit properties): indentation, auto indent, brace completion, line folding and which gutters draw."
+++

A code edit's options (Godot's CodeEdit properties): columns per indent and tab (`indent_size`, 0 counts as 4), indents of spaces (`indent_use_spaces`), indenting a new line after an auto indent prefix (`auto_indent`), typing the close key of a brace pair after its open key (`auto_brace_completion`), folding lines (`line_folding`); and the gutters: breakpoints (also clickable), bookmarks (Shift-click) and executing lines in the main gutter, line numbers at least `line_numbers_min_digits` wide (padded with zeros while `zero_pad_line_numbers`), and the fold gutter. Assistance: completion on request (`code_completion`; `luna.ui` writes the option selected in its popup to `completion_selected`, -1 while closed), the code hint below the caret's line or above it (`code_hint_draw_below`), Ctrl over a symbol emitting `symbol_validate` (`symbol_lookup_on_click`), and the pointer resting on one emitting `symbol_hovered` (`symbol_tooltip_on_hover`).
