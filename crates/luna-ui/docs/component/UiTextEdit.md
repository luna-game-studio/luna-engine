+++
id = "luna-ui::UiTextEdit"
summary = "A text field's settings (editable, max length, secret, features) and the caret, selection and edit mode luna.ui writes."
keywords = ["text", "input", "caret", "selection", "ime"]
+++

What text fields share (Godot's LineEdit properties): whether the text can be changed (`editable`), at most `max_length` chars (0: any), shown as `secret_char`s while `secret`, and which features are on. `luna.ui` writes the state below: `editing` (edit mode, apart from focus), the `caret` column, the `selection` (`[from, to]`, nothing when equal) and its `anchor`, and the context `menu` window once shown.
