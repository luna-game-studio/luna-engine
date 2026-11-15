+++
id = "luna-platform-module::Window"
summary = "The main window on the `luna.platform` singleton, and each open native window on its `NativeWindow` entity: logical size and scale factor."
+++

The main window on the `luna.platform` singleton: logical size and scale factor (physical pixels per logical one). Absent while the App runs headless. `luna.platform` also writes it on each `NativeWindow` entity once its OS window is open (the size the OS gave it, updated when the user resizes it) and removes it when the window closed.
