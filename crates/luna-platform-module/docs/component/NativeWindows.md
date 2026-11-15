+++
id = "luna-platform-module::NativeWindows"
summary = "Tag on the `luna.platform` singleton while `NativeWindow` entities open OS windows (a desktop with a window)."
+++

Tag on the `luna.platform` singleton while `NativeWindow` entities open OS windows (a desktop with a window); absent in the browser and headless, where `luna.ui` keeps every window embedded. `Services::emulate_native_windows` makes the in-memory services open them, for tests.
