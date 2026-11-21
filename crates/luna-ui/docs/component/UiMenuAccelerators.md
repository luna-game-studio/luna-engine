+++
id = "luna-ui::UiMenuAccelerators"
summary = "Routes shortcuts to a popup menu while it is closed."
+++

Attach this component to a popup menu and set its `UiWindow.owner` to the visible control that owns it. Its enabled items and their submenus can then handle keyboard and gamepad shortcuts while the popup is closed. Setting `disabled` turns off closed-menu shortcuts. The menu and option buttons in `luna.ui_kit` add this component to their `popup` part.
