+++
id = "op.platform.text_input"
summary = "Take text input: the IME, the virtual keyboard and the clipboard."
keywords = ["text", "ime", "clipboard", "copy", "paste", "virtual keyboard"]
refs = [
    "platform.ime.set",
    "platform.ime.get",
    "platform.virtual_keyboard.set",
    "platform.clipboard.get",
    "platform.clipboard.set",
]
+++

A text field receives typed, composed and pasted text.

1. Enable the IME with `platform.ime.set` (purpose and caret rectangle); read its state with
   `platform.ime.get`.
2. Show the on-screen keyboard with `platform.virtual_keyboard.set` on touch devices.
3. Read and write the clipboard with `platform.clipboard.get` and `platform.clipboard.set`.
