+++
id = "luna-i18n::LanguageChanged"
summary = "A change of the active language; `from` equals `to` when the active language's tables were read again."
keywords = ["language", "locale", "switch", "translation"]
+++

Sent from three places. `luna.i18n.switch`, in `First` before the UI lays out, sends it when `I18nSettings` was written, the list of languages changed or the watch read a table again, so the same frame shows the new text. The capability `i18n.language.set` sends it during the call, as it applies the language at once. A module enabled while the game runs sends it when its tables change what the active language shows. The first choice, at load, sends none. `from` and `to` are symbols; since `from` equals `to` after a translator's save, the handler that rebuilds text on a change also rebuilds it then. Text bound with `UiText` follows on its own; text that code builds is built again when a new event arrives, which a script reads from the `luna.i18n` contract module.
