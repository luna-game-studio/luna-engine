+++
id = "luna-i18n::I18nSettings"
summary = "On the `luna.i18n` singleton: the language the game is asked to show, a BCP 47 tag; empty for the player's."
keywords = ["language", "locale", "settings"]
+++

`language` is a symbol: the requested tag in any BCP 47 form (`zh-Hans` reaches `zh-CN`), or empty for the player's languages in their order. `luna.i18n.switch` applies a change in `First` and writes `I18nState`. A project fixes the language in its singleton section; `luna_i18n::set_language`, a script's `i18n.setLanguage` and the capability `i18n.language.set` write it.
