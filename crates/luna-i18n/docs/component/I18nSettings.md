+++
id = "luna-i18n::I18nSettings"
summary = "The language asked for, on the `luna.i18n` singleton: a BCP 47 tag, empty for the player's."
keywords = ["language", "locale", "settings"]
+++

`language` is a symbol: the requested tag in any BCP 47 form (`zh-Hans` reaches `zh-CN`), or empty for the player's languages in their order. A project fixes it with `[singleton."luna.i18n"] I18nSettings = { language = "zh-CN" }`. Three writers change it: `luna_i18n::set_language`, which `luna.i18n.switch` applies in the next `First`; a script's `i18n.setLanguage`, which needs a grant or a system's `writes` that opens `luna.i18n` and, in a system, is deferred to the end of the stage; and the capability `i18n.language.set`, which applies it during the call. Each applied change writes `I18nState` and sends `LanguageChanged`. A tag that does not parse is logged once per write, and the active language stays.
