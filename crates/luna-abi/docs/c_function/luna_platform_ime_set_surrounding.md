+++
id = "luna_platform_ime_set_surrounding"
summary = "Tells the IME the `len` bytes of UTF-8 text around the caret, with the selection from byte `anchor` to byte `cursor` (equal for a caret)."
+++

Tells the IME the `len` bytes of UTF-8 text around the caret, with the selection from byte `anchor` to byte `cursor` (equal for a caret). Fails while the IME is off.

## Params

- `app`: The App.
- `text`: UTF-8 text.
- `len`: Length in bytes of the preceding pointer's data.
- `cursor`: The read position; moved past the events read.
- `anchor`: The `anchor` argument.
