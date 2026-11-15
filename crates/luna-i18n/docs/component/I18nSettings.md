+++
id = "luna-i18n::I18nSettings"
summary = "The language asked for, on the `luna.i18n` singleton: a BCP 47 tag, empty for the player's."
keywords = ["language", "locale"]
+++

A project fixes it with `[singleton."luna.i18n"] I18nSettings = { language = "zh-CN" }`; a game's settings menu, a script or an agent writes it, and `luna.i18n.switch` applies it in `First`. A tag that does not parse is logged once per write, and the active language stays.
