+++
id = "luna-ui::UiShortcut"
summary = "On a node: the shortcut entity that triggers it."
+++

On a node: the shortcut entity that triggers it. A press of one of the shortcut's inputs that nothing else handled, while the node is visible, emits `shortcut` (source the node, `item` the shortcut) and is handled. With `UiFocus::shortcut_context` set the node fires only while the focus owner is that node or inside it, and before nodes without a context; otherwise later nodes in tree order come first.
