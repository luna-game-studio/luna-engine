+++
id = "luna-i18n::LanguageChanged"
summary = "A change of the active language; `from` equals `to` when the active language's tables were read again."
keywords = ["language", "switch", "translation"]
+++

Sent by `luna.i18n.switch` in `First`, before the UI lays out, so the same frame shows the new text. `from` and `to` are symbols. Text bound with `UiText` follows on its own; text that code builds is built again when a new event arrives, which a script reads from the `luna.i18n` contract module.
