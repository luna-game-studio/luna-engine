+++
id = "luna-i18n::I18nState"
summary = "On the `luna.i18n` singleton: the language shown, one the game lists or `en-XA`."
keywords = ["language", "locale", "active language"]
+++

`language` is a symbol: the listed language that `I18nSettings` reached through CLDR's fallback chain, else English. `luna.i18n.switch` writes it; code reads it with `luna_i18n::language`, a script with `i18n.language`.
