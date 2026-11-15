+++
id = "luna-ui::UiSettings"
summary = "UI settings, on one entity spawned by `luna.ui`."
+++

UI settings, on one entity spawned by `luna.ui`. `root_layout_direction` takes `UiPlace::layout_dir`'s values: `DIR_LANGUAGE` (1, the default) is right to left when the active language of `luna.i18n` is written so (Arabic, Dhivehi, Hebrew, Persian, Fula, Kurdish, Urdu). `swap_cancel_ok` orders a dialog's Cancel and OK buttons (`SWAP_CANCEL_OK_AUTO` 0: OK first on Windows and the web, `_CANCEL_FIRST` 1, `_OK_FIRST` 2). `embed_subwindows` (default true) off shows every window as its own OS window where the platform opens them (Godot's `display/window/subwindows/embed_subwindows`).
