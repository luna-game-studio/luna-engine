+++
id = "luna-i18n::I18nState"
summary = "The language shown, on the `luna.i18n` singleton: one the game lists, or `en-XA`."
keywords = ["language", "locale", "active language"]
+++

`language` is a symbol: the listed language that `I18nSettings` reached through CLDR's fallback chain, else English. `luna.i18n` sets it when it loads and whenever it applies a change; only `luna.i18n` writes it. Code reads it with `luna_i18n::language`, a script with `i18n.language`.
