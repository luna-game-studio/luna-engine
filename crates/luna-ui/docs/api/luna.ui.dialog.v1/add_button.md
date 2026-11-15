+++
id = "luna.ui.dialog.v1.add_button"
summary = "Adds a button to the row of dialog `dialog`: first, or last with `right` 1, beside a spacer of its own."
+++

Adds a button to the row of dialog `dialog`: first, or last with `right` 1, beside a spacer of its own that shows and hides with it. Its text is its `luna-ui::text` blob (empty until set). With `action` (a symbol; 0 none) its press makes the dialog emit `custom_action` (`item` the button, payload the action's name) and leaves the dialog shown. Returns the button. `NOT_FOUND` if `dialog` is no dialog.
