+++
id = "luna.ui.focus.v1.grab"
summary = "Gives `node` the keyboard focus of its root, which the focus owner in `luna-ui::UiWindowFocus` on the root shows: the previous owner gets `focus_exited`."
+++

Gives `node` the keyboard focus of its root, which the focus owner in `luna-ui::UiWindowFocus` on the root shows: the previous owner gets `focus_exited`, the root `focus_changed`, `node` `focus_entered` (cause api). `NOT_FOUND` if `node` is not in a UI root's tree, `FAILED` if its focus mode (with `behavior_recursive` applied) is none.
