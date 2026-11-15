+++
id = "luna-ui::UiDialog"
summary = "An accept or confirmation dialog (a window root of kind `accept_dialog` or `confirmation_dialog`) with a message, content and a row of buttons."
+++

An accept or confirmation dialog (a window root of kind `accept_dialog` or `confirmation_dialog`). Its message is its `luna-ui::text` blob, shown by its label part `message`; the game adds content as children; its buttons are in the hbox part `buttons`. `hide_on_ok` hides it when OK is pressed (then `confirmed`), `close_on_escape` cancels it on `ui_close_dialog` (Escape) while it holds the window focus, `autowrap` wraps the message by words. `with_cancel` gives it a Cancel button when its parts are made (set for a confirmation dialog). Cancel, Escape and a close request emit `canceled` and hide it at the end of the frame.
