+++
id = "luna.ui.api.v1.drag_force"
summary = "Starts a drag from UI node `source` without a press: its blob `luna-ui::drag_data` is the payload, of kind symbol `kind`."
+++

Starts a drag from UI node `source` without a press: its blob `luna-ui::drag_data` is the payload, of kind symbol `kind`, shown under the pointer by `preview` unless it is 0; the next left press drops it on the pressed node. `NOT_FOUND` if `source` is not a UI node, `CONFLICT` while another drag is in progress, `INVALID` if `preview` cannot be shown (it holds `source`).
