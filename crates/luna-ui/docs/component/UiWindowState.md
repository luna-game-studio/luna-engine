+++
id = "luna-ui::UiWindowState"
summary = "Written by `luna.ui` on each window root: the popup safe rect, pending placement, whether it is shown and its popup state."
+++

Written by `luna.ui` on each window root: the popup safe rect (empty while hidden), a placement waiting for layout, whether the window is shown (registered with the manager), a popup's state (popped up, closing at the end of the frame, why it hid) and whether a press on its close button is held there.
