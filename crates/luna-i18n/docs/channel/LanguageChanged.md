+++
id = "luna-i18n::LanguageChanged"
summary = "A change of the active language, sent by `luna.i18n.switch`."
keywords = ["language", "locale"]
+++

`from` equals `to` when the active language's tables were read again, so the handler that rebuilds text on a change also rebuilds it after a translator's save. The first choice, at load, sends none.
