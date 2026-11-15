+++
id = "luna.ui.dialog.v1.add_cancel_button"
summary = "Adds a Cancel button showing \"Cancel\" to the row of dialog `dialog`, first or, when `UiSettings::swap_cancel_ok` puts OK first, last."
+++

Adds a Cancel button showing "Cancel" to the row of dialog `dialog`: first, or last when `luna-ui::UiSettings::swap_cancel_ok` puts OK first. Its press makes the dialog emit `canceled` and hide at the end of the frame. Returns the button. `NOT_FOUND` if `dialog` is no dialog.
