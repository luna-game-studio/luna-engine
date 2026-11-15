+++
id = "luna-platform-module::ScreenReader"
summary = "A window's screen reader: whether one is attached and how often it asked for the whole accessibility tree."
+++

The main window's screen reader on the `luna.platform` singleton, a native window's on its `NativeWindow` entity (from its first request until the window closes): `active` 1 while one is attached and reads that window's accessibility tree; `requests` counts its requests for the whole tree. Written in `First` from the platform services; `luna.ui` builds the tree only while `active` is 1 and sends it whole after each new request. Agents act as a reader in headless tests through the services, and send a reader's actions with `platform.input.simulate` (`{"type": "accessibility", "node": <entity bits>, "action": "click"}`).
