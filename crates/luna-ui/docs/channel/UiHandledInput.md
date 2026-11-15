+++
id = "luna-ui::UiHandledInput"
summary = "A record of the `luna-ui::UiHandledInput` channel: the game handled the `luna-platform-module::InputEvent` record `seq` before the UI routes it."
+++

A record of the `luna-ui::UiHandledInput` channel: the game handled the `luna-platform-module::InputEvent` record `seq` before the UI routes it, so the UI only keeps the hover and the held buttons up to date and leaves it out of `UnhandledInput`. Send it in `First`, after `luna.platform` sent the record and before `luna.ui.route`.
