+++
id = "luna-platform-module::NativeWindow"
summary = "Asks `luna.platform` for an OS window besides the main one, open while the entity has this; the renderer shows the `present` texture in it."
+++

Asks `luna.platform` for an OS window besides the main one, open while the entity has this: `position` from the main window's content top-left corner and `size` in the main window's logical units, `NATIVE_*` flags (`NATIVE_BORDERLESS` 1, `_RESIZABLE` 2, `_ALWAYS_ON_TOP` 4, `_TRANSPARENT` 8, `_NO_FOCUS` 16, `_POPUP` 32), and `present`, the `GpuTexture` the renderer shows in it. The request is handed over in `Last` and applied after the frame; once open the platform writes the window's `Window` on the entity. Input from the window follows an `INPUT_WINDOW` record whose `id` is the entity's bits; its close button sends `INPUT_CLOSE_REQUESTED`. Where the platform opens no OS windows (`NativeWindows` absent) nothing opens. `luna.ui` adds it to native window roots.
